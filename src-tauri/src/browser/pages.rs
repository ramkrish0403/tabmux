//! The live pages. Each browser tab is a native view placed over the page area
//! of the interface. Sign-in popups are small windows of their own.

#[cfg(target_os = "macos")]
use super::macos;
use super::policy::{navigation_for, opens_as_tab, popup_title, unique_download_path, Navigation};
use super::throttle::{Next, PageChange, Throttle};
use super::{cookies, icons, Logins};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tabmux_protocol::{ClientRequest, MAX_BROWSER_URL_LEN};
use tauri::webview::{
    DownloadEvent, NewWindowFeatures, NewWindowResponse, PermissionResponse, WebviewBuilder,
};
use tauri::{
    AppHandle, Emitter, EventTarget, LogicalPosition, LogicalSize, Manager, Url, Webview,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry,
};
use tauri_plugin_opener::OpenerExt;

/// Marks page views, so the shortcut handler can tell them from the interface.
#[cfg(target_os = "linux")]
pub const PAGE_WIDGET: &str = "tabmux-page";

/// How the labels of pages start.
pub const TAB_PAGE: &str = "browser-";
pub const POPUP_PAGE: &str = "popup-";

#[cfg(target_os = "linux")]
type Watch = ();
#[cfg(target_os = "macos")]
type Watch = macos::Watch;

/// Where a profile's logins are: a folder on Linux, a name the system knows on macOS.
#[cfg(target_os = "linux")]
pub type Storage = std::path::PathBuf;
#[cfg(target_os = "macos")]
pub type Storage = [u8; 16];

/// A place in the interface, in CSS pixels.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn position(self) -> LogicalPosition<f64> {
        LogicalPosition::new(self.x, self.y)
    }

    fn size(self) -> LogicalSize<f64> {
        LogicalSize::new(self.w.max(1.0), self.h.max(1.0))
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Go {
    Back,
    Forward,
    Reload,
    Stop,
}

/// The tab a page or popup belongs to, and the profile whose logins it uses.
#[derive(Clone)]
pub struct Origin {
    pub app: AppHandle,
    pub tab_id: String,
    pub profile_id: String,
    pub storage: Storage,
}

struct Page {
    webview: Webview,
    profile_id: String,
    _watch: Watch,
}

#[derive(Default)]
pub struct Pages {
    pages: Mutex<HashMap<String, Page>>,
    visible: Mutex<Option<String>>,
    /// Where a card of the interface shows through, given from the page's corner.
    #[cfg(target_os = "linux")]
    hole: Mutex<Option<Rect>>,
    throttle: Mutex<Throttle>,
    looks: Mutex<HashMap<String, Looks>>,
    /// Profiles whose downloads are handled already. On Linux the engine reports
    /// a download to every page of its profile, so only the first one listens.
    download_profiles: Mutex<HashSet<String>>,
}

/// A tab's searches for its site's icon. They may overtake each other.
#[derive(Default)]
struct Looks {
    started: u64,
    finished: u64,
    /// Which icons the page named the last time.
    mark: String,
}

/// Keeps a page from painting over the card of the interface, if there is one.
#[cfg(target_os = "linux")]
fn paint_around(page: &webkit2gtk::WebView, origin: Origin) {
    use gdk::prelude::GdkContextExt;
    use gtk::glib::{prelude::*, translate::ToGlibPtr, Propagation};
    use gtk::prelude::WidgetExt;
    page.connect_draw(move |page, painter| {
        let hole = *origin.pages().pages.hole.lock().unwrap();
        let page: &gtk::Widget = page.upcast_ref();
        let (Some(card), Some(paint)) = (hole, page.class().as_ref().draw) else {
            return Propagation::Proceed;
        };
        painter.add_region(&all_but(card));
        painter.clip();
        // GTK forgets the clip once this returns, so the page has to paint right here.
        unsafe { paint(page.to_glib_none().0, painter.to_raw_none()) };
        Propagation::Stop
    });
}

/// Everything outside a card with round corners.
#[cfg(target_os = "linux")]
fn all_but(card: Rect) -> gdk::cairo::Region {
    use gdk::cairo::{RectangleInt, Region};
    /// As in `.attention-card`.
    const RADIUS: i32 = 9;
    let (left, right) = (card.x.round() as i32, (card.x + card.w).ceil() as i32);
    let (top, bottom) = (card.y.round() as i32, (card.y + card.h).ceil() as i32);
    let region = Region::create_rectangle(&RectangleInt::new(0, 0, 30_000, 30_000));
    let free = |x: i32, y: i32, height: i32| {
        let _ = region.subtract_rectangle(&RectangleInt::new(
            left + x,
            y,
            right - left - 2 * x,
            height,
        ));
    };
    free(0, top + RADIUS, bottom - top - 2 * RADIUS);
    for line in 0..RADIUS {
        let (radius, up) = (f64::from(RADIUS), f64::from(RADIUS - line) - 0.5);
        let inset = (radius - (radius * radius - up * up).sqrt()).round() as i32;
        free(inset, top + line, 1);
        free(inset, bottom - 1 - line, 1);
    }
    region
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn emit(app: &AppHandle, event: &str, payload: serde_json::Value) {
    let _ = app.emit_to(EventTarget::webview("main"), event, payload);
}

/// Shows a short message in a browser tab's toolbar.
fn notice(app: &AppHandle, tab_id: Option<&str>, text: &str) {
    let payload = serde_json::json!({ "tab_id": tab_id, "text": text });
    emit(app, "browser-notice", payload);
}

fn page_stopped(app: &AppHandle, tab_id: &str) {
    let text = "This page stopped working. Reload to try again.";
    notice(app, Some(tab_id), text);
}

/// The program behind a view stopped. macOS reports this for the whole app.
#[cfg(target_os = "macos")]
pub fn view_stopped(view: &Webview) {
    match view.label().strip_prefix(TAB_PAGE) {
        Some(tab_id) => page_stopped(view.app_handle(), tab_id),
        None => drop(view.reload()),
    }
}

/// Accepts what a tab may load as its own address.
pub fn tab_url(url: &str) -> Result<Url, String> {
    if url.len() > MAX_BROWSER_URL_LEN {
        return Err("This address is too long.".into());
    }
    let parsed = Url::parse(url).map_err(|_| format!("Not a web address: {url}"))?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed),
        "about" if parsed.path() == "blank" => Ok(parsed),
        _ => Err(format!("Not a web address: {url}")),
    }
}

impl Pages {
    fn get(&self, tab_id: &str) -> Result<Webview, String> {
        let pages = self.pages.lock().unwrap();
        let page = pages.get(tab_id).ok_or("This page is not open.")?;
        Ok(page.webview.clone())
    }

    pub fn show(&self, origin: &Origin, url: &str, rect: Rect) -> Result<(), String> {
        match self.get(&origin.tab_id) {
            Ok(page) => {
                self.set_rect(&origin.tab_id, rect)?;
                page.show().map_err(text)?;
            }
            Err(_) => {
                let page = open_page(origin, tab_url(url)?, rect)?;
                let mut pages = self.pages.lock().unwrap();
                pages.insert(origin.tab_id.clone(), page);
            }
        }
        *self.visible.lock().unwrap() = Some(origin.tab_id.clone());
        for (id, page) in self.pages.lock().unwrap().iter() {
            if *id != origin.tab_id {
                page.webview.hide().map_err(text)?;
            }
        }
        Ok(())
    }

    pub fn set_rect(&self, tab_id: &str, rect: Rect) -> Result<(), String> {
        self.get(tab_id)?
            .set_bounds(tauri::Rect {
                position: rect.position().into(),
                size: rect.size().into(),
            })
            .map_err(text)
    }

    /// Leaves a part of every page free, so that the interface shows through and gets
    /// the mouse there. The page itself does not notice.
    #[cfg(target_os = "linux")]
    pub fn cut_out(&self, card: Option<Rect>) {
        *self.hole.lock().unwrap() = card;
        for page in self.pages.lock().unwrap().values() {
            let _ = page.webview.with_webview(move |view| {
                use gtk::prelude::WidgetExt;
                let view = view.inner();
                // The shape only counts for the mouse. `paint_around` does the rest.
                if let Some(window) = view.window() {
                    window.shape_combine_region(card.map(all_but).as_ref(), 0, 0);
                }
                view.queue_draw();
            });
        }
    }

    pub fn hide_all(&self, app: &AppHandle) {
        for page in self.pages.lock().unwrap().values() {
            let _ = page.webview.hide();
        }
        if self.visible.lock().unwrap().take().is_some() {
            // Otherwise the hidden page would keep the keyboard.
            let _ = self.focus(app, None);
        }
    }

    pub fn retain(&self, live_ids: &[String]) {
        let live = |id: &str| live_ids.iter().any(|l| l == id);
        self.pages.lock().unwrap().retain(|id, page| {
            let keep = live(id);
            if !keep {
                let _ = page.webview.close();
            }
            keep
        });
        self.throttle.lock().unwrap().retain(live);
        self.looks.lock().unwrap().retain(|id, _| live(id));
        let mut visible = self.visible.lock().unwrap();
        if visible.as_deref().is_some_and(|id| !live(id)) {
            *visible = None;
        }
    }

    pub fn navigate(&self, tab_id: &str, url: &str) -> Result<(), String> {
        let url = tab_url(url)?;
        self.get(tab_id)?.navigate(url).map_err(text)
    }

    pub fn go(&self, tab_id: &str, action: Go) -> Result<(), String> {
        let page = self.get(tab_id)?;
        #[cfg(target_os = "linux")]
        let result = page.with_webview(move |view| {
            use webkit2gtk::WebViewExt;
            let view = view.inner();
            match action {
                Go::Back => view.go_back(),
                Go::Forward => view.go_forward(),
                Go::Reload => view.reload(),
                Go::Stop => view.stop_loading(),
            }
        });
        #[cfg(target_os = "macos")]
        let result = page.with_webview(move |page| macos::go(&page, action));
        result.map_err(text)
    }

    pub fn zoom(&self, tab_id: &str, factor: f64) -> Result<(), String> {
        let factor = if factor.is_finite() { factor } else { 1.0 };
        self.get(tab_id)?
            .set_zoom(factor.clamp(0.25, 5.0))
            .map_err(text)
    }

    pub fn focus(&self, app: &AppHandle, tab_id: Option<&str>) -> Result<(), String> {
        let target = match tab_id {
            Some(id) => self.get(id)?,
            None => app.get_webview("main").ok_or("no interface")?,
        };
        target.set_focus().map_err(text)
    }

    pub fn close_profile(&self, app: &AppHandle, profile_id: &str) {
        self.close_where(app, |id| id == profile_id);
    }

    pub fn close_all(&self, app: &AppHandle) {
        self.close_where(app, |_| true);
    }

    fn close_where(&self, app: &AppHandle, matches: impl Fn(&str) -> bool) {
        for (label, window) in app.webview_windows() {
            if popup_profile(&label).is_some_and(&matches) {
                let _ = window.destroy();
            }
        }
        self.pages.lock().unwrap().retain(|_, page| {
            let close = matches(&page.profile_id);
            if close {
                let _ = page.webview.close();
            }
            !close
        });
    }

    /// Whether a new page of this profile should listen for downloads.
    fn handles_downloads(&self, profile_id: &str) -> bool {
        !cfg!(target_os = "linux")
            || self
                .download_profiles
                .lock()
                .unwrap()
                .insert(profile_id.to_string())
    }
}

impl Origin {
    fn pages(&self) -> tauri::State<'_, super::Browser> {
        self.app.state::<super::Browser>()
    }

    /// Downloads are announced in the tab the user is looking at.
    fn download_notice(&self, text: String) {
        let tab_id = self.pages().pages.visible.lock().unwrap().clone();
        notice(&self.app, tab_id.as_deref(), &text);
    }

    fn open_externally(&self, url: &Url) {
        let _ = self.app.opener().open_url(url.as_str(), None::<&str>);
    }

    /// Decides whether a page goes to an address. On Linux, `decide_navigation` does.
    fn may_follow(&self, url: &Url) -> bool {
        #[cfg(target_os = "macos")]
        if opens_as_tab(url, macos::clicked_for_tab()) {
            self.open_tab_beside(url.to_string());
            return false;
        }
        self.may_load(url)
    }

    fn may_load(&self, url: &Url) -> bool {
        let rule = navigation_for(url);
        if rule == Navigation::OpenExternally {
            self.open_externally(url);
        }
        rule == Navigation::Allow
    }

    fn on_download(&self, event: DownloadEvent<'_>) -> bool {
        let name = |path: &std::path::Path| {
            let name = path.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        };
        match event {
            DownloadEvent::Requested { destination, .. } => {
                let folder = dirs::download_dir().or_else(dirs::home_dir);
                let Some(folder) = folder else {
                    return false;
                };
                *destination = unique_download_path(&folder, &name(destination));
                self.download_notice(format!("Downloading {}…", name(destination)));
            }
            DownloadEvent::Finished { path, success, .. } => {
                let name = path.map_or_else(|| "file".into(), |p| name(&p));
                self.download_notice(if success {
                    format!("Saved {name} to Downloads")
                } else {
                    "Download failed".into()
                });
            }
            _ => {}
        }
        true
    }

    /// Tells the daemon what the page shows now.
    pub fn page_changed(&self, change: PageChange) {
        let record = |now| {
            let browser = self.pages();
            let mut throttle = browser.pages.throttle.lock().unwrap();
            throttle.record(&self.tab_id, change, now)
        };
        match record(Instant::now()) {
            Next::Send(change) => self.send(change),
            Next::FlushIn(delay) => {
                let origin = self.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let change = {
                        let browser = origin.pages();
                        let mut throttle = browser.pages.throttle.lock().unwrap();
                        throttle.flush(&origin.tab_id, Instant::now())
                    };
                    if let Some(change) = change {
                        origin.send(change);
                    }
                });
            }
            Next::Nothing => {}
        }
    }

    fn send(&self, change: PageChange) {
        self.request(ClientRequest::UpdateBrowserTab {
            tab_id: self.tab_id.clone(),
            url: change.url,
            title: change.title,
        });
        self.look_for_icon(false);
    }

    pub fn has_loaded(&self) {
        cookies::look(&self.profile_id);
        self.look_for_icon(true);
    }

    /// Finds the icon of the site a tab shows. A page can change its icon at any
    /// time, mostly together with its title. Without `reload`, nothing is fetched
    /// unless the page names other icons than before.
    fn look_for_icon(&self, reload: bool) {
        let origin = self.clone();
        // WebKit may call from inside `Pages`, which is locked then.
        tauri::async_runtime::spawn(async move {
            let browser = origin.pages();
            let Ok(page) = browser.pages.get(&origin.tab_id) else {
                return;
            };
            let (look, known) = {
                let mut looks = browser.pages.looks.lock().unwrap();
                let tab = looks.entry(origin.tab_id.clone()).or_default();
                tab.started += 1;
                (tab.started, if reload { "" } else { &tab.mark }.to_string())
            };
            let script = icons::find_script(&known);
            let done = origin.clone();
            run_script(&page, script, move |answer| done.icon_found(look, &answer));
        });
    }

    fn icon_found(&self, look: u64, answer: &str) {
        let Some(answer) = icons::Answer::parse(answer) else {
            return;
        };
        let origin = self.clone();
        tauri::async_runtime::spawn(async move {
            let (site, mark) = (answer.site.clone(), answer.mark.clone());
            let icon = answer.image().await;
            let browser = origin.pages();
            {
                let mut looks = browser.pages.looks.lock().unwrap();
                let Some(tab) = looks.get_mut(&origin.tab_id) else {
                    return;
                };
                if look < tab.finished {
                    return;
                }
                tab.finished = look;
                tab.mark = mark;
            }
            if let Some(icon) = browser.icons.update(&origin.tab_id, &site, icon) {
                let payload = serde_json::json!({ "tab_id": origin.tab_id, "icon": icon });
                emit(&origin.app, "browser-icon", payload);
            }
        });
    }

    /// Tells the toolbar whether to offer Stop, Back and Forward.
    pub fn report_status(&self, loading: bool, can_go_back: bool, can_go_forward: bool) {
        let payload = serde_json::json!({
            "tab_id": self.tab_id,
            "loading": loading,
            "can_go_back": can_go_back,
            "can_go_forward": can_go_forward,
        });
        emit(&self.app, "browser-status", payload);
    }

    fn open_tab_beside(&self, url: String) {
        self.request(ClientRequest::OpenBrowserTab {
            workspace_id: None,
            source_tab_id: Some(self.tab_id.clone()),
            url,
            profile_id: Some(self.profile_id.clone()),
            reuse: false,
        });
    }

    fn request(&self, request: ClientRequest) {
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            // The tab may be gone by now, which is fine.
            if let Some(client) = app.state::<crate::AppState>().existing_client().await {
                let _ = client.request(request).await;
            }
        });
    }
}

/// Runs a script beside the page's own ones, which can neither see nor change it.
#[cfg(target_os = "linux")]
fn run_script(page: &Webview, script: String, done: impl FnOnce(String) + Send + 'static) {
    use webkit2gtk::{gio::Cancellable, WebViewExt};
    let _ = page.with_webview(move |view| {
        let finished = move |result: Result<_, _>| {
            if let Ok(value) = result {
                done(ToString::to_string(&value));
            }
        };
        let world = Some("tabmux");
        let view = view.inner();
        view.call_async_javascript_function(
            &script,
            None,
            world,
            None,
            Cancellable::NONE,
            finished,
        );
    });
}

#[cfg(target_os = "macos")]
fn run_script(page: &Webview, script: String, done: impl FnOnce(String) + Send + 'static) {
    let _ = page.with_webview(move |page| macos::run_script(&page, &script, done));
}

/// The rules every page follows, in a tab or in a popup. The two builders have
/// the same functions but no common trait.
macro_rules! with_page_rules {
    ($builder:expr, $origin:expr) => {{
        let (nav, opener) = ($origin.clone(), $origin.clone());
        let mut builder = $builder
            // Tauri's own handling keeps dropped files from the page.
            .disable_drag_drop_handler()
            .on_navigation(move |url| nav.may_follow(url))
            .on_permission_request(|_, _| PermissionResponse::Deny)
            .on_new_window(move |url, features| open_popup(&opener, &url, features));
        #[cfg(target_os = "linux")]
        {
            builder = builder.data_directory($origin.storage.clone());
        }
        #[cfg(target_os = "macos")]
        {
            builder = builder
                .profile_identifier($origin.storage)
                .user_agent(&macos::USER_AGENT);
        }
        if $origin.pages().pages.handles_downloads(&$origin.profile_id) {
            let downloads = $origin.clone();
            builder = builder.on_download(move |_, event| downloads.on_download(event));
        }
        builder
    }};
}

fn open_page(origin: &Origin, url: Url, rect: Rect) -> Result<Page, String> {
    let window = origin.app.get_window("main").ok_or("no main window")?;
    let label = format!("{TAB_PAGE}{}", origin.tab_id);
    // The page only reports later addresses, and this one may never load.
    origin.page_changed(PageChange {
        url: Some(url.to_string()),
        title: None,
    });
    #[cfg(target_os = "macos")]
    if let Ok(Logins::Encrypted(vault)) = origin.pages().logins() {
        macos::protect_logins(&origin.profile_id, &vault);
    }
    let titled = origin.clone();
    let builder = with_page_rules!(
        WebviewBuilder::new(label, WebviewUrl::External(url)),
        origin
    )
    // The interface gives it the keyboard. On a Mac a focused page also brings tabmux
    // in front of other programs, even if an agent opened it with `tabmux open`.
    .focused(false)
    .on_document_title_changed(move |_, title| {
        titled.page_changed(PageChange {
            title: Some(title),
            url: None,
        });
    });
    let webview = window
        .add_child(builder, rect.position(), rect.size())
        .map_err(text)?;
    Ok(Page {
        _watch: watch_page(&webview, origin.clone())?,
        webview,
        profile_id: origin.profile_id.clone(),
    })
}

fn popup_label(profile_id: &str) -> String {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{POPUP_PAGE}{n}-{profile_id}")
}

fn popup_profile(label: &str) -> Option<&str> {
    let (_, profile_id) = label.strip_prefix(POPUP_PAGE)?.split_once('-')?;
    Some(profile_id)
}

/// Opens a window a page asked for. It stays connected to that page, which
/// "Sign in with…" needs to finish.
fn open_popup(origin: &Origin, url: &Url, features: NewWindowFeatures) -> NewWindowResponse<Wry> {
    if !origin.may_load(url) {
        return NewWindowResponse::Deny;
    }
    // On Linux, `decide_navigation` does this before a window is asked for.
    #[cfg(target_os = "macos")]
    if opens_as_tab(url, macos::opened_by_link()) {
        origin.open_tab_beside(url.to_string());
        return NewWindowResponse::Deny;
    }
    let blank = Url::parse("about:blank").expect("a valid address");
    let builder = WebviewWindowBuilder::new(
        &origin.app,
        popup_label(&origin.profile_id),
        WebviewUrl::External(blank),
    );
    #[cfg(target_os = "macos")]
    let builder = builder.on_page_load(|window, page| {
        // The new page's title may come late or never.
        let started = page.event() == tauri::webview::PageLoadEvent::Started;
        if started && matches!(page.url().scheme(), "http" | "https") {
            let _ = window.set_title(&popup_title(page.url(), ""));
        }
    });
    let window = with_page_rules!(builder, origin)
        .title(popup_title(url, ""))
        .inner_size(520.0, 680.0)
        .window_features(features)
        .on_document_title_changed(|window, title| set_popup_title(&window, &title))
        .build();
    match window {
        Ok(window) => {
            watch_popup(&window, origin.clone());
            NewWindowResponse::Create { window }
        }
        Err(e) => {
            eprintln!("tabmux: could not open a popup: {e}");
            NewWindowResponse::Deny
        }
    }
}

fn set_popup_title(window: &WebviewWindow, title: &str) {
    if let Ok(url) = window.url() {
        let _ = window.set_title(&popup_title(&url, title));
    }
}

/// Tauri and its plugins add scripts to every page. Websites must not get them: the
/// dialog plugin's `confirm()` always counts as "yes", and the opener plugin breaks
/// links that open a new tab. Call this before the page starts loading.
#[cfg(target_os = "linux")]
fn remove_injected_scripts(view: &webkit2gtk::WebView) {
    use webkit2gtk::{UserContentManagerExt, WebViewExt};
    if let Some(manager) = view.user_content_manager() {
        manager.remove_all_scripts();
    }
}

/// Links that ask for a new tab become browser tabs. WebKit reports them before
/// windows opened by scripts, which go on to `open_popup`.
///
/// This replaces Tauri's handler, which hides the mouse button and `Ctrl` from
/// `may_load` and answers before any other handler is asked.
#[cfg(target_os = "linux")]
fn decide_navigation(view: &webkit2gtk::WebView, origin: Origin) {
    use gtk::gdk::ModifierType;
    use webkit2gtk::glib::{gobject_ffi, prelude::*, translate::IntoGlib};
    use webkit2gtk::{
        NavigationPolicyDecision, NavigationPolicyDecisionExt, NavigationType, PolicyDecisionExt,
        PolicyDecisionType, URIRequestExt, WebViewExt,
    };
    // SAFETY: `view` is a live object of the type that has this signal.
    unsafe {
        let signal =
            gobject_ffi::g_signal_lookup(c"decide-policy".as_ptr(), view.type_().into_glib());
        gobject_ffi::g_signal_handlers_disconnect_matched(
            view.as_ptr().cast(),
            gobject_ffi::G_SIGNAL_MATCH_ID,
            signal,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
    view.connect_decide_policy(move |_, decision, kind| {
        let new_window = match kind {
            PolicyDecisionType::NewWindowAction => true,
            PolicyDecisionType::NavigationAction => false,
            _ => return false,
        };
        let action = decision
            .downcast_ref::<NavigationPolicyDecision>()
            .and_then(|d| d.navigation_action());
        let Some(action) = action else { return false };
        let url = action.request().and_then(|r| r.uri());
        let Some(url) = url.and_then(|url| Url::parse(&url).ok()) else {
            return false;
        };
        let from_link = action.navigation_type() == NavigationType::LinkClicked;
        let ctrl = ModifierType::from_bits_truncate(action.modifiers());
        let wants_tab = action.mouse_button() == 2 || ctrl.contains(ModifierType::CONTROL_MASK);
        if (new_window || wants_tab) && opens_as_tab(&url, from_link) {
            decision.ignore();
            origin.open_tab_beside(url.to_string());
            return true;
        }
        if new_window {
            return false;
        }
        if origin.may_load(&url) {
            // The first page of a profile waits until its logins are in.
            let held = decision.clone();
            return cookies::wait(&origin.profile_id, move || held.use_());
        }
        decision.ignore();
        true
    });
}

/// Takes the cookies away from WebKit, which would write them down as plain text.
#[cfg(target_os = "linux")]
fn protect_logins(view: &webkit2gtk::WebView, origin: &Origin) {
    use webkit2gtk::{WebContextExt, WebViewExt};
    if let Ok(Logins::Encrypted(vault)) = origin.pages().logins() {
        let store = || Some(cookies::Store::new(view.context()?.cookie_manager()?));
        cookies::protect(store, &vault, &origin.profile_id);
    }
}

/// Lets pages embedded in other sites keep their logins, as Chrome does. WebKit
/// refuses their cookies by default, and some sites then ask for another browser.
/// Popups share this setting with the page that opened them.
#[cfg(target_os = "linux")]
fn accept_embedded_cookies(view: &webkit2gtk::WebView) {
    use webkit2gtk::{CookieAcceptPolicy, CookieManagerExt, WebContextExt, WebViewExt};
    if let Some(cookies) = view.context().and_then(|context| context.cookie_manager()) {
        cookies.set_accept_policy(CookieAcceptPolicy::Always);
    }
}

#[cfg(target_os = "linux")]
fn watch_page(page: &Webview, origin: Origin) -> Result<(), String> {
    use gtk::prelude::WidgetExt;
    use webkit2gtk::WebViewExt;
    page.with_webview(move |view| {
        let view = view.inner();
        view.set_widget_name(PAGE_WIDGET);
        protect_logins(&view, &origin);
        accept_embedded_cookies(&view);
        remove_injected_scripts(&view);
        decide_navigation(&view, origin.clone());
        paint_around(&view, origin.clone());
        let moved = origin.clone();
        view.connect_uri_notify(move |view| {
            let url = view.uri().map(|u| u.to_string());
            if url.as_deref().is_some_and(|u| tab_url(u).is_ok()) {
                moved.page_changed(PageChange { url, title: None });
            }
        });
        let status = origin.clone();
        let report = move |view: &webkit2gtk::WebView| {
            status.report_status(view.is_loading(), view.can_go_back(), view.can_go_forward());
        };
        view.connect_is_loading_notify(report.clone());
        let loaded = origin.clone();
        view.connect_is_loading_notify(move |view| {
            if !view.is_loading() {
                loaded.has_loaded();
            }
        });
        view.connect_uri_notify(report);
        view.connect_web_process_terminated(move |_, _| {
            page_stopped(&origin.app, &origin.tab_id);
        });
    })
    .map_err(text)
}

#[cfg(target_os = "linux")]
fn watch_popup(window: &WebviewWindow, origin: Origin) {
    use gtk::prelude::WidgetExt;
    use webkit2gtk::WebViewExt;
    let handle = window.clone();
    let _ = window.with_webview(move |view| {
        let view = view.inner();
        remove_injected_scripts(&view);
        decide_navigation(&view, origin);
        let moved = handle.clone();
        view.connect_uri_notify(move |view| {
            set_popup_title(&moved, &view.title().unwrap_or_default());
        });
        // A page that closes itself takes its view along, but not the window.
        view.connect_destroy(move |_| {
            let _ = handle.destroy();
        });
    });
}

#[cfg(target_os = "macos")]
fn watch_page(page: &Webview, origin: Origin) -> Result<Watch, String> {
    let label = page.label().to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    page.with_webview(move |page| {
        macos::prepare(&page, &label);
        let _ = tx.send(macos::watch(&page, origin));
    })
    .map_err(text)?;
    // Pages open on the main thread, where the code above has run by now.
    rx.try_recv().map_err(text)
}

#[cfg(target_os = "macos")]
fn watch_popup(window: &WebviewWindow, _: Origin) {
    let label = window.label().to_string();
    let _ = window.with_webview(move |page| macos::prepare(&page, &label));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Otherwise macOS lets the content of the window begin under the title bar. The
    /// interface starts below it and pages do not, so they cover their toolbar.
    #[test]
    fn pages_and_the_interface_measure_from_the_same_place_on_a_mac() {
        let config = include_str!("../../tauri.conf.json");
        let config: tauri::Config = serde_json::from_str(config).unwrap();
        for window in config.app.windows {
            assert_eq!(window.title_bar_style, tauri::TitleBarStyle::Transparent);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_page_leaves_out_the_card_but_not_its_round_corners() {
        let card = Rect {
            x: -4.0,
            y: 50.0,
            w: 280.0,
            h: 120.4,
        };
        let page = all_but(card);
        for (x, y) in [
            (100, 49),
            (276, 100),
            (100, 171),
            (275, 50),
            (275, 170),
            (5000, 5000),
        ] {
            assert!(page.contains_point(x, y), "{x} {y}");
        }
        for (x, y) in [(0, 60), (100, 50), (100, 170), (275, 100), (270, 53)] {
            assert!(!page.contains_point(x, y), "{x} {y}");
        }
    }

    #[test]
    fn popups_remember_their_profile() {
        let label = popup_label("6f0c-1");
        assert_eq!(popup_profile(&label), Some("6f0c-1"));
        assert_ne!(label, popup_label("6f0c-1"));
        for other in ["main", "browser-popup-1-x", "popup-"] {
            assert_eq!(popup_profile(other), None, "{other}");
        }
    }

    #[test]
    fn tabs_only_load_web_addresses() {
        for ok in [
            "https://a.example/",
            "http://localhost:3000/x",
            "about:blank",
        ] {
            assert!(tab_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "file:///etc/passwd",
            "tauri://localhost/",
            "data:text/html,x",
            "about:srcdoc",
            "x",
        ] {
            assert!(tab_url(bad).is_err(), "{bad}");
        }
        let long = format!("https://a.example/#{}", "x".repeat(MAX_BROWSER_URL_LEN));
        assert!(tab_url(&long).is_err_and(|message| message.len() < 200));
    }
}
