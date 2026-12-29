//! The key to the saved logins, kept in the system's keyring. Finding it can take as
//! long as somebody needs to type a password, so never do it on the main thread.

use super::vault::Key;

#[cfg(target_os = "linux")]
pub use linux::key;
#[cfg(target_os = "macos")]
pub use macos::key;

/// How the key is called where people can look at their keyring.
const LABEL: &str = "tabmux browser logins";

/// Finds the key, or makes a new one if there is none yet.
fn find_or_make(
    find: impl Fn() -> Result<Option<Key>, String>,
    save: impl FnOnce(&Key) -> Result<(), String>,
) -> Result<Key, String> {
    if let Some(key) = find()? {
        return Ok(key);
    }
    save(&Key::random())?;
    // Another tabmux may have saved one at the same moment. What counts is what is there now.
    find()?.ok_or_else(|| "The keyring did not keep the key.".into())
}

/// The Secret Service, which GNOME Keyring, KWallet and KeePassXC offer over D-Bus.
#[cfg(target_os = "linux")]
mod linux {
    use super::{find_or_make, Key, LABEL};
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    const ATTRIBUTES: [(&str, &str); 2] =
        [("application", "tabmux"), ("purpose", "browser-logins")];
    /// What the service names when there is nothing, such as no question to ask.
    const NOTHING: &str = "/";

    /// Session, parameters, value and type of the value.
    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    pub fn key() -> Result<Key, String> {
        let bus = Connection::session().map_err(|e| e.to_string())?;
        key_from(&bus)
    }

    fn proxy<'a>(bus: &Connection, path: &'a str, kind: &str) -> Result<Proxy<'a>, String> {
        let interface = format!("org.freedesktop.Secret.{kind}");
        Proxy::new(bus, "org.freedesktop.secrets", path, interface).map_err(|e| e.to_string())
    }

    /// Lets the system ask its question, mostly for a password, and waits for the answer.
    fn ask(bus: &Connection, prompt: &OwnedObjectPath) -> Result<Option<OwnedValue>, String> {
        if prompt.as_str() == NOTHING {
            return Ok(None);
        }
        let prompt = proxy(bus, prompt.as_str(), "Prompt")?;
        let answered = (|| {
            let mut answers = prompt.receive_signal("Completed")?;
            prompt.call::<_, _, ()>("Prompt", &("",))?;
            let answer = answers.next().ok_or(zbus::Error::InvalidReply)?;
            answer.body().deserialize::<(bool, OwnedValue)>()
        })();
        match answered.map_err(|e| e.to_string())? {
            (true, _) => Err("It was not unlocked.".into()),
            (false, value) => Ok(Some(value)),
        }
    }

    fn key_from(bus: &Connection) -> Result<Key, String> {
        let text = |e: zbus::Error| e.to_string();
        let service = proxy(bus, "/org/freedesktop/secrets", "Service")?;
        // Without encryption between the two, as Chrome does it: only programs of the
        // same user are on this bus, and those can ask for the key themselves.
        let (_, session): (OwnedValue, OwnedObjectPath) = service
            .call("OpenSession", &("plain", Value::from("")))
            .map_err(text)?;
        let unlock = |path: &OwnedObjectPath| {
            let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
                service.call("Unlock", &(vec![path],)).map_err(text)?;
            ask(bus, &prompt).map(drop)
        };
        let find = || {
            let (open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = service
                .call("SearchItems", &(HashMap::from(ATTRIBUTES),))
                .map_err(text)?;
            let item = match (open.first(), locked.first()) {
                (Some(item), _) => item,
                (None, Some(item)) => {
                    unlock(item)?;
                    item
                }
                (None, None) => return Ok(None),
            };
            let (secret,): (Secret,) = proxy(bus, item.as_str(), "Item")?
                .call_method("GetSecret", &(&session,))
                .and_then(|reply| reply.body().deserialize())
                .map_err(text)?;
            Ok(std::str::from_utf8(&secret.2).ok().and_then(Key::from_text))
        };
        find_or_make(find, |key| {
            let mut keyring: OwnedObjectPath =
                service.call("ReadAlias", &("default",)).map_err(text)?;
            if keyring.as_str() == NOTHING {
                let label = HashMap::from([(
                    "org.freedesktop.Secret.Collection.Label",
                    Value::from("Default keyring"),
                )]);
                let (made, prompt): (OwnedObjectPath, OwnedObjectPath) = service
                    .call("CreateCollection", &(label, "default"))
                    .map_err(text)?;
                keyring = match ask(bus, &prompt)? {
                    Some(made) => made
                        .try_into()
                        .map_err(|e: zbus::zvariant::Error| e.to_string())?,
                    None => made,
                };
            } else {
                unlock(&keyring)?;
            }
            let about = HashMap::from([
                ("org.freedesktop.Secret.Item.Label", Value::from(LABEL)),
                (
                    "org.freedesktop.Secret.Item.Attributes",
                    Value::from(HashMap::from(ATTRIBUTES)),
                ),
            ]);
            let secret = (
                &session,
                &[0u8; 0][..],
                key.to_text().into_bytes(),
                "text/plain",
            );
            let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
                proxy(bus, keyring.as_str(), "Collection")?
                    .call("CreateItem", &(about, secret, true))
                    .map_err(text)?;
            ask(bus, &prompt).map(drop)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::{Arc, Mutex};
        use zbus::blocking::connection::Builder;
        use zbus::zvariant::ObjectPath;

        /// A keyring that asks before it opens.
        #[derive(Default)]
        struct Fake {
            locked: bool,
            refuses: bool,
            has_keyring: bool,
            key: Option<Vec<u8>>,
            asked: usize,
        }
        type Shared = Arc<Mutex<Fake>>;
        struct Service(Shared);
        struct Collection(Shared);
        struct Item(Shared);
        struct Prompt(Shared);

        const KEYRING: &str = "/org/freedesktop/secrets/collection/x";
        const ITEM: &str = "/org/freedesktop/secrets/collection/x/1";
        const PROMPT: &str = "/org/freedesktop/secrets/prompt/1";

        fn at(path: &'static str) -> OwnedObjectPath {
            ObjectPath::from_static_str_unchecked(path).into()
        }

        #[zbus::interface(name = "org.freedesktop.Secret.Service")]
        impl Service {
            fn open_session(&self, kind: &str, _input: Value<'_>) -> (OwnedValue, OwnedObjectPath) {
                assert_eq!(kind, "plain");
                (Value::from("").try_into().unwrap(), at("/session"))
            }
            fn search_items(
                &self,
                about: HashMap<String, String>,
            ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
                assert_eq!(about["application"], "tabmux");
                let fake = self.0.lock().unwrap();
                match (&fake.key, fake.locked) {
                    (None, _) => (vec![], vec![]),
                    (_, true) => (vec![], vec![at(ITEM)]),
                    (_, false) => (vec![at(ITEM)], vec![]),
                }
            }
            fn unlock(
                &self,
                items: Vec<OwnedObjectPath>,
            ) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
                if self.0.lock().unwrap().locked {
                    (vec![], at(PROMPT))
                } else {
                    (items, at("/"))
                }
            }
            fn read_alias(&self, name: &str) -> OwnedObjectPath {
                assert_eq!(name, "default");
                at(if self.0.lock().unwrap().has_keyring {
                    KEYRING
                } else {
                    "/"
                })
            }
            fn create_collection(
                &self,
                _about: HashMap<String, OwnedValue>,
                alias: &str,
            ) -> (OwnedObjectPath, OwnedObjectPath) {
                assert_eq!(alias, "default");
                (at("/"), at(PROMPT))
            }
        }

        #[zbus::interface(name = "org.freedesktop.Secret.Collection")]
        impl Collection {
            fn create_item(
                &self,
                about: HashMap<String, OwnedValue>,
                secret: Secret,
                replace: bool,
            ) -> (OwnedObjectPath, OwnedObjectPath) {
                let mut fake = self.0.lock().unwrap();
                assert!(!fake.locked && fake.has_keyring && replace);
                let label: String = about["org.freedesktop.Secret.Item.Label"]
                    .try_clone()
                    .unwrap()
                    .try_into()
                    .unwrap();
                assert_eq!(label, LABEL);
                fake.key = Some(secret.2);
                (at(ITEM), at("/"))
            }
        }

        #[zbus::interface(name = "org.freedesktop.Secret.Item")]
        impl Item {
            fn get_secret(&self, session: OwnedObjectPath) -> (Secret,) {
                let fake = self.0.lock().unwrap();
                assert!(!fake.locked);
                let key = fake.key.clone().unwrap();
                ((session, vec![], key, "text/plain".into()),)
            }
        }

        #[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
        impl Prompt {
            async fn prompt(
                &self,
                _window: &str,
                #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
            ) {
                let refuses = {
                    let mut fake = self.0.lock().unwrap();
                    fake.asked += 1;
                    if !fake.refuses {
                        (fake.locked, fake.has_keyring) = (false, true);
                    }
                    fake.refuses
                };
                let made = Value::from(ObjectPath::from_static_str_unchecked(KEYRING));
                Self::completed(&emitter, refuses, made).await.unwrap();
            }
            #[zbus(signal)]
            async fn completed(
                emitter: &zbus::object_server::SignalEmitter<'_>,
                dismissed: bool,
                result: Value<'_>,
            ) -> zbus::Result<()>;
        }

        fn ask_for_key(fake: &Shared) -> Result<String, String> {
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let fake = fake.clone();
            let server = std::thread::spawn(move || {
                Builder::async_io_unix_stream(theirs)
                    .server(zbus::Guid::generate())
                    .unwrap()
                    .p2p()
                    .serve_at("/org/freedesktop/secrets", Service(fake.clone()))
                    .unwrap()
                    .serve_at(KEYRING, Collection(fake.clone()))
                    .unwrap()
                    .serve_at(ITEM, Item(fake.clone()))
                    .unwrap()
                    .serve_at(PROMPT, Prompt(fake))
                    .unwrap()
                    .build()
                    .unwrap()
            });
            let bus = Builder::async_io_unix_stream(ours).p2p().build().unwrap();
            let _server = server.join().unwrap();
            key_from(&bus).map(|key| key.to_text())
        }

        #[test]
        fn the_key_is_made_once_and_found_again() {
            let fake = Shared::default();
            fake.lock().unwrap().has_keyring = true;
            let key = ask_for_key(&fake).unwrap();
            assert_eq!(ask_for_key(&fake).unwrap(), key);
            assert_eq!(fake.lock().unwrap().key, Some(key.into_bytes()));
            assert_eq!(fake.lock().unwrap().asked, 0);
        }

        #[test]
        fn a_locked_keyring_is_opened_first() {
            let fake = Shared::default();
            *fake.lock().unwrap() = Fake {
                locked: true,
                has_keyring: true,
                key: Some("ab".repeat(32).into_bytes()),
                ..Fake::default()
            };
            assert_eq!(ask_for_key(&fake).unwrap(), "ab".repeat(32));
            assert_eq!(fake.lock().unwrap().asked, 1);
        }

        #[test]
        fn a_refusal_makes_no_second_key() {
            let fake = Shared::default();
            let old = Some("ab".repeat(32).into_bytes());
            *fake.lock().unwrap() = Fake {
                locked: true,
                refuses: true,
                has_keyring: true,
                key: old.clone(),
                asked: 0,
            };
            assert_eq!(ask_for_key(&fake).unwrap_err(), "It was not unlocked.");
            assert_eq!(fake.lock().unwrap().key, old);
        }

        #[test]
        fn the_first_keyring_is_made_when_there_is_none() {
            let fake = Shared::default();
            let key = ask_for_key(&fake).unwrap();
            assert_eq!(fake.lock().unwrap().key, Some(key.into_bytes()));
            assert_eq!(fake.lock().unwrap().asked, 1);
        }
    }
}

/// Keychain. Only Apple's own tool gets to the key without a question after each update:
/// tabmux is not signed by a registered developer, so to Keychain every version is a stranger.
#[cfg(target_os = "macos")]
mod macos {
    use super::{find_or_make, Key, LABEL};
    use std::io::Write;
    use std::process::{Command, Stdio};

    const TOOL: &str = "/usr/bin/security";
    const ACCOUNT: &str = "tabmux";
    /// How the tool ends when there is no such entry.
    const NOT_FOUND: i32 = 44;

    pub fn key() -> Result<Key, String> {
        find_or_make(find, save)
    }

    fn find() -> Result<Option<Key>, String> {
        let found = Command::new(TOOL)
            .args(["find-generic-password", "-a", ACCOUNT, "-s", LABEL, "-w"])
            .output()
            .map_err(|e| e.to_string())?;
        match found.status.code() {
            Some(0) => Ok(Key::from_text(&String::from_utf8_lossy(&found.stdout))),
            Some(NOT_FOUND) => Ok(None),
            _ => Err(String::from_utf8_lossy(&found.stderr).trim().to_string()),
        }
    }

    fn save(key: &Key) -> Result<(), String> {
        // Typed into the tool, because everybody can read what a program is started with.
        let line = format!(
            "add-generic-password -U -a {ACCOUNT} -s \"{LABEL}\" -w {}\n",
            key.to_text()
        );
        let mut tool = Command::new(TOOL)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut input) = tool.stdin.take() {
            input
                .write_all(line.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        tool.wait().map(drop).map_err(|e| e.to_string())
    }
}
