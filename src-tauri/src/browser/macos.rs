//! The parts of browser tabs that talk to macOS directly.

use super::cookies;
use super::messages::{Decision, Messages};
use super::pages::{tab_url, Go, Origin};
use super::policy::{error_page, safari_user_agent};
use super::throttle::PageChange;
use super::vault::Vault;
use block2::{DynBlock, RcBlock};
use dispatch2::MainThreadBound;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObject, Sel};
use objc2::{define_class, ffi, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSControlStateValueOn, NSEventModifierFlags,
    NSModalResponse, NSResponder, NSStandardKeyBindingResponding, NSTextField,
    NSUserInterfaceItemIdentification,
};
use objc2_foundation::{
    ns_string, NSBundle, NSDictionary, NSError, NSHomeDirectory, NSKeyValueChangeKey,
    NSKeyValueObservingOptions, NSObjectNSKeyValueObserverRegistration, NSObjectProtocol,
    NSProcessInfo, NSSize, NSString, NSTimer, NSURLErrorCancelled, NSURLErrorDomain,
    NSURLErrorFailingURLErrorKey, NSURLRequest, NSURL,
};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationType, WKUserContentController, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};
use std::cell::Cell;
use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::webview::PlatformWebview;
use tauri::{AppHandle, Manager};
use uuid::Uuid;

/// WebKit calls some of the functions below without saying which app they belong to.
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Safari's identity, with the version installed here.
pub static USER_AGENT: LazyLock<String> = LazyLock::new(|| {
    let info = "/Applications/Safari.app/Contents/Info";
    let installed = output("defaults", &["read", info, "CFBundleShortVersionString"]);
    safari_user_agent(installed.as_deref())
});

pub fn system_version() -> String {
    output("sw_vers", &["-productVersion"]).unwrap_or_default()
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_string())
}

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // macOS gives the keyboard to the window, not to the interface inside it.
    if let Some(interface) = app.get_webview("main") {
        let _ = interface.set_focus();
    }
    let view = app.get_window("main").and_then(|window| window.ns_view().ok());
    if let Some(view) = view {
        // SAFETY: This is the view around all pages, which lives as long as the window.
        let view: &AnyObject = unsafe { &*view.cast() };
        pass_on_commands(view.class());
    }
}

/// Asks the system to erase the logins of deleted profiles. It refuses while they
/// are in use, and then the next start tries again.
pub fn erase_logins(profiles: Vec<(String, [u8; 16])>) {
    let Some(app) = APP.get().filter(|_| !profiles.is_empty()) else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        let Ok(existing) = app.fetch_profile_identifiers().await else {
            return;
        };
        let mut gone = Vec::new();
        for (id, key) in profiles {
            if existing.contains(&key) {
                if let Err(e) = app.remove_profile(key).await {
                    eprintln!("tabmux: could not remove logins of a deleted profile: {e}");
                    continue;
                }
            }
            gone.push(id);
        }
        app.state::<super::Browser>().forget_erased(&gone);
    });
}

/// Where WebKit has a folder for each profile, called by its ID.
pub fn data_dir() -> PathBuf {
    let app = NSBundle::mainBundle().bundleIdentifier();
    // Started without the app around it, WebKit takes the name of the program.
    let app = app.unwrap_or_else(|| NSProcessInfo::processInfo().processName());
    let library = PathBuf::from(NSHomeDirectory().to_string()).join("Library/WebKit");
    library.join(app.to_string()).join("WebsiteDataStore")
}

/// Puts the saved logins of these profiles into WebKit, and waits until they are in.
pub async fn restore_logins(profiles: Vec<String>, vault: Vault) {
    let Some(app) = APP.get() else { return };
    // Every profile holds one end until it is ready. Nothing is ever sent.
    let (ready, mut all_ready) = tokio::sync::mpsc::channel::<()>(1);
    let _ = app.run_on_main_thread(move || {
        for id in profiles {
            protect_logins(&id, &vault);
            let ready = ready.clone();
            cookies::wait(&id, move || drop(ready));
        }
    });
    // Should WebKit never answer, pages still open, though signed out.
    let _ = tokio::time::timeout(Duration::from_secs(5), all_ready.recv()).await;
}

/// Call this before the first page of a profile opens.
pub fn protect_logins(profile_id: &str, vault: &Vault) {
    let store = || cookies::Store::new(Uuid::parse_str(profile_id).ok()?.into_bytes());
    cookies::protect(store, vault, profile_id);
}

fn view_of(page: &PlatformWebview) -> &WKWebView {
    // SAFETY: On macOS Tauri's handle is this page's `WKWebView`, which it keeps alive.
    unsafe { &*page.inner().cast() }
}

pub fn go(page: &PlatformWebview, action: Go) {
    let view = view_of(page);
    // SAFETY: Tauri calls this on the main thread.
    unsafe {
        match action {
            Go::Back => drop(view.goBack()),
            Go::Forward => drop(view.goForward()),
            Go::Reload => drop(view.reload()),
            Go::Stop => view.stopLoading(),
        }
    }
}

/// Prepares the page of a tab or popup. Call this before it starts loading. The
/// label tells `shortcuts.rs` which page has the keyboard.
pub fn prepare(page: &PlatformWebview, label: &str) {
    let view = view_of(page);
    // SAFETY: Tauri's handle is the controller of this page's scripts.
    let scripts: &WKUserContentController = unsafe { &*page.controller().cast() };
    // See `remove_injected_scripts` in `pages.rs`.
    unsafe { scripts.removeAllUserScripts() };
    // As on Linux, a page may open a window only when it is clicked.
    unsafe {
        let preferences = view.configuration().preferences();
        preferences.setJavaScriptCanOpenWindowsAutomatically(false);
    }
    view.setIdentifier(Some(&NSString::from_str(label)));
    complete_delegates(view);
}

/// Runs a script beside the page's own ones, which can neither see nor change it.
pub fn run_script(page: &PlatformWebview, script: &str, done: impl FnOnce(String) + 'static) {
    let view = view_of(page);
    let done = Cell::new(Some(done));
    let finished = RcBlock::new(move |value: *mut AnyObject, _: *mut NSError| {
        // SAFETY: WebKit passes the script's result, or null after an error.
        let text = unsafe { value.as_ref() }.and_then(|value| value.downcast_ref::<NSString>());
        if let (Some(done), Some(text)) = (done.take(), text) {
            done(text.to_string());
        }
    });
    // SAFETY: Tauri calls this on the main thread, and the script takes no arguments.
    unsafe {
        let world = WKContentWorld::worldWithName(ns_string!("tabmux"), view.mtm());
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(script),
            None,
            None,
            &world,
            Some(&finished),
        );
    }
}

// --- Address, loading and history ---

const OBSERVED: [&str; 4] = ["URL", "loading", "canGoBack", "canGoForward"];

struct Observed {
    view: Retained<WKWebView>,
    origin: Origin,
}

define_class!(
    // SAFETY: `NSObject` has no rules for subclasses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Observed]
    struct Observer;

    impl Observer {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            key: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            let Observed { view, origin } = self.ivars();
            if key.is_some_and(|key| key.isEqualToString(ns_string!("URL"))) {
                let url = unsafe { view.URL() }.and_then(|url| url.absoluteString());
                let url = url.map(|url| url.to_string());
                if url.as_deref().is_some_and(|url| tab_url(url).is_ok()) {
                    origin.page_changed(PageChange { url, title: None });
                }
            }
            unsafe { origin.report_status(view.isLoading(), view.canGoBack(), view.canGoForward()) };
            let loading = key.is_some_and(|key| key.isEqualToString(ns_string!("loading")));
            if loading && !unsafe { view.isLoading() } {
                origin.has_loaded();
            }
        }
    }

    unsafe impl NSObjectProtocol for Observer {}
);

impl Drop for Observer {
    fn drop(&mut self) {
        for key in OBSERVED {
            let key = NSString::from_str(key);
            // SAFETY: `watch` added this observer for the same keys.
            unsafe { self.ivars().view.removeObserver_forKeyPath(self, &key) };
        }
    }
}

/// Reports what a tab's page does until it is dropped.
pub struct Watch(#[allow(dead_code)] MainThreadBound<Retained<Observer>>);

pub fn watch(page: &PlatformWebview, origin: Origin) -> Watch {
    let view = view_of(page);
    let mtm = view.mtm();
    let observer = mtm.alloc::<Observer>().set_ivars(Observed {
        view: Retained::from(view),
        origin,
    });
    let observer: Retained<Observer> = unsafe { msg_send![super(observer), init] };
    for key in OBSERVED {
        // SAFETY: The observer keeps the page alive and removes itself when dropped.
        unsafe {
            view.addObserver_forKeyPath_options_context(
                &observer,
                &NSString::from_str(key),
                // The page may be loading already.
                NSKeyValueObservingOptions::Initial,
                std::ptr::null_mut(),
            );
        }
    }
    Watch(MainThreadBound::new(observer, mtm))
}

// --- Keys no page uses ---

type DoCommand = extern "C-unwind" fn(&NSResponder, Sel, Sel);

/// Tauri's own code, which `do_command` calls.
static TAURI_COMMAND: OnceLock<Imp> = OnceLock::new();

/// Lets `Cmd` keys that no page uses reach the menu bar. WebKit first asks the views
/// around the page whether they use the key. Tauri's view says nothing, and WebKit takes
/// that for a yes.
fn pass_on_commands(class: &AnyClass) {
    let name = sel!(doCommandBySelector:);
    let Some(method) = class.instance_method(name) else {
        return;
    };
    if TAURI_COMMAND.set(method.implementation()).is_err() {
        return;
    }
    // SAFETY: The function has the parameters macOS documents for this method.
    unsafe {
        ffi::class_replaceMethod(
            std::ptr::from_ref(class).cast_mut(),
            name,
            std::mem::transmute::<DoCommand, Imp>(do_command),
            c"v@::".as_ptr(),
        );
    }
}

extern "C-unwind" fn do_command(view: &NSResponder, name: Sel, command: Sel) {
    // SAFETY: macOS calls this on the main thread.
    let window = unsafe { view.nextResponder() };
    // While WebKit asks, it listens behind the window. At other times nobody does, and
    // the window would beep. It asks with `noop:` about keys without a meaning. Others
    // mean something to the window too: for Escape it leaves full screen.
    let asked = |window: &NSResponder| {
        command == sel!(noop:) && unsafe { window.nextResponder() }.is_some()
    };
    if let Some(window) = window.filter(|window| asked(window)) {
        return unsafe { window.doCommandBySelector(command) };
    }
    if let Some(original) = TAURI_COMMAND.get() {
        // SAFETY: This is the function `pass_on_commands` replaced with this one.
        let original = unsafe { std::mem::transmute::<Imp, DoCommand>(*original) };
        original(view, name, command);
    }
}

// --- What Tauri's web view leaves out ---

type Closed = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView);
type Alert =
    extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &NSString, &WKFrameInfo, &DynBlock<dyn Fn()>);
type Confirm = extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    &WKFrameInfo,
    &DynBlock<dyn Fn(Bool)>,
);
type Prompt = extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &NSString,
    Option<&NSString>,
    &WKFrameInfo,
    &DynBlock<dyn Fn(*mut NSString)>,
);

type Failed = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, Option<&WKNavigation>, &NSError);
type Navigate = extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &WKNavigationAction,
    &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
);
type NewWindow = extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &WKWebView,
    &WKWebViewConfiguration,
    &WKNavigationAction,
    &WKWindowFeatures,
) -> *mut WKWebView;

/// Tauri's own code, which `navigate` and `new_window` call.
static TAURI_NAVIGATE: OnceLock<Imp> = OnceLock::new();
static TAURI_NEW_WINDOW: OnceLock<Imp> = OnceLock::new();
static CLICKED_FOR_TAB: AtomicBool = AtomicBool::new(false);
static OPENED_BY_LINK: AtomicBool = AtomicBool::new(false);

/// Whether the page being asked for right now comes from a link clicked with `Cmd`
/// or the middle button.
pub fn clicked_for_tab() -> bool {
    CLICKED_FOR_TAB.load(Ordering::Relaxed)
}

/// Whether the window being asked for right now comes from a clicked link.
pub fn opened_by_link() -> bool {
    OPENED_BY_LINK.load(Ordering::Relaxed)
}

/// Shows an error page when a page cannot be opened, tells links from scripts, and
/// lets pages close their own popup and use `alert`, `confirm` and `prompt`.
fn complete_delegates(view: &WKWebView) {
    let delegates = unsafe { (view.navigationDelegate(), view.UIDelegate()) };
    let (Some(navigation), Some(ui)) = delegates else {
        return;
    };
    let object: &AnyObject = (*navigation).as_ref();
    let navigation_class: &AnyClass = object.class();
    let object: &AnyObject = (*ui).as_ref();
    let class: &AnyClass = object.class();
    // SAFETY: Each function has the parameters WebKit documents for its method. Adding
    // one the class has already changes nothing.
    unsafe {
        let name = sel!(webView:decidePolicyForNavigationAction:decisionHandler:);
        let method = navigation_class.instance_method(name);
        if let (None, Some(method)) = (TAURI_NAVIGATE.get(), method) {
            let _ = TAURI_NAVIGATE.set(method.implementation());
            ffi::class_replaceMethod(
                std::ptr::from_ref(navigation_class).cast_mut(),
                name,
                std::mem::transmute::<Navigate, Imp>(navigate),
                c"v@:@@@?".as_ptr(),
            );
        }
        ffi::class_addMethod(
            std::ptr::from_ref(navigation_class).cast_mut(),
            sel!(webView:didFailProvisionalNavigation:withError:),
            std::mem::transmute::<Failed, Imp>(did_fail),
            c"v@:@@@".as_ptr(),
        );
        let name = sel!(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:);
        if let (None, Some(method)) = (TAURI_NEW_WINDOW.get(), class.instance_method(name)) {
            let _ = TAURI_NEW_WINDOW.set(method.implementation());
            ffi::class_replaceMethod(
                std::ptr::from_ref(class).cast_mut(),
                name,
                std::mem::transmute::<NewWindow, Imp>(new_window),
                c"@@:@@@@".as_ptr(),
            );
        }
        let add = |name: Sel, method: Imp, types: &CStr| {
            let class = std::ptr::from_ref(class).cast_mut();
            ffi::class_addMethod(class, name, method, types.as_ptr());
        };
        add(
            sel!(webViewDidClose:),
            std::mem::transmute::<Closed, Imp>(did_close),
            c"v@:@",
        );
        add(
            sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
            std::mem::transmute::<Alert, Imp>(run_alert),
            c"v@:@@@@?",
        );
        add(
            sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
            std::mem::transmute::<Confirm, Imp>(run_confirm),
            c"v@:@@@@?",
        );
        add(
            sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:),
            std::mem::transmute::<Prompt, Imp>(run_prompt),
            c"v@:@@@@@?",
        );
        // WebKit looks up a delegate's methods only when it is set.
        view.setNavigationDelegate(None);
        view.setNavigationDelegate(Some(&navigation));
        view.setUIDelegate(None);
        view.setUIDelegate(Some(&ui));
    }
}

extern "C-unwind" fn navigate(
    delegate: &AnyObject,
    name: Sel,
    view: &WKWebView,
    action: &WKNavigationAction,
    decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
) {
    // WebKit numbers the buttons 1, 2 and 4.
    const MIDDLE_BUTTON: isize = 4;
    let for_tab = unsafe {
        action.navigationType() == WKNavigationType::LinkActivated
            && (action
                .modifierFlags()
                .contains(NSEventModifierFlags::Command)
                || action.buttonNumber() == MIDDLE_BUTTON)
    };
    CLICKED_FOR_TAB.store(for_tab, Ordering::Relaxed);
    let Some(original) = TAURI_NAVIGATE.get() else {
        return decide.call((WKNavigationActionPolicy::Cancel,));
    };
    // SAFETY: This is the function `complete_delegates` replaced with this one.
    let original = unsafe { std::mem::transmute::<Imp, Navigate>(*original) };
    original(delegate, name, view, action, decide);
}

extern "C-unwind" fn new_window(
    delegate: &AnyObject,
    name: Sel,
    view: &WKWebView,
    configuration: &WKWebViewConfiguration,
    action: &WKNavigationAction,
    features: &WKWindowFeatures,
) -> *mut WKWebView {
    // Tauri's code stops the app if the page is on no screen.
    let on_screen = view
        .window()
        .is_some_and(|window| window.screen().is_some());
    let Some(original) = TAURI_NEW_WINDOW.get().filter(|_| on_screen) else {
        return std::ptr::null_mut();
    };
    let from_link = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
    OPENED_BY_LINK.store(from_link, Ordering::Relaxed);
    // SAFETY: This is the function `complete_delegates` replaced with this one.
    let original = unsafe { std::mem::transmute::<Imp, NewWindow>(*original) };
    original(delegate, name, view, configuration, action, features)
}

extern "C-unwind" fn did_fail(
    _: &AnyObject,
    _: Sel,
    view: &WKWebView,
    _: Option<&WKNavigation>,
    error: &NSError,
) {
    // Other kinds are not failures, such as a page that turned into a download.
    let (domain, cancelled) = unsafe { (NSURLErrorDomain, NSURLErrorCancelled) };
    if !error.domain().isEqualToString(domain) || error.code() == cancelled {
        return;
    }
    let url = error
        .userInfo()
        .objectForKey(unsafe { NSURLErrorFailingURLErrorKey })
        .and_then(|url| url.downcast::<NSURL>().ok());
    let Some(url) = url else { return };
    let address = url.absoluteString().map(|url| url.to_string());
    let reason = error.localizedDescription().to_string();
    let page = error_page(&address.unwrap_or_default(), &reason);
    // Keeps the address, so Reload tries it again.
    let request = NSURLRequest::requestWithURL(&url);
    unsafe { view.loadSimulatedRequest_responseHTMLString(&request, &NSString::from_str(&page)) };
}

extern "C-unwind" fn did_close(_: &AnyObject, _: Sel, view: &WKWebView) {
    let label = view.identifier().map(|label| label.to_string());
    let popup = APP
        .get()
        .zip(label)
        .and_then(|(app, label)| app.get_webview_window(&label));
    if let Some(popup) = popup {
        // Later, because this function was called by the page being closed.
        tauri::async_runtime::spawn(async move {
            let _ = popup.destroy();
        });
    }
}

extern "C-unwind" fn run_alert(
    _: &AnyObject,
    _: Sel,
    view: &WKWebView,
    text: &NSString,
    frame: &WKFrameInfo,
    reply: &DynBlock<dyn Fn()>,
) {
    let reply = reply.copy();
    ask(view, frame, text, Kind::Alert, move |_| reply.call(()));
}

extern "C-unwind" fn run_confirm(
    _: &AnyObject,
    _: Sel,
    view: &WKWebView,
    text: &NSString,
    frame: &WKFrameInfo,
    reply: &DynBlock<dyn Fn(Bool)>,
) {
    let reply = reply.copy();
    ask(view, frame, text, Kind::Confirm, move |answer| {
        reply.call((Bool::new(answer.is_some()),));
    });
}

extern "C-unwind" fn run_prompt(
    _: &AnyObject,
    _: Sel,
    view: &WKWebView,
    text: &NSString,
    default: Option<&NSString>,
    frame: &WKFrameInfo,
    reply: &DynBlock<dyn Fn(*mut NSString)>,
) {
    let reply = reply.copy();
    let kind = Kind::Prompt(default.unwrap_or(ns_string!("")));
    ask(view, frame, text, kind, move |answer| {
        let text = answer.as_ref().map_or(std::ptr::null_mut(), |answer| {
            Retained::as_ptr(answer).cast_mut()
        });
        reply.call((text,));
    });
}

enum Kind<'a> {
    Alert,
    Confirm,
    Prompt(&'a NSString),
}

/// The text typed, or nothing if the user cancelled.
type Answer = Option<Retained<NSString>>;

/// WebKit stops the app if a page never gets its answer. So a question that
/// disappears, such as with its window, counts as cancelled.
struct Question(Cell<Option<Reply>>);
type Reply = Box<dyn FnOnce(Answer)>;

impl Question {
    fn answer(&self, answer: Answer) {
        if let Some(reply) = self.0.take() {
            reply(answer);
        }
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        self.answer(None);
    }
}

static MESSAGES: LazyLock<Mutex<Messages>> = LazyLock::new(Mutex::default);

fn ask(
    view: &WKWebView,
    frame: &WKFrameInfo,
    text: &NSString,
    kind: Kind,
    reply: impl FnOnce(Answer) + 'static,
) {
    let question = Question(Cell::new(Some(Box::new(reply))));
    // A tab in the background must not interrupt the user.
    let window = view
        .window()
        .filter(|_| !view.isHiddenOrHasHiddenAncestor());
    let Some(window) = window else { return };
    let page = view.identifier().map(|label| label.to_string());
    let page = page.unwrap_or_default();
    let decision = MESSAGES.lock().unwrap().next(&page, Instant::now());
    let Decision::Show { may_stop } = decision else {
        // Not at once, or a page that asks without end would keep the window busy.
        let question = Cell::new(Some(question));
        let later = RcBlock::new(move |_: NonNull<NSTimer>| drop(question.take()));
        // SAFETY: It runs on this thread, where the timer is made.
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.5, false, &later) };
        return;
    };
    let mtm = view.mtm();
    let alert = NSAlert::new(mtm);
    alert.setShowsSuppressionButton(may_stop);
    // Not the alert itself, which holds on to what runs when it is done.
    let stop = alert.suppressionButton().filter(|_| may_stop);
    if let Some(stop) = &stop {
        stop.setTitle(ns_string!("Stop this page from showing messages"));
    }
    let site = unsafe { frame.securityOrigin().host() }.to_string();
    let site = if site.is_empty() { "This page" } else { &site };
    alert.setMessageText(&NSString::from_str(&format!("{site} says")));
    let text: String = text.to_string().chars().take(2000).collect();
    alert.setInformativeText(&NSString::from_str(&text));
    alert.addButtonWithTitle(ns_string!("OK"));
    if !matches!(kind, Kind::Alert) {
        alert.addButtonWithTitle(ns_string!("Cancel"));
    }
    let field = match kind {
        Kind::Prompt(default) => {
            let field = NSTextField::textFieldWithString(default, mtm);
            field.setFrameSize(NSSize::new(260.0, 24.0));
            alert.setAccessoryView(Some(&field));
            alert.window().setInitialFirstResponder(Some(&field));
            Some(field)
        }
        _ => None,
    };
    let done = RcBlock::new(move |button: NSModalResponse| {
        let stops = stop
            .as_ref()
            .is_some_and(|stop| stop.state() == NSControlStateValueOn);
        MESSAGES.lock().unwrap().closed(&page, stops, Instant::now());
        let typed = || {
            field
                .as_ref()
                .map_or_else(NSString::new, |f| f.stringValue())
        };
        question.answer((button == NSAlertFirstButtonReturn).then(typed));
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::{ClassType, MainThreadMarker};

    define_class!(
        // SAFETY: `NSResponder` has no rules for subclasses.
        #[unsafe(super(NSResponder))]
        #[thread_kind = MainThreadOnly]
        struct SilentView;

        impl SilentView {
            #[unsafe(method(doCommandBySelector:))]
            fn do_command(&self, _command: Sel) {}
        }
    );

    define_class!(
        // SAFETY: `NSResponder` has no rules for subclasses.
        #[unsafe(super(NSResponder))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Cell<u32>]
        struct Listener;

        impl Listener {
            #[unsafe(method(doCommandBySelector:))]
            fn do_command(&self, _command: Sel) {
                self.ivars().set(self.ivars().get() + 1);
            }
        }
    );

    // WebKit takes silence for a yes. Then `Cmd+A` and others never reach the menu bar.
    #[test]
    fn webkit_hears_that_nobody_uses_a_key() {
        // SAFETY: No other thread sees these objects, and none of them is on a screen.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let listener = || -> Retained<Listener> {
            let listener = mtm.alloc::<Listener>().set_ivars(Cell::new(0));
            unsafe { msg_send![super(listener), init] }
        };
        let view: Retained<SilentView> = unsafe { msg_send![mtm.alloc::<SilentView>(), init] };
        pass_on_commands(SilentView::class());

        // While WebKit asks, it listens behind the window.
        let (window, webkit) = (NSResponder::new(mtm), listener());
        unsafe {
            view.setNextResponder(Some(&window));
            window.setNextResponder(Some(&webkit));
            view.doCommandBySelector(sel!(noop:));
        }
        assert_eq!(webkit.ivars().get(), 1);

        // A window in full screen leaves it for Escape, wherever that was pressed.
        unsafe { view.doCommandBySelector(sel!(cancelOperation:)) };
        assert_eq!(webkit.ivars().get(), 1);

        // At other times the window is the last one, and would beep.
        let window = listener();
        unsafe {
            view.setNextResponder(Some(&window));
            view.doCommandBySelector(sel!(noop:));
        }
        assert_eq!(window.ivars().get(), 0);
    }
}
