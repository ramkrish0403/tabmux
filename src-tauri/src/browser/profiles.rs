//! Login profiles: the list of names and the folder each one keeps its logins in.
//! Nothing here is tied to the browser engine, so a change of engine keeps the list.

use super::vault::Vault;
#[cfg(target_os = "linux")]
use super::vault::{merge, read_old_file};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tabmux_protocol::DEFAULT_BROWSER_PROFILE_ID;
use uuid::Uuid;

const MAX_NAME_CHARS: usize = 40;

/// The only sign of a profile on tabs, so each must be easy to tell from the others.
const COLORS: [&str; 8] = [
    "#cba6f7", "#fab387", "#a6e3a1", "#f38ba8", "#89b4fa", "#f9e2af", "#f5c2e7", "#94e2d5",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Empty for the built-in profile, which is shown without a colour.
    pub color: String,
}

#[derive(Default, Serialize, Deserialize)]
struct ProfileFile {
    version: u32,
    profiles: Vec<Profile>,
    #[serde(default)]
    pending_deletion: Vec<String>,
}

pub struct ProfileStore {
    root: PathBuf,
    profiles: Vec<Profile>,
    pending_deletion: Vec<String>,
}

fn is_uuid(id: &str) -> bool {
    // Also accepts only the plain spelling, since IDs become folder names.
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

pub(super) fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// The folders in which WebKit writes cookies down: its own ones on macOS, and the cache,
/// which keeps the headers of pages.
#[cfg(target_os = "linux")]
const PLAIN: [&str; 1] = ["WebKitCache"];
#[cfg(target_os = "macos")]
const PLAIN: [&str; 2] = ["Cookies", "NetworkCache"];

/// Puts files in the place of these folders. WebKit then keeps everything in memory. `dir`
/// is its folder of one profile. Call this before a page opens.
pub fn keep_webkit_out(dir: &Path) -> std::io::Result<()> {
    create_private_dir(dir)?;
    for folder in PLAIN.map(|name| dir.join(name)) {
        if folder.is_dir() {
            std::fs::remove_dir_all(&folder)?;
        }
        if !folder.exists() {
            std::fs::write(&folder, "")?;
        }
    }
    Ok(())
}

impl ProfileStore {
    pub fn open(root: PathBuf) -> std::io::Result<Self> {
        create_private_dir(&root)?;
        let path = root.join("profiles.json");
        let file = match std::fs::read(&path) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|e| {
                eprintln!(
                    "tabmux: profiles.json is damaged ({e}); keeping it as profiles.json.damaged"
                );
                let _ = std::fs::rename(&path, root.join("profiles.json.damaged"));
                ProfileFile::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProfileFile::default(),
            Err(e) => return Err(e),
        };
        let mut store = Self {
            root,
            profiles: file.profiles,
            pending_deletion: file.pending_deletion,
        };
        let valid = |id: &str| is_uuid(id) && id != DEFAULT_BROWSER_PROFILE_ID;
        store.profiles.retain(|p| valid(&p.id));
        let kept = &store.profiles;
        store
            .pending_deletion
            .retain(|id| valid(id) && !kept.iter().any(|p| p.id == *id));
        Ok(store)
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    /// Deleted profiles whose logins still exist, with their names on macOS.
    pub fn to_erase(&self) -> Vec<(String, [u8; 16])> {
        let key = |id: &String| Uuid::parse_str(id).ok().map(Uuid::into_bytes);
        self.pending_deletion
            .iter()
            .filter_map(|id| Some((id.clone(), key(id)?)))
            .collect()
    }

    /// Notes that the logins of these deleted profiles are gone.
    pub fn erased(&mut self, ids: &[String]) -> std::io::Result<()> {
        for id in ids {
            Vault::erase(&self.root, id)?;
        }
        self.pending_deletion.retain(|id| !ids.contains(id));
        self.save()
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    /// Erases the logins of deleted profiles. Call this before any page opens,
    /// because the engine keeps its files in use.
    pub fn erase_folders(&mut self) -> std::io::Result<()> {
        let mut gone = self.pending_deletion.clone();
        gone.retain(
            |id| match std::fs::remove_dir_all(Self::dir_in(&self.root, id)) {
                Ok(()) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                Err(e) => {
                    eprintln!("tabmux: could not remove logins of a deleted profile: {e}");
                    false // Try again next time.
                }
            },
        );
        if gone.is_empty() {
            return Ok(());
        }
        self.erased(&gone)
    }

    /// Encrypts what older versions left behind as plain text, and keeps WebKit from
    /// writing more. `data` has WebKit's folder of each profile. Call this before any
    /// page opens.
    pub fn encrypt_logins(&self, vault: &Vault, data: &Path) -> std::io::Result<()> {
        for profile in self.list() {
            let dir = data.join(&profile.id);
            #[cfg(target_os = "linux")]
            if let Ok(text) = std::fs::read(dir.join("cookies")) {
                let newer = read_old_file(&String::from_utf8_lossy(&text));
                vault.store(&profile.id, &merge(vault.load(&profile.id), newer))?;
                std::fs::remove_file(dir.join("cookies"))?;
            }
            // Only WebKit can read its old file here, so sites ask to sign in once more.
            // From now on it writes none, so without the key logins would not last. That
            // there is a file tells `Vault::is_used` so.
            #[cfg(target_os = "macos")]
            if !dir.join("Cookies").is_file() {
                vault.store(&profile.id, &vault.load(&profile.id))?;
            }
            keep_webkit_out(&dir)?;
        }
        Ok(())
    }

    fn dir_in(root: &Path, id: &str) -> PathBuf {
        root.join("profiles").join(id)
    }

    fn save(&self) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(&ProfileFile {
            version: 1,
            profiles: self.profiles.clone(),
            pending_deletion: self.pending_deletion.clone(),
        })?;
        let tmp = self.root.join("profiles.json.tmp");
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?
            .write_all(&json)?;
        std::fs::rename(&tmp, self.root.join("profiles.json"))
    }

    /// Applies a change and saves it, or leaves everything as it was.
    fn commit(&mut self, profiles: Vec<Profile>, pending: Vec<String>) -> Result<(), String> {
        let old = (
            std::mem::replace(&mut self.profiles, profiles),
            std::mem::replace(&mut self.pending_deletion, pending),
        );
        self.save().map_err(|e| {
            (self.profiles, self.pending_deletion) = old;
            format!("Could not save the profile list: {e}")
        })
    }

    /// The built-in profile first, then the others by name.
    pub fn list(&self) -> Vec<Profile> {
        let mut others = self.profiles.clone();
        others.sort_by_key(|p| p.name.to_lowercase());
        others.insert(
            0,
            Profile {
                id: DEFAULT_BROWSER_PROFILE_ID.into(),
                name: "Default".into(),
                color: String::new(),
            },
        );
        others
    }

    fn check_name(&self, name: &str, except: Option<&str>) -> Result<String, String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return Err("Enter a profile name.".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("Use {MAX_NAME_CHARS} characters or fewer."));
        }
        let taken = self
            .list()
            .iter()
            .any(|p| Some(p.id.as_str()) != except && p.name.to_lowercase() == name.to_lowercase());
        if taken {
            return Err(format!("A profile named \"{name}\" already exists."));
        }
        Ok(name)
    }

    /// The position of a profile that can be changed.
    fn position(&self, id: &str) -> Result<usize, String> {
        if id == DEFAULT_BROWSER_PROFILE_ID {
            return Err("The Default profile cannot be changed.".into());
        }
        self.profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| "This profile no longer exists.".to_string())
    }

    pub fn create(&mut self, name: &str) -> Result<Profile, String> {
        let name = self.check_name(name, None)?;
        let used = |color: &str| self.profiles.iter().filter(|p| p.color == color).count();
        let color = COLORS
            .into_iter()
            .min_by_key(|c| used(c))
            .unwrap_or(COLORS[0]);
        let profile = Profile {
            id: Uuid::new_v4().to_string(),
            name,
            color: color.into(),
        };
        let mut profiles = self.profiles.clone();
        profiles.push(profile.clone());
        self.commit(profiles, self.pending_deletion.clone())?;
        Ok(profile)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let at = self.position(id)?;
        let name = self.check_name(name, Some(id))?;
        let mut profiles = self.profiles.clone();
        profiles[at].name = name;
        self.commit(profiles, self.pending_deletion.clone())
    }

    /// Takes a profile off the list. Its logins go at the next start, because
    /// the engine can keep using them until the app exits.
    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let at = self.position(id)?;
        let mut profiles = self.profiles.clone();
        let mut pending = self.pending_deletion.clone();
        pending.push(profiles.remove(at).id);
        self.commit(profiles, pending)
    }

    fn known(&self, id: &str) -> Result<Uuid, String> {
        let known = id == DEFAULT_BROWSER_PROFILE_ID || self.profiles.iter().any(|p| p.id == id);
        Uuid::parse_str(id)
            .ok()
            .filter(|_| known)
            .ok_or_else(|| "This profile no longer exists.".to_string())
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    /// The folder with this profile's logins, created when needed.
    pub fn storage_dir(&self, id: &str) -> Result<PathBuf, String> {
        self.known(id)?;
        let dir = Self::dir_in(&self.root, id);
        create_private_dir(&dir).map_err(|e| format!("Could not open the profile: {e}"))?;
        Ok(dir)
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    /// The same profile's name for its logins on macOS, where the system stores them.
    pub fn storage_id(&self, id: &str) -> Result<[u8; 16], String> {
        self.known(id).map(Uuid::into_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tabmux_protocol::DEFAULT_BROWSER_PROFILE_ID;

    fn mode(path: &std::path::Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn names(store: &ProfileStore) -> Vec<String> {
        store.list().into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn default_profile_always_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(tmp.path().join("browser")).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, DEFAULT_BROWSER_PROFILE_ID);
        assert_eq!(list[0].name, "Default");
        assert!(store.rename(DEFAULT_BROWSER_PROFILE_ID, "Mine").is_err());
        assert!(store.delete(DEFAULT_BROWSER_PROFILE_ID).is_err());
        assert_eq!(names(&store), ["Default"]);
        assert!(store.storage_dir(DEFAULT_BROWSER_PROFILE_ID).is_ok());
    }

    #[test]
    fn profiles_persist_and_are_private() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        // Even when the folder was made earlier with wider access.
        std::fs::create_dir(&root).unwrap();
        let mut store = ProfileStore::open(root.clone()).unwrap();
        let work = store.create("  Work ").unwrap();
        let client = store.create("alpha client").unwrap();
        assert_eq!(names(&store), ["Default", "alpha client", "Work"]);
        assert_ne!(work.color, client.color);
        assert_ne!(
            store.storage_id(&work.id).unwrap(),
            store.storage_id(&client.id).unwrap()
        );
        store.rename(&client.id, "Client").unwrap();
        store.rename(&client.id, "CLIENT").unwrap();
        let dir = store.storage_dir(&work.id).unwrap();
        assert_eq!((mode(&root), mode(&dir)), (0o700, 0o700));
        assert!(dir.starts_with(&root));

        let store = ProfileStore::open(root).unwrap();
        assert_eq!(names(&store), ["Default", "CLIENT", "Work"]);
        assert_eq!(store.storage_dir(&work.id).unwrap(), dir);
        assert_eq!(store.list()[2].color, work.color);
    }

    #[test]
    fn eight_profiles_have_eight_colours() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(tmp.path().join("browser")).unwrap();
        let colors: std::collections::HashSet<_> = (0..8)
            .map(|n| store.create(&format!("P{n}")).unwrap().color)
            .collect();
        assert_eq!(colors.len(), 8);
    }

    #[test]
    fn names_are_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(tmp.path().join("browser")).unwrap();
        let work = store.create("Work").unwrap();
        let other = store.create("Other").unwrap();
        for bad in ["", "  ", "work", "DEFAULT", &"x".repeat(41)] {
            assert!(store.create(bad).is_err(), "{bad:?}");
            assert!(store.rename(&other.id, bad).is_err(), "{bad:?}");
        }
        assert!(store.rename("nope", "Fine").is_err());
        assert_eq!(names(&store), ["Default", "Other", "Work"]);
        store.delete(&work.id).unwrap();
        assert!(store.create("Work").is_ok(), "a deleted name is free again");
    }

    #[test]
    fn unknown_profile_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let store = ProfileStore::open(root.clone()).unwrap();
        for id in ["nope", "../x", "", "00000000-0000-4000-8000-000000000000"] {
            assert!(store.storage_dir(id).is_err(), "{id}");
            assert!(store.storage_id(id).is_err(), "{id}");
        }
        assert!(!root.join("x").exists());
        assert!(!root.join("profiles").join("nope").exists());
    }

    #[test]
    fn deleted_logins_go_at_the_next_start() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let mut store = ProfileStore::open(root.clone()).unwrap();
        let work = store.create("Work").unwrap();
        let keep = store.create("Keep").unwrap();
        let dir = store.storage_dir(&work.id).unwrap();
        let keep_dir = store.storage_dir(&keep.id).unwrap();
        std::fs::write(dir.join("cookies.sqlite"), "x").unwrap();
        store.delete(&work.id).unwrap();
        assert!(
            dir.join("cookies.sqlite").exists(),
            "still in use until exit"
        );
        assert_eq!(names(&store), ["Default", "Keep"]);
        assert!(store.storage_dir(&work.id).is_err());
        assert!(store.delete(&work.id).is_err());

        let mut store = ProfileStore::open(root).unwrap();
        store.erase_folders().unwrap();
        assert!(!dir.exists());
        assert!(keep_dir.exists());
        assert_eq!(names(&store), ["Default", "Keep"]);
    }

    // On macOS the system erases them, and can refuse until a later start.
    #[test]
    fn deleted_logins_stay_listed_until_erased() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let mut store = ProfileStore::open(root.clone()).unwrap();
        let work = store.create("Work").unwrap();
        let key = store.storage_id(&work.id).unwrap();
        assert!(store.to_erase().is_empty());
        store.delete(&work.id).unwrap();

        let mut store = ProfileStore::open(root.clone()).unwrap();
        assert_eq!(store.to_erase(), [(work.id.clone(), key)]);
        store.erased(&[work.id]).unwrap();
        assert!(store.to_erase().is_empty());
        let store = ProfileStore::open(root).unwrap();
        assert!(store.to_erase().is_empty());
    }

    #[test]
    fn a_tampered_list_never_deletes_outside_the_profiles_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        ProfileStore::open(root.clone()).unwrap();
        let outside = tmp.path().join("precious");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(
            root.join("profiles.json"),
            r#"{"version":1,"profiles":[{"id":"../../precious","name":"X","color":"red"}],
                "pending_deletion":["../../precious","","."]}"#,
        )
        .unwrap();
        let mut store = ProfileStore::open(root.clone()).unwrap();
        assert!(store.to_erase().is_empty());
        store.erase_folders().unwrap();
        assert!(outside.exists() && root.exists());
        assert_eq!(names(&store), ["Default"]);
    }

    #[test]
    fn damaged_list_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("browser");
        let mut store = ProfileStore::open(root.clone()).unwrap();
        let work = store.create("Work").unwrap();
        let dir = store.storage_dir(&work.id).unwrap();
        std::fs::write(root.join("profiles.json"), "{ not json").unwrap();

        let store = ProfileStore::open(root.clone()).unwrap();
        assert_eq!(names(&store), ["Default"]);
        assert!(dir.exists());
        let kept = std::fs::read_to_string(root.join("profiles.json.damaged")).unwrap();
        assert_eq!(kept, "{ not json");
    }
}
