//! Browser tabs: live web pages shown inside the main window.

mod cookies;
mod icons;
mod keyring;
#[cfg(target_os = "macos")]
mod macos;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod messages;
mod pages;
mod policy;
mod profiles;
mod shortcuts;
mod throttle;
mod vault;

pub use cookies::finish as save_logins;
use icons::Icons;
#[cfg(target_os = "macos")]
pub use pages::view_stopped;
use pages::{Origin, Pages, Rect};
use profiles::{Profile, ProfileStore};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tabmux_protocol::{ClientRequest, ResponsePayload, TabDto};
use tauri::{AppHandle, State};
use vault::{Key, Vault};

/// Connects browser tabs to the main window, which must exist.
pub fn start(app: &AppHandle) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    macos::start(app);
    shortcuts::install(app)
}

/// Everything about browser tabs that lives in the window's process.
pub struct Browser {
    root: PathBuf,
    /// Where WebKit has a folder for each profile.
    data: PathBuf,
    /// Present while this window owns the profile folders.
    open: Mutex<Option<Open>>,
    pub(crate) pages: Pages,
    icons: Icons,
    find_key: fn() -> Result<Key, String>,
    /// Held while the system may be asking for a password. Keeps the last refusal, which
    /// is the answer for everybody who waited meanwhile.
    asking: tokio::sync::Mutex<String>,
    refusals: AtomicUsize,
}

struct Open {
    profiles: ProfileStore,
    /// Not known before the keyring was asked.
    logins: Option<Logins>,
    _lock: File,
}

#[derive(Clone)]
enum Logins {
    Encrypted(Vault),
    /// This computer has no keyring that could keep a key.
    Plain,
}

impl Open {
    fn new(root: &Path) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        if !policy::macos_supports_browser_tabs(&macos::system_version()) {
            return Err("Browser tabs need macOS 14 or newer.".into());
        }
        let failed = |e: std::io::Error| format!("Browser tabs could not start: {e}");
        profiles::create_private_dir(root).map_err(failed)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("lock"))
            .map_err(failed)?;
        // Two programs writing the same logins would damage them.
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => {
                "Browser tabs are in use by another tabmux window.".to_string()
            }
            TryLockError::Error(e) => failed(e),
        })?;
        #[cfg_attr(target_os = "macos", allow(unused_mut))]
        let mut profiles = ProfileStore::open(root.to_path_buf()).map_err(failed)?;
        #[cfg(target_os = "linux")]
        profiles.erase_folders().map_err(failed)?;
        #[cfg(target_os = "macos")]
        macos::erase_logins(profiles.to_erase());
        Ok(Self {
            profiles,
            logins: None,
            _lock: lock,
        })
    }

    /// Opens the saved logins with what the keyring said. Without a key, logins stay
    /// plain as long as none are encrypted. Otherwise everybody would seem signed out.
    fn unlock(&mut self, root: &Path, data: &Path, key: Result<Key, String>) -> Result<(), String> {
        self.logins = Some(match key {
            Ok(key) => {
                let vault = Vault::new(root, &key);
                self.profiles
                    .encrypt_logins(&vault, data)
                    .map_err(|e| format!("Could not encrypt your logins: {e}"))?;
                Logins::Encrypted(vault)
            }
            Err(e) if Vault::is_used(root) => {
                let keyring = if cfg!(target_os = "macos") {
                    "Keychain"
                } else {
                    "this computer's keyring"
                };
                return Err(format!(
                    "Your logins are locked with a key in {keyring}, and that did not open. \
                     Select the tab again to try once more. ({e})"
                ));
            }
            Err(e) => {
                eprintln!("tabmux: logins are not encrypted, because there is no keyring: {e}");
                Logins::Plain
            }
        });
        Ok(())
    }
}

impl Browser {
    pub fn new(root: PathBuf) -> Self {
        #[cfg_attr(target_os = "linux", allow(unused_mut))]
        let mut browser = Self::with_keyring(root, keyring::key);
        #[cfg(target_os = "macos")]
        {
            browser.data = macos::data_dir();
        }
        browser
    }

    fn with_keyring(root: PathBuf, find_key: fn() -> Result<Key, String>) -> Self {
        Self {
            icons: Icons::new(root.join("icons")),
            data: root.join("profiles"),
            root,
            open: Mutex::default(),
            pages: Pages::default(),
            find_key,
            asking: tokio::sync::Mutex::default(),
            refusals: AtomicUsize::new(0),
        }
    }

    /// Runs `f` with the profile list. Takes ownership of the folders on first
    /// use, and tries again each time while another window has them.
    fn with_profiles<T>(
        &self,
        f: impl FnOnce(&mut ProfileStore) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_open(|open| f(&mut open.profiles))
    }

    fn with_open<T>(&self, f: impl FnOnce(&mut Open) -> Result<T, String>) -> Result<T, String> {
        let mut open = self.open.lock().unwrap();
        if open.is_none() {
            *open = Some(Open::new(&self.root)?);
        }
        f(open.as_mut().expect("opened above"))
    }

    /// How logins are kept. Pages must not open before this is known.
    fn logins(&self) -> Result<Logins, String> {
        self.with_open(|open| {
            let unknown = "Browser tabs are not ready yet. Select the tab again.";
            open.logins.clone().ok_or_else(|| unknown.into())
        })
    }

    /// Where a page of this profile keeps what it stores.
    fn storage(&self, profile_id: &str) -> Result<pages::Storage, String> {
        let logins = self.logins()?;
        self.with_profiles(|profiles| {
            if !profiles.list().iter().any(|p| p.id == profile_id) {
                return Err("missing-profile".into());
            }
            #[cfg(target_os = "linux")]
            let storage = profiles.storage_dir(profile_id)?;
            #[cfg(target_os = "macos")]
            let storage = profiles.storage_id(profile_id)?;
            if matches!(logins, Logins::Encrypted(_)) {
                // Profiles made since the start were not there for `encrypt_logins`.
                let dir = self.data.join(profile_id);
                profiles::keep_webkit_out(&dir).map_err(|e| e.to_string())?;
            }
            Ok(storage)
        })
    }

    /// Gets everything ready for pages. The system may ask for a password meanwhile.
    async fn prepare(&self) -> Result<Logins, String> {
        self.with_profiles(|_| Ok(()))?;
        let refusals = self.refusals.load(Ordering::Relaxed);
        let mut refusal = self.asking.lock().await;
        if let Ok(logins) = self.logins() {
            return Ok(logins);
        }
        if self.refusals.load(Ordering::Relaxed) != refusals {
            return Err(refusal.clone());
        }
        let key = tauri::async_runtime::spawn_blocking(self.find_key)
            .await
            .map_err(|e| e.to_string())?;
        if let Err(e) = self.with_open(|open| open.unlock(&self.root, &self.data, key)) {
            self.refusals.fetch_add(1, Ordering::Relaxed);
            refusal.clone_from(&e);
            return Err(e);
        }
        let logins = self.logins()?;
        #[cfg(target_os = "macos")]
        if let Logins::Encrypted(vault) = &logins {
            let ids = self.with_profiles(|p| Ok(p.list().into_iter().map(|p| p.id).collect()))?;
            macos::restore_logins(ids, vault.clone()).await;
        }
        Ok(logins)
    }

    /// Notes that the logins of deleted profiles are gone, unless another window
    /// has taken over since.
    #[cfg(target_os = "macos")]
    fn forget_erased(&self, ids: &[String]) {
        if let Some(open) = self.open.lock().unwrap().as_mut() {
            if let Err(e) = open.profiles.erased(ids) {
                eprintln!("tabmux: could not save the profile list: {e}");
            }
        }
    }

    /// Lets another window take over. Close all pages first.
    pub fn release(&self) {
        cookies::finish();
        *self.open.lock().unwrap() = None;
    }
}

#[derive(Serialize)]
pub struct Availability {
    available: bool,
    reason: Option<String>,
    encrypted: bool,
}

// Commands that touch pages are not `async`, so they run on the main thread one
// after another. Quick tab switches therefore cannot overtake each other.

#[tauri::command]
pub async fn browser_availability(browser: State<'_, Browser>) -> Result<Availability, String> {
    let logins = browser.prepare().await;
    Ok(Availability {
        available: logins.is_ok(),
        encrypted: matches!(logins, Ok(Logins::Encrypted(_))),
        reason: logins.err(),
    })
}

/// Shows a tab's page over `rect` and hides the others. Creates it when needed.
#[tauri::command]
pub fn browser_show(
    app: AppHandle,
    browser: State<'_, Browser>,
    tab_id: String,
    url: String,
    profile_id: String,
    rect: Rect,
) -> Result<(), String> {
    let result = browser.storage(&profile_id).and_then(|storage| {
        let origin = Origin {
            app: app.clone(),
            tab_id,
            profile_id,
            storage,
        };
        browser.pages.show(&origin, &url, rect)
    });
    if result.is_err() {
        browser.pages.hide_all(&app);
    }
    result
}

#[tauri::command]
pub fn browser_set_rect(
    browser: State<'_, Browser>,
    tab_id: String,
    rect: Rect,
) -> Result<(), String> {
    browser.pages.set_rect(&tab_id, rect)
}

/// Shows a card of the interface through the page.
#[cfg(target_os = "linux")]
#[tauri::command]
pub fn browser_cut_out(browser: State<'_, Browser>, card: Option<Rect>) {
    browser.pages.cut_out(card);
}

#[tauri::command]
pub fn browser_hide_all(app: AppHandle, browser: State<'_, Browser>) {
    browser.pages.hide_all(&app);
}

/// Closes the pages of tabs that no longer exist.
#[tauri::command]
pub fn browser_retain(browser: State<'_, Browser>, live_ids: Vec<String>) {
    browser.pages.retain(&live_ids);
}

#[tauri::command]
pub fn browser_navigate(
    browser: State<'_, Browser>,
    tab_id: String,
    url: String,
) -> Result<(), String> {
    browser.pages.navigate(&tab_id, &url)
}

#[tauri::command]
pub fn browser_go(
    browser: State<'_, Browser>,
    tab_id: String,
    action: pages::Go,
) -> Result<(), String> {
    browser.pages.go(&tab_id, action)
}

#[tauri::command]
pub fn browser_zoom(
    browser: State<'_, Browser>,
    tab_id: String,
    factor: f64,
) -> Result<(), String> {
    browser.pages.zoom(&tab_id, factor)
}

/// Sends the keyboard to a tab's page, or back to the interface.
#[tauri::command]
pub fn browser_focus(
    app: AppHandle,
    browser: State<'_, Browser>,
    tab_id: Option<String>,
) -> Result<(), String> {
    browser.pages.focus(&app, tab_id.as_deref())
}

#[tauri::command]
pub fn browser_profiles(browser: State<'_, Browser>) -> Result<Vec<Profile>, String> {
    browser.with_profiles(|profiles| Ok(profiles.list()))
}

/// The saved icons of all tabs, by tab ID.
#[tauri::command]
pub fn browser_icons(
    browser: State<'_, Browser>,
    live_ids: Vec<String>,
) -> Result<HashMap<String, String>, String> {
    // Only the window that owns the folder may change it.
    browser.with_profiles(|_| Ok(browser.icons.load(&live_ids)))
}

#[tauri::command]
pub fn browser_profile_create(
    browser: State<'_, Browser>,
    name: String,
) -> Result<Profile, String> {
    browser.with_profiles(|profiles| profiles.create(&name))
}

#[tauri::command]
pub fn browser_profile_rename(
    browser: State<'_, Browser>,
    id: String,
    name: String,
) -> Result<(), String> {
    browser.with_profiles(|profiles| profiles.rename(&id, &name))
}

#[tauri::command]
pub fn browser_profile_delete(
    app: AppHandle,
    browser: State<'_, Browser>,
    id: String,
) -> Result<(), String> {
    browser.with_profiles(|profiles| profiles.delete(&id))?;
    browser.pages.close_profile(&app, &id);
    cookies::forget(&id);
    Ok(())
}

#[tauri::command]
pub async fn open_browser_tab(
    app: AppHandle,
    state: State<'_, crate::AppState>,
    workspace_id: Option<String>,
    source_tab_id: Option<String>,
    url: String,
    profile_id: Option<String>,
    reuse: bool,
) -> Result<TabDto, String> {
    let request = ClientRequest::OpenBrowserTab {
        workspace_id,
        source_tab_id,
        url,
        profile_id,
        reuse,
    };
    match state.client(&app).await?.request(request).await? {
        ResponsePayload::TabCreated { tab, .. } => Ok(tab),
        ResponsePayload::Error { message } => Err(message),
        _ => Err("unexpected daemon response".into()),
    }
}

#[tauri::command]
pub async fn set_workspace_browser_profile(
    app: AppHandle,
    state: State<'_, crate::AppState>,
    workspace_id: String,
    profile_id: Option<String>,
) -> Result<(), String> {
    let request = ClientRequest::SetWorkspaceBrowserProfile {
        workspace_id,
        profile_id,
    };
    crate::expect_ok(state.client(&app).await?.request(request).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabmux_protocol::DEFAULT_BROWSER_PROFILE_ID as DEFAULT;

    fn key() -> Result<Key, String> {
        Ok(Key::from_text(&"ab".repeat(32)).unwrap())
    }

    fn no_key() -> Result<Key, String> {
        Err("no keyring".into())
    }

    fn prepare(browser: &Browser) -> Result<Logins, String> {
        tauri::async_runtime::block_on(browser.prepare())
    }

    #[test]
    fn second_window_cannot_take_the_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let window = || Browser::with_keyring(root.clone(), key);
        let (first, second) = (window(), window());
        assert!(prepare(&first).is_ok());
        let busy = "Browser tabs are in use by another tabmux window.";
        assert_eq!(prepare(&second).err().as_deref(), Some(busy));
        assert!(second.with_profiles(|p| Ok(p.list())).is_err());
        assert!(prepare(&first).is_ok(), "asking again changes nothing");

        // Restart hands the folder to the new window.
        first.release();
        assert!(prepare(&second).is_ok());
        assert_eq!(prepare(&first).err().as_deref(), Some(busy));
    }

    #[test]
    fn logins_stay_plain_without_a_keyring_until_there_are_encrypted_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let without = Browser::with_keyring(root.clone(), no_key);
        assert!(
            without.logins().is_err(),
            "nothing opens before it is known"
        );
        assert!(matches!(prepare(&without), Ok(Logins::Plain)));
        without.release();

        let with = Browser::with_keyring(root.clone(), key);
        let Ok(Logins::Encrypted(vault)) = prepare(&with) else {
            panic!("not encrypted");
        };
        vault.store(DEFAULT, &[]).unwrap();
        with.release();

        let reason = prepare(&without).err().unwrap();
        assert!(reason.contains("locked") && reason.contains("no keyring"));
        assert!(without.logins().is_err());
        assert!(without.with_profiles(|p| Ok(p.list())).is_ok());
    }

    #[test]
    fn one_refusal_answers_everybody_who_waits() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn refuses() -> Result<Key, String> {
            ASKED.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(50));
            no_key()
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        Vault::new(&root, &key().unwrap())
            .store(DEFAULT, &[])
            .unwrap();
        let browser = Browser::with_keyring(root, refuses);
        let both = async { tokio::join!(browser.prepare(), browser.prepare()) };
        let (first, second) = tauri::async_runtime::block_on(both);
        assert_eq!(first.err().unwrap(), second.err().unwrap());
        assert_eq!(ASKED.load(Ordering::Relaxed), 1);
        assert!(prepare(&browser).is_err());
        assert_eq!(ASKED.load(Ordering::Relaxed), 2, "asked again later");
    }

    #[test]
    fn pages_open_only_in_known_profiles_and_after_the_keyring_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let browser = Browser::with_keyring(tmp.path().join("browser"), key);
        assert!(browser.storage(DEFAULT).is_err());
        prepare(&browser).unwrap();
        assert!(browser.storage(DEFAULT).is_ok());
        assert_eq!(browser.storage("other"), Err("missing-profile".into()));
        let later = browser.with_profiles(|p| p.create("Later")).unwrap();
        let storage = browser.storage(&later.id).unwrap();
        #[cfg(target_os = "linux")]
        assert!(storage.join("WebKitCache").is_file(), "no cache on disk");
        #[cfg(target_os = "macos")]
        {
            let folder = browser.data.join(&later.id);
            assert_eq!(uuid::Uuid::from_bytes(storage).to_string(), later.id);
            assert!(folder.join("Cookies").is_file() && folder.join("NetworkCache").is_file());
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn webkit_writes_no_logins_down_once_there_is_a_key() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let folder = root.join("profiles").join(DEFAULT);
        for name in ["Cookies/Cookies.binarycookies", "NetworkCache/Version 17/x"] {
            let file = folder.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "plain").unwrap();
        }
        let without = Browser::with_keyring(root.clone(), no_key);
        assert!(matches!(prepare(&without), Ok(Logins::Plain)));
        assert!(
            folder.join("Cookies").is_dir(),
            "nothing changes without a key"
        );
        without.release();

        let with = Browser::with_keyring(root, key);
        assert!(matches!(prepare(&with), Ok(Logins::Encrypted(_))));
        assert!(folder.join("Cookies").is_file() && folder.join("NetworkCache").is_file());
        with.release();
        // Pages would work, but nobody would stay signed in.
        assert!(prepare(&without).is_err());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn plain_logins_of_older_versions_are_encrypted_once() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let old = |value: &str| {
            let line =
                |name: &str| format!("a.example\tFALSE\t/\tTRUE\t4000000000\t{name}\t{value}\n");
            let folder = root.join("profiles").join(DEFAULT);
            std::fs::create_dir_all(folder.join("WebKitCache/Version 17")).unwrap();
            std::fs::write(folder.join("cookies"), line(value) + &line("same")).unwrap();
            folder
        };
        let folder = old("first");
        let cookies = || {
            let browser = Browser::with_keyring(root.clone(), key);
            let Ok(Logins::Encrypted(vault)) = prepare(&browser) else {
                panic!("not encrypted");
            };
            let mut all: Vec<_> = vault
                .load(DEFAULT)
                .into_iter()
                .map(|c| (c.name, c.value))
                .collect();
            all.sort();
            all
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(cookies(), [pair("first", "first"), pair("same", "first")]);
        assert!(!folder.join("cookies").exists());
        // The cache held cookies as well, and with a file in its place there is none.
        assert!(folder.join("WebKitCache").is_file());

        // An older version was used for a while: what is newer counts.
        std::fs::remove_file(folder.join("WebKitCache")).unwrap();
        old("later");
        let all = [
            pair("first", "first"),
            pair("later", "later"),
            pair("same", "later"),
        ];
        assert_eq!(cookies(), all);
        assert_eq!(cookies(), all);
        assert!(folder.join("WebKitCache").is_file());
    }
}
