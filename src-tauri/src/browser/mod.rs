//! Browser tabs: live web pages shown inside the main window.

mod pages;
mod policy;
mod profiles;
pub mod shortcuts;
mod throttle;

use pages::{Origin, Pages, Rect};
use profiles::{Profile, ProfileStore};
use serde::Serialize;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tabmux_protocol::{ClientRequest, ResponsePayload, TabDto};
use tauri::{AppHandle, State};

/// Everything about browser tabs that lives in the window's process.
pub struct Browser {
    root: PathBuf,
    /// Present while this window owns the profile folders.
    open: Mutex<Option<Open>>,
    pub(crate) pages: Pages,
}

struct Open {
    profiles: ProfileStore,
    _lock: File,
}

impl Open {
    fn new(root: &Path) -> Result<Self, String> {
        if !cfg!(target_os = "linux") {
            return Err("Browser tabs are not ready on macOS yet.".into());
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
        Ok(Self {
            profiles: ProfileStore::open(root.to_path_buf()).map_err(failed)?,
            _lock: lock,
        })
    }
}

impl Browser {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            open: Mutex::default(),
            pages: Pages::default(),
        }
    }

    /// Runs `f` with the profile list. Takes ownership of the folders on first
    /// use, and tries again each time while another window has them.
    fn with_profiles<T>(
        &self,
        f: impl FnOnce(&mut ProfileStore) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut open = self.open.lock().unwrap();
        if open.is_none() {
            *open = Some(Open::new(&self.root)?);
        }
        f(&mut open.as_mut().expect("opened above").profiles)
    }

    fn availability(&self) -> Result<(), String> {
        self.with_profiles(|_| Ok(()))
    }

    /// Lets another window take over. Close all pages first.
    pub fn release(&self) {
        *self.open.lock().unwrap() = None;
    }
}

#[derive(Serialize)]
pub struct Availability {
    available: bool,
    reason: Option<String>,
}

// Commands that touch pages are not `async`, so they run on the main thread one
// after another. Quick tab switches therefore cannot overtake each other.

#[tauri::command]
pub fn browser_availability(browser: State<'_, Browser>) -> Availability {
    let reason = browser.availability().err();
    Availability {
        available: reason.is_none(),
        reason,
    }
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
    let result = browser
        .with_profiles(|profiles| {
            let known = profiles.list().iter().any(|p| p.id == profile_id);
            if !known {
                return Err("missing-profile".into());
            }
            profiles.storage_dir(&profile_id)
        })
        .and_then(|storage| {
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

    #[test]
    #[cfg(target_os = "linux")]
    fn second_window_cannot_take_the_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let (first, second) = (Browser::new(root.clone()), Browser::new(root));
        assert_eq!(first.availability(), Ok(()));
        let busy = Err("Browser tabs are in use by another tabmux window.".to_string());
        assert_eq!(second.availability(), busy);
        assert!(second.with_profiles(|p| Ok(p.list())).is_err());
        assert_eq!(first.availability(), Ok(()), "asking again changes nothing");

        // Restart hands the folder to the new window.
        first.release();
        assert_eq!(second.availability(), Ok(()));
        assert_eq!(first.availability(), busy);
    }
}
