//! The cookies WebKitGTK holds.

use crate::browser::vault::{Cookie, SameSite};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use webkit2gtk::glib::translate::{FromGlibPtrContainer, ToGlibPtr};
use webkit2gtk::glib::{self, DateTime, MainContext};
use webkit2gtk::{gio, CookieManager, CookieManagerExt, CookiePersistentStorage};

pub fn pause(time: Duration, then: impl FnOnce() + 'static) {
    glib::timeout_add_local_once(time, then);
}

/// Lets WebKit answer.
pub fn spin() {
    if !MainContext::default().iteration(false) {
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub struct Store(CookieManager);

impl Store {
    /// Tauri has named a file for the cookies. From here on they go nowhere.
    pub fn new(cookies: CookieManager) -> Self {
        cookies.set_persistent_storage("/dev/null", CookiePersistentStorage::Text);
        Self(cookies)
    }

    pub fn on_change(&self, then: impl Fn() + 'static) {
        self.0.connect_changed(move |_| then());
    }

    pub fn fill(&self, cookies: &[Cookie], done: impl FnOnce() + 'static) {
        if cookies.is_empty() {
            return done();
        }
        let left = Rc::new(Cell::new(cookies.len()));
        let done = Rc::new(Cell::new(Some(done)));
        for cookie in cookies {
            let (left, done) = (left.clone(), done.clone());
            let mut cookie = to_soup(cookie);
            self.0
                .add_cookie(&mut cookie, gio::Cancellable::NONE, move |_| {
                    left.set(left.get() - 1);
                    if left.get() == 0 {
                        done.take().into_iter().for_each(|done| done());
                    }
                });
        }
    }

    /// Asks for all cookies, which the library in use does not offer.
    pub fn read(&self, done: impl FnOnce(Option<Vec<Cookie>>) + 'static) {
        type Done = Box<dyn FnOnce(Option<Vec<Cookie>>)>;
        unsafe extern "C" fn answered(
            cookies: *mut glib::gobject_ffi::GObject,
            result: *mut gio::ffi::GAsyncResult,
            done: glib::ffi::gpointer,
        ) {
            let done: Box<Done> = Box::from_raw(done.cast());
            let mut error = std::ptr::null_mut();
            let list =
                webkit_cookie_manager_get_all_cookies_finish(cookies.cast(), result, &mut error);
            if !error.is_null() {
                glib::ffi::g_error_free(error);
                return done(None);
            }
            let list: Vec<soup::Cookie> = FromGlibPtrContainer::from_glib_full(list);
            done(Some(list.into_iter().filter_map(from_soup).collect()));
        }
        let done: Box<Done> = Box::new(Box::new(done));
        // SAFETY: WebKit calls `answered` exactly once, on this thread.
        unsafe {
            webkit_cookie_manager_get_all_cookies(
                self.0.to_glib_none().0,
                std::ptr::null_mut(),
                Some(answered),
                Box::into_raw(done).cast(),
            );
        }
    }
}

fn to_soup(cookie: &Cookie) -> soup::Cookie {
    let mut soup = soup::Cookie::new(
        &cookie.name,
        &cookie.value,
        &cookie.domain,
        &cookie.path,
        -1,
    );
    if let Some(at) = cookie
        .expires
        .and_then(|at| DateTime::from_unix_utc(at).ok())
    {
        soup.set_expires(&at);
    }
    soup.set_secure(cookie.secure);
    soup.set_http_only(cookie.http_only);
    soup.set_same_site_policy(match cookie.same_site {
        SameSite::None => soup::SameSitePolicy::None,
        SameSite::Lax => soup::SameSitePolicy::Lax,
        SameSite::Strict => soup::SameSitePolicy::Strict,
    });
    soup
}

fn from_soup(mut soup: soup::Cookie) -> Option<Cookie> {
    Some(Cookie {
        name: soup.name()?.into(),
        value: soup.value().unwrap_or_default().into(),
        domain: soup.domain()?.into(),
        path: soup.path()?.into(),
        expires: soup.expires().map(|at| at.to_unix()),
        secure: soup.is_secure(),
        http_only: soup.is_http_only(),
        same_site: match soup.same_site_policy() {
            soup::SameSitePolicy::Lax => SameSite::Lax,
            soup::SameSitePolicy::Strict => SameSite::Strict,
            _ => SameSite::None,
        },
        partition: None,
    })
}

unsafe extern "C" {
    fn webkit_cookie_manager_get_all_cookies(
        cookies: *mut webkit2gtk::ffi::WebKitCookieManager,
        cancellable: *mut gio::ffi::GCancellable,
        answered: gio::ffi::GAsyncReadyCallback,
        data: glib::ffi::gpointer,
    );
    fn webkit_cookie_manager_get_all_cookies_finish(
        cookies: *mut webkit2gtk::ffi::WebKitCookieManager,
        result: *mut gio::ffi::GAsyncResult,
        error: *mut *mut glib::ffi::GError,
    ) -> *mut glib::ffi::GList;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_survive_the_way_to_webkit_and_back() {
        let mut cookie = Cookie {
            name: "a".into(),
            value: "ä=;\" ".into(),
            domain: ".a.example".into(),
            path: "/x".into(),
            expires: Some(4_000_000_000),
            secure: true,
            http_only: false,
            same_site: SameSite::Strict,
            partition: None,
        };
        assert_eq!(from_soup(to_soup(&cookie)), Some(cookie.clone()));
        cookie = Cookie {
            value: String::new(),
            domain: "a.example".into(),
            expires: None,
            secure: false,
            http_only: true,
            same_site: SameSite::None,
            ..cookie
        };
        assert_eq!(from_soup(to_soup(&cookie)), Some(cookie));
    }
}
