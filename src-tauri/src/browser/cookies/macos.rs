//! The cookies WebKit holds on macOS.

use crate::browser::vault::{Cookie, SameSite};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{
    ns_string, NSArray, NSDate, NSDefaultRunLoopMode, NSHTTPCookie, NSHTTPCookieDomain,
    NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookiePropertyKey,
    NSHTTPCookieSecure, NSHTTPCookieValue, NSHTTPCookieVersion, NSMutableDictionary, NSNumber,
    NSObject, NSObjectProtocol, NSRunLoop, NSString, NSTimer, NSUUID,
};
use objc2_web_kit::{WKHTTPCookieStore, WKHTTPCookieStoreObserver, WKWebsiteDataStore};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

pub fn pause(time: Duration, then: impl FnOnce() + 'static) {
    let then = Cell::new(Some(then));
    let fired = RcBlock::new(move |_: NonNull<NSTimer>| {
        if let Some(then) = then.take() {
            then();
        }
    });
    // SAFETY: The timer belongs to the main thread, like everything here.
    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_repeats_block(time.as_secs_f64(), false, &fired);
    }
}

/// Lets WebKit answer.
pub fn spin() {
    let soon = NSDate::dateWithTimeIntervalSinceNow(0.002);
    // SAFETY: A constant of the system.
    let mode = unsafe { NSDefaultRunLoopMode };
    NSRunLoop::mainRunLoop().acceptInputForMode_beforeDate(mode, &soon);
}

define_class!(
    // SAFETY: `NSObject` has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl WKHTTPCookieStoreObserver for Watcher {
        #[unsafe(method(cookiesDidChangeInCookieStore:))]
        fn changed(&self, _: &WKHTTPCookieStore) {
            (self.ivars())();
        }
    }
);

pub struct Store {
    cookies: Retained<WKHTTPCookieStore>,
    /// Goes away with the last page otherwise, and all cookies with it.
    _data: Retained<WKWebsiteDataStore>,
    /// WebKit does not keep it alive.
    watcher: RefCell<Option<Retained<Watcher>>>,
}

impl Store {
    /// The cookies of the profile with this name.
    pub fn new(name: [u8; 16]) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        // SAFETY: Pages of this profile get the same store from Tauri.
        let data =
            unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(name), mtm) };
        Some(Self {
            // SAFETY: This only reads a property.
            cookies: unsafe { data.httpCookieStore() },
            _data: data,
            watcher: RefCell::default(),
        })
    }

    pub fn on_change(&self, then: impl Fn() + 'static) {
        let mtm = self.cookies.mtm();
        let watcher = mtm.alloc::<Watcher>().set_ivars(Box::new(then));
        let watcher: Retained<Watcher> = unsafe { msg_send![super(watcher), init] };
        // SAFETY: `drop` takes it away again.
        unsafe {
            self.cookies
                .addObserver(ProtocolObject::from_ref(&*watcher))
        };
        *self.watcher.borrow_mut() = Some(watcher);
    }

    pub fn fill(&self, cookies: &[Cookie], done: impl FnOnce() + 'static) {
        let cookies: Vec<_> = cookies.iter().filter_map(to_system).collect();
        if cookies.is_empty() {
            return done();
        }
        let left = Rc::new(Cell::new(cookies.len()));
        let done = Rc::new(Cell::new(Some(done)));
        for cookie in cookies {
            let (left, done) = (left.clone(), done.clone());
            let added = RcBlock::new(move || {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    done.take().into_iter().for_each(|done| done());
                }
            });
            // SAFETY: WebKit answers on the main thread.
            unsafe {
                self.cookies
                    .setCookie_completionHandler(&cookie, Some(&added))
            };
        }
    }

    pub fn read(&self, done: impl FnOnce(Option<Vec<Cookie>>) + 'static) {
        let done = Cell::new(Some(done));
        let answered = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
            // SAFETY: WebKit passes a list, which may be empty.
            let cookies = unsafe { cookies.as_ref() };
            if let Some(done) = done.take() {
                done(Some(cookies.iter().map(|c| from_system(&c)).collect()));
            }
        });
        // SAFETY: WebKit answers on the main thread.
        unsafe { self.cookies.getAllCookies(&answered) };
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            // SAFETY: `on_change` added it.
            unsafe {
                self.cookies
                    .removeObserver(ProtocolObject::from_ref(&*watcher))
            };
        }
    }
}

/// Builds a cookie the way WebKit does.
fn to_system(cookie: &Cookie) -> Option<Retained<NSHTTPCookie>> {
    let about = NSMutableDictionary::<NSHTTPCookiePropertyKey, AnyObject>::new();
    // SAFETY: Constants of the system.
    let (name, value, domain, path, expires, secure, version) = unsafe {
        (
            NSHTTPCookieName,
            NSHTTPCookieValue,
            NSHTTPCookieDomain,
            NSHTTPCookiePath,
            NSHTTPCookieExpires,
            NSHTTPCookieSecure,
            NSHTTPCookieVersion,
        )
    };
    for (key, text) in [
        (name, &cookie.name),
        (value, &cookie.value),
        (domain, &cookie.domain),
        (path, &cookie.path),
    ] {
        about.insert(key, &*NSString::from_str(text));
    }
    about.insert(version, ns_string!("1"));
    if let Some(at) = cookie.expires {
        about.insert(expires, &*NSDate::dateWithTimeIntervalSince1970(at as f64));
    }
    if cookie.secure {
        about.insert(secure, &*NSNumber::new_bool(true));
    }
    if cookie.http_only {
        about.insert(ns_string!("HttpOnly"), &*NSNumber::new_bool(true));
    }
    let same_site = match cookie.same_site {
        SameSite::None => ns_string!("none"),
        SameSite::Lax => ns_string!("lax"),
        SameSite::Strict => ns_string!("strict"),
    };
    about.insert(ns_string!("SameSite"), same_site);
    if let Some(partition) = &cookie.partition {
        let partition = NSString::from_str(partition);
        about.insert(ns_string!("StoragePartition"), &*partition);
    }
    // SAFETY: All values have the types this expects.
    unsafe { NSHTTPCookie::cookieWithProperties(&about) }
}

fn from_system(cookie: &NSHTTPCookie) -> Cookie {
    let partition = cookie
        .properties()
        .and_then(|about| about.objectForKey(ns_string!("StoragePartition")))
        .and_then(|partition| partition.downcast::<NSString>().ok());
    let same_site = cookie.sameSitePolicy().map(|policy| policy.to_string());
    Cookie {
        name: cookie.name().to_string(),
        value: cookie.value().to_string(),
        domain: cookie.domain().to_string(),
        path: cookie.path().to_string(),
        expires: cookie
            .expiresDate()
            .map(|at| at.timeIntervalSince1970() as i64),
        secure: cookie.isSecure(),
        http_only: cookie.isHTTPOnly(),
        same_site: match same_site.as_deref() {
            Some("lax" | "Lax") => SameSite::Lax,
            Some("strict" | "Strict") => SameSite::Strict,
            _ => SameSite::None,
        },
        partition: partition.map(|partition| partition.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_survive_the_way_to_webkit_and_back() {
        // Apple shortens everything beyond 400 days.
        let tomorrow = NSDate::now().timeIntervalSince1970() as i64 + 86_400;
        let mut cookie = Cookie {
            name: "a".into(),
            value: "ä=;\" ".into(),
            domain: ".a.example".into(),
            path: "/x".into(),
            expires: Some(tomorrow),
            secure: true,
            http_only: false,
            same_site: SameSite::Strict,
            partition: Some("https://b.example".into()),
        };
        assert_eq!(from_system(&to_system(&cookie).unwrap()), cookie);
        cookie = Cookie {
            value: String::new(),
            domain: "a.example".into(),
            expires: None,
            secure: false,
            http_only: true,
            same_site: SameSite::None,
            partition: None,
            ..cookie
        };
        assert_eq!(from_system(&to_system(&cookie).unwrap()), cookie);
    }
}
