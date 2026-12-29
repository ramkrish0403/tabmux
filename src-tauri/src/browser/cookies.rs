//! WebKit keeps cookies in memory only. This puts the saved ones back before the first
//! page of a profile loads, and saves them encrypted whenever they change.
//!
//! Everything here happens on the main thread, where WebKit's objects live.

#[cfg(target_os = "linux")]
#[path = "cookies/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "cookies/macos.rs"]
mod system;

pub use system::Store;

use super::vault::{merge, Cookie, SameSite, Vault};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use system::{pause, spin};

/// Sites change cookies in bursts, so changes are collected for this long.
const COLLECT: Duration = Duration::from_millis(500);
/// How long the end of tabmux may wait for the last changes.
const LAST_CALL: Duration = Duration::from_secs(1);

type Then = Box<dyn FnOnce()>;

/// A cookie no site gets. When it is missing, the process of WebKit that holds the cookies
/// has crashed, and all of them are gone.
fn mark() -> Cookie {
    Cookie {
        name: "tabmux".into(),
        value: "1".into(),
        domain: "tabmux.invalid".into(),
        path: "/".into(),
        expires: None,
        secure: true,
        http_only: true,
        same_site: SameSite::Strict,
        partition: None,
    }
}

/// The cookies of one profile.
struct Jar {
    store: Store,
    vault: Vault,
    profile_id: String,
    /// What waits for the saved cookies. Nothing can wait once they are in.
    waiting: RefCell<Option<Vec<Then>>>,
    has_changed: Cell<bool>,
    /// How many times WebKit was asked for all cookies and did not answer yet.
    asked: Cell<usize>,
    /// All cookies when WebKit was last asked, those of this session included.
    known: RefCell<Vec<Cookie>>,
}

thread_local! {
    static JARS: RefCell<HashMap<String, Rc<Jar>>> = RefCell::default();
}

fn jars() -> Vec<Rc<Jar>> {
    JARS.with_borrow(|jars| jars.values().cloned().collect())
}

/// Takes over the cookies of a profile. Call this before its first page loads.
pub fn protect(store: impl FnOnce() -> Option<Store>, vault: &Vault, profile_id: &str) {
    if JARS.with_borrow(|jars| jars.contains_key(profile_id)) {
        return;
    }
    let Some(store) = store() else { return };
    let saved = vault.load(profile_id);
    let jar = Rc::new(Jar {
        store,
        vault: vault.clone(),
        profile_id: profile_id.into(),
        waiting: RefCell::new(Some(Vec::new())),
        has_changed: Cell::default(),
        asked: Cell::default(),
        known: RefCell::new(saved.clone()),
    });
    JARS.with_borrow_mut(|jars| jars.insert(profile_id.into(), jar.clone()));
    let filled = Rc::downgrade(&jar);
    jar.fill(saved, move || {
        let Some(jar) = filled.upgrade() else { return };
        let changed = Rc::downgrade(&jar);
        jar.store.on_change(move || {
            if let Some(jar) = changed.upgrade() {
                jar.changed();
            }
        });
        let waiting = jar.waiting.borrow_mut().take();
        waiting.into_iter().flatten().for_each(|then| then());
    });
}

/// Runs `then` as soon as the cookies of a profile are in. Says no if they already are.
pub fn wait(profile_id: &str, then: impl FnOnce() + 'static) -> bool {
    let jar = JARS.with_borrow(|jars| jars.get(profile_id).cloned());
    jar.is_some_and(|jar| match jar.waiting.borrow_mut().as_mut() {
        Some(waiting) => {
            waiting.push(Box::new(then));
            true
        }
        None => false,
    })
}

/// Call this after a page has loaded. WebKit reports changes by itself, but not that it
/// crashed, and nothing at all afterwards.
pub fn look(profile_id: &str) {
    let jar = JARS.with_borrow(|jars| jars.get(profile_id).cloned());
    if let Some(jar) = jar {
        jar.changed();
    }
}

/// Saves nothing more of a profile, because it was deleted.
pub fn forget(profile_id: &str) {
    JARS.with_borrow_mut(|jars| jars.remove(profile_id));
}

/// Saves what is not saved yet, and nothing after that.
pub fn finish() {
    // The news of the last change may still be on its way, so all are asked.
    let jars = jars();
    jars.iter().for_each(|jar| jar.save());
    let end = Instant::now() + LAST_CALL;
    while jars.iter().any(|jar| jar.asked.get() > 0) && Instant::now() < end {
        spin();
    }
    JARS.with_borrow_mut(HashMap::clear);
}

impl Jar {
    fn fill(&self, mut cookies: Vec<Cookie>, done: impl FnOnce() + 'static) {
        cookies.push(mark());
        self.store.fill(&cookies, done);
    }

    fn changed(self: &Rc<Self>) {
        if !self.has_changed.replace(true) {
            let jar = Rc::downgrade(self);
            pause(COLLECT, move || {
                if let Some(jar) = jar.upgrade() {
                    jar.has_changed.set(false);
                    jar.save();
                }
            });
        }
    }

    fn save(self: &Rc<Self>) {
        // Before the saved cookies are in, WebKit has only a part of them.
        if self.waiting.borrow().is_some() {
            return;
        }
        self.asked.set(self.asked.get() + 1);
        let jar = self.clone();
        self.store.read(move |cookies| {
            jar.asked.set(jar.asked.get() - 1);
            let Some(mut cookies) = cookies else { return };
            let count = cookies.len();
            cookies.retain(|cookie| !cookie.replaces(&mark()));
            if cookies.len() == count {
                let all = merge(jar.known.borrow().clone(), cookies);
                let filled = Rc::downgrade(&jar);
                return jar.fill(all, move || {
                    if let Some(jar) = filled.upgrade() {
                        jar.changed();
                    }
                });
            }
            if *jar.known.borrow() == cookies {
                return;
            }
            match jar.vault.store(&jar.profile_id, &cookies) {
                Ok(()) => *jar.known.borrow_mut() = cookies,
                Err(e) => eprintln!("tabmux: could not save logins: {e}"),
            }
        });
    }
}
