//! The cookies of all profiles on disk, encrypted with a key from the system's keyring.

use super::profiles::create_private_dir;
use chacha20poly1305::aead::{Aead, Generate, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How files start. Another way of writing them gets another number.
const MARK: &[u8] = b"tabmux logins 1\n";
const NONCE_LEN: usize = 24;
const UNREADABLE: &str = ".unreadable";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SameSite {
    /// Also what WebKit says about cookies that do not mention it.
    None,
    Lax,
    Strict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Starts with a dot if subdomains get the cookie too.
    pub domain: String,
    pub path: String,
    /// In seconds since 1970. Without it the cookie ends with tabmux.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// The site around an embedded one that asked for a cookie of its own there. Only
    /// WebKit on macOS says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<String>,
}

impl Cookie {
    /// Whether a browser would keep only this one of the two.
    pub fn replaces(&self, other: &Self) -> bool {
        (&self.name, &self.domain, &self.path, &self.partition)
            == (&other.name, &other.domain, &other.path, &other.partition)
    }
}

/// Adds newer cookies, as a browser would.
pub fn merge(mut cookies: Vec<Cookie>, newer: Vec<Cookie>) -> Vec<Cookie> {
    cookies.retain(|old| !newer.iter().any(|new| new.replaces(old)));
    cookies.extend(newer);
    cookies
}

/// Opens the files of all profiles.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl Key {
    pub fn random() -> Self {
        Self(chacha20poly1305::Key::generate().into())
    }

    /// The form keyrings can show and store.
    pub fn to_text(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn from_text(text: &str) -> Option<Self> {
        let text = text.trim().as_bytes();
        let mut key = [0; 32];
        if text.len() != 2 * key.len() || !text.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        for (byte, digits) in key.iter_mut().zip(text.chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        }
        Some(Self(key))
    }
}

#[derive(Clone)]
pub struct Vault {
    dir: PathBuf,
    cipher: XChaCha20Poly1305,
}

fn dir_in(root: &Path) -> PathBuf {
    root.join("logins")
}

impl Vault {
    pub fn new(root: &Path, key: &Key) -> Self {
        Self {
            dir: dir_in(root),
            cipher: XChaCha20Poly1305::new(&key.0.into()),
        }
    }

    /// Whether there are logins that need the key.
    pub fn is_used(root: &Path) -> bool {
        std::fs::read_dir(dir_in(root)).is_ok_and(|files| {
            files.flatten().any(|file| {
                let name = file.file_name();
                !name.to_string_lossy().contains('.')
            })
        })
    }

    /// Removes the logins of a profile.
    pub fn erase(root: &Path, profile_id: &str) -> std::io::Result<()> {
        for name in [profile_id.into(), format!("{profile_id}{UNREADABLE}")] {
            match std::fs::remove_file(dir_in(root).join(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// The saved cookies of a profile. A file that cannot be read is set aside, so
    /// that the next change does not overwrite it.
    pub fn load(&self, profile_id: &str) -> Vec<Cookie> {
        let path = self.dir.join(profile_id);
        let raw = match std::fs::read(&path) {
            Ok(raw) => raw,
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    eprintln!("tabmux: could not read the logins of a profile: {e}");
                }
                return Vec::new();
            }
        };
        self.open(profile_id, &raw).unwrap_or_else(|| {
            eprintln!("tabmux: the logins of a profile do not fit the key in the keyring");
            let _ = std::fs::rename(&path, self.dir.join(format!("{profile_id}{UNREADABLE}")));
            Vec::new()
        })
    }

    fn open(&self, profile_id: &str, raw: &[u8]) -> Option<Vec<Cookie>> {
        let (nonce, msg) = raw.strip_prefix(MARK)?.split_at_checked(NONCE_LEN)?;
        let nonce = XNonce::try_from(nonce).ok()?;
        // The ID is checked too, so nobody can swap the files of two profiles.
        let aad = profile_id.as_bytes();
        let json = self.cipher.decrypt(&nonce, Payload { msg, aad }).ok()?;
        serde_json::from_slice(&json).ok()
    }

    /// Saves the cookies that outlive a restart, in place of all earlier ones.
    pub fn store(&self, profile_id: &str, cookies: &[Cookie]) -> std::io::Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs() as i64);
        let lasting: Vec<_> = cookies
            .iter()
            .filter(|cookie| cookie.expires.is_some_and(|at| at > now))
            .collect();
        let (msg, aad) = (&serde_json::to_vec(&lasting)?[..], profile_id.as_bytes());
        let nonce = XNonce::generate();
        let sealed = self
            .cipher
            .encrypt(&nonce, Payload { msg, aad })
            .map_err(|_| std::io::Error::other("could not encrypt"))?;

        create_private_dir(&self.dir)?;
        let tmp = self.dir.join(format!("{profile_id}.tmp"));
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?
            .write_all(&[MARK, &nonce[..], &sealed].concat())?;
        std::fs::rename(&tmp, self.dir.join(profile_id))
    }
}

/// Reads the plain file in which WebKitGTK kept cookies for older versions.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn read_old_file(text: &str) -> Vec<Cookie> {
    text.lines()
        .filter_map(|line| {
            let (http_only, line) = match line.strip_prefix("#HttpOnly_") {
                Some(line) => (true, line),
                None => (false, line),
            };
            let fields: Vec<_> = line.split('\t').collect();
            let [domain, _, path, secure, expires, name, value, rest @ ..] = &fields[..] else {
                return None;
            };
            let expires = expires.parse().ok()?;
            Some(Cookie {
                name: name.to_string(),
                value: value.to_string(),
                domain: domain.to_string(),
                path: path.to_string(),
                expires: (expires != 0).then_some(expires),
                secure: *secure == "TRUE",
                http_only,
                same_site: match rest.first() {
                    Some(&"Lax") => SameSite::Lax,
                    Some(&"Strict") => SameSite::Strict,
                    _ => SameSite::None,
                },
                partition: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn cookie(name: &str, expires: Option<i64>) -> Cookie {
        Cookie {
            name: name.into(),
            value: "SECRET=ä;1".into(),
            domain: ".a.example".into(),
            path: "/x".into(),
            expires,
            secure: true,
            http_only: true,
            same_site: SameSite::Lax,
            partition: None,
        }
    }

    const LATER: Option<i64> = Some(4_000_000_000);

    fn vault(root: &Path) -> Vault {
        Vault::new(root, &Key::from_text(&"ab".repeat(32)).unwrap())
    }

    #[test]
    fn cookies_come_back_and_nobody_can_read_them_on_disk() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!Vault::is_used(tmp.path()));
        let mine = [cookie("a", LATER), cookie("b", LATER)];
        vault(tmp.path()).store("one", &mine).unwrap();
        assert_eq!(vault(tmp.path()).load("one"), mine);
        assert_eq!(vault(tmp.path()).load("two"), []);
        assert!(Vault::is_used(tmp.path()));

        let file = tmp.path().join("logins/one");
        let raw = std::fs::read(&file).unwrap();
        for secret in ["SECRET", "a.example"] {
            let found = raw.windows(secret.len()).any(|w| w == secret.as_bytes());
            assert!(!found, "{secret}");
        }
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&tmp.path().join("logins")), 0o700);
        // The same content never looks the same twice.
        vault(tmp.path()).store("one", &mine).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), raw);
    }

    #[test]
    fn only_cookies_that_outlive_a_restart_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let all = [
            cookie("session", None),
            cookie("old", Some(1)),
            cookie("kept", LATER),
        ];
        vault(tmp.path()).store("one", &all).unwrap();
        assert_eq!(vault(tmp.path()).load("one"), [cookie("kept", LATER)]);
    }

    #[test]
    fn newer_cookies_win_and_none_is_lost() {
        let old = vec![cookie("a", LATER), cookie("b", Some(1))];
        let newer = vec![cookie("b", LATER), cookie("c", LATER)];
        let all = [cookie("a", LATER), cookie("b", LATER), cookie("c", LATER)];
        assert_eq!(merge(old, newer), all);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_set_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let logins = tmp.path().join("logins");
        let mine = [cookie("a", LATER)];
        let other_key = Vault::new(tmp.path(), &Key::from_text(&"cd".repeat(32)).unwrap());
        vault(tmp.path()).store("one", &mine).unwrap();
        // Another key, another profile's file, and damage.
        std::fs::copy(logins.join("one"), logins.join("two")).unwrap();
        assert_eq!(other_key.load("one"), []);
        assert_eq!(vault(tmp.path()).load("two"), []);
        std::fs::write(logins.join("three"), "x").unwrap();
        assert_eq!(vault(tmp.path()).load("three"), []);
        for id in ["one", "two", "three"] {
            assert!(!logins.join(id).exists(), "{id}");
            assert!(logins.join(format!("{id}.unreadable")).exists(), "{id}");
        }
        // They do not count as logins that need the key.
        assert!(!Vault::is_used(tmp.path()));
        Vault::erase(tmp.path(), "one").unwrap();
        assert!(!logins.join("one.unreadable").exists());
        Vault::erase(tmp.path(), "never-there").unwrap();
    }

    #[test]
    fn keys_are_random_and_survive_as_text() {
        let key = Key::random();
        assert_ne!(key.to_text(), Key::random().to_text());
        assert_eq!(key.to_text().len(), 64);
        let same = Key::from_text(&format!("{}\n", key.to_text())).unwrap();
        assert_eq!(same.to_text(), key.to_text());
        for bad in ["", "abc", &"zz".repeat(32), &"ab".repeat(33)] {
            assert!(Key::from_text(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_plain_file_of_older_versions_is_understood() {
        let text = "# HTTP Cookie File\n\n\
            #HttpOnly_127.0.0.1\tFALSE\t/\tFALSE\t1798614150\tlogin\tSECRET\tLax\n\
            .a.example\tTRUE\t/x\tTRUE\t4000000000\tid\t\tNone\n\
            a.example\tFALSE\t/\tFALSE\t0\tsession\tv\tStrict\n\
            old.example\tFALSE\t/\tFALSE\t4000000000\tn\tv\n\
            broken\tline\n";
        let read = read_old_file(text);
        let names: Vec<_> = read.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["login", "id", "session", "n"]);
        assert_eq!(
            read[0],
            Cookie {
                name: "login".into(),
                value: "SECRET".into(),
                domain: "127.0.0.1".into(),
                path: "/".into(),
                expires: Some(1_798_614_150),
                secure: false,
                http_only: true,
                same_site: SameSite::Lax,
                partition: Option::None,
            }
        );
        assert_eq!((read[1].secure, read[1].http_only), (true, false));
        assert_eq!(
            (read[1].domain.as_str(), read[1].value.as_str()),
            (".a.example", "")
        );
        let same_site: Vec<_> = read.iter().map(|c| c.same_site).collect();
        use SameSite::*;
        assert_eq!(same_site, [Lax, None, Strict, None]);
        assert_eq!(read[2].expires, Option::None);
    }
}
