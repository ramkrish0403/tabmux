//! Shortcuts pressed while a web page has the keyboard. The interface cannot see
//! those keys, so the window catches them first. Same list as `src/shortcuts.ts`.

/// Returns the action's ID as the interface knows it. `key` is named as in a
/// browser's keyboard events.
pub fn match_shortcut(
    key: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
    mac: bool,
) -> Option<String> {
    let command = if mac { meta } else { ctrl && shift };
    let letter = match key.to_lowercase().as_str() {
        "t" => Some("new-tab"),
        "w" => Some("close-tab"),
        "n" => Some("new-workspace"),
        "r" => Some("rename-workspace"),
        "e" => Some("rename-tab"),
        "b" => Some("toggle-sidebar"),
        "q" => Some("full-quit"),
        "l" => Some("address-bar"),
        "p" => Some("go-to"),
        "f" => Some("find"),
        _ => None,
    };
    let action = match key {
        _ if command && letter.is_some() => letter?,
        "ArrowUp" if ctrl && shift => "prev-workspace",
        "ArrowDown" if ctrl && shift => "next-workspace",
        "Tab" if ctrl && shift => "prev-tab",
        "Tab" if ctrl => "next-tab",
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" if alt && !ctrl && !meta => {
            return Some(format!("workspace-{key}"));
        }
        "=" | "+" | "-" | "0" if (if mac { meta } else { ctrl }) => match key {
            "-" => "zoom-out",
            "0" => "zoom-reset",
            _ => "zoom-in",
        },
        _ => return None,
    };
    Some(action.into())
}

/// The shortcuts that count while a page has the keyboard. Finding is not one of them:
/// it looks through terminals only, and many sites use that key themselves.
fn page_shortcut(
    key: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
    mac: bool,
) -> Option<String> {
    match_shortcut(key, ctrl, shift, alt, meta, mac).filter(|action| action != "find")
}

/// The name a browser gives this key, or nothing for keys no shortcut uses.
#[cfg(target_os = "linux")]
fn key_name(keyval: gdk::keys::Key) -> String {
    use gdk::keys::constants as key;
    match keyval {
        key::Tab | key::ISO_Left_Tab => "Tab".into(),
        key::Up => "ArrowUp".into(),
        key::Down => "ArrowDown".into(),
        other => other
            .to_unicode()
            .filter(|c| !c.is_control())
            .map(String::from)
            .unwrap_or_default(),
    }
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
/// The name a browser gives a key on a Mac. `text` is what the key types.
fn mac_key_name(code: u16, text: &str) -> String {
    // macOS types special keys as private characters.
    let special = '\u{e000}'..='\u{f8ff}';
    match code {
        48 => "Tab".into(),
        125 => "ArrowDown".into(),
        126 => "ArrowUp".into(),
        _ => text
            .chars()
            .next()
            .filter(|c| !c.is_control() && !special.contains(c))
            .map(String::from)
            .unwrap_or_default(),
    }
}

/// Catches tabmux's shortcuts before the page that has the keyboard sees them.
/// Everything else, and every key pressed in the interface, passes through.
#[cfg(target_os = "linux")]
pub fn install(app: &tauri::AppHandle) -> tauri::Result<()> {
    use gdk::ModifierType;
    use gtk::prelude::*;
    use tauri::{Emitter, EventTarget, Manager};

    let Some(window) = app.get_window("main") else {
        return Ok(());
    };
    let app = app.clone();
    window
        .gtk_window()?
        .connect_key_press_event(move |window, event| {
            let page_focused = window
                .focused_widget()
                .is_some_and(|w| w.widget_name() == super::pages::PAGE_WIDGET);
            if !page_focused {
                return gtk::glib::Propagation::Proceed;
            }
            let held = |modifier| event.state().contains(modifier);
            let action = page_shortcut(
                &key_name(event.keyval()),
                held(ModifierType::CONTROL_MASK),
                held(ModifierType::SHIFT_MASK),
                held(ModifierType::MOD1_MASK),
                held(ModifierType::SUPER_MASK),
                false,
            );
            let Some(action) = action else {
                return gtk::glib::Propagation::Proceed;
            };
            let _ = app.emit_to(EventTarget::webview("main"), "app-shortcut", action);
            gtk::glib::Propagation::Stop
        });
    Ok(())
}

/// Catches tabmux's shortcuts before the page that has the keyboard sees them.
/// Also hands `Cmd` keys to the view that has the keyboard: Tauri withholds them
/// from views inside a window, and here the interface is one too.
#[cfg(target_os = "macos")]
pub fn install(app: &tauri::AppHandle) -> tauri::Result<()> {
    use super::pages::{POPUP_PAGE, TAB_PAGE};
    use block2::RcBlock;
    use objc2::{msg_send, rc::Retained, ClassType, MainThreadMarker};
    use objc2_app_kit::{
        NSEvent, NSEventMask, NSEventModifierFlags as Flags, NSUserInterfaceItemIdentification,
        NSWindow,
    };
    use objc2_web_kit::WKWebView;
    use std::ptr::NonNull;
    use tauri::{Emitter, EventTarget, Manager};

    fn focused(window: &NSWindow) -> Option<Retained<WKWebView>> {
        window.firstResponder()?.downcast::<WKWebView>().ok()
    }

    let app = app.clone();
    // The view that has the keyboard. When a page closes, macOS gives the keyboard
    // to the window, where keys go nowhere, so the interface takes it.
    let keyboard_view = move |app: &tauri::AppHandle, window: &NSWindow| {
        focused(window).or_else(|| {
            let main = app.get_window("main")?.ns_window().ok()?;
            if !std::ptr::eq(main.cast(), window) {
                return None;
            }
            app.get_webview("main")?.set_focus().ok()?;
            focused(window)
        })
    };
    // Whether the key was used up.
    let handle = move |event: &NSEvent| {
        let window = MainThreadMarker::new().and_then(|mtm| event.window(mtm));
        let Some(view) = window.and_then(|window| keyboard_view(&app, &window)) else {
            return false;
        };
        let held = |modifier| event.modifierFlags().contains(modifier);
        let (ctrl, meta) = (held(Flags::Control), held(Flags::Command));
        let label = view.identifier().map(|l| l.to_string());
        let label = label.unwrap_or_default();
        let (tab, popup) = (label.starts_with(TAB_PAGE), label.starts_with(POPUP_PAGE));
        if tab || popup {
            // As in the interface, Option types characters such as brackets. With Cmd,
            // keyboards for other scripts type the Latin letter.
            let text = if ctrl {
                event.charactersIgnoringModifiers()
            } else {
                event.characters()
            };
            let key = mac_key_name(event.keyCode(), &text.unwrap_or_default().to_string());
            let (shift, alt) = (held(Flags::Shift), held(Flags::Option));
            let action = page_shortcut(&key, ctrl, shift, alt, meta, true)
                // Quitting any other way would leave the shells running.
                .filter(|action| tab || action == "full-quit");
            if let Some(action) = action {
                let _ = app.emit_to(EventTarget::webview("main"), "app-shortcut", action);
                return true;
            }
        }
        // SAFETY: This is what macOS calls for such keys. `WKWebView` offers the key to
        // the page, and sends it on to the menu if the page has no use for it.
        (ctrl || meta)
            && unsafe { msg_send![super(&*view, WKWebView::class()), performKeyEquivalent: event] }
    };
    let monitor = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: macOS passes a valid event.
        if handle(unsafe { event.as_ref() }) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    // SAFETY: The block returns the event it got, or null to stop it.
    let installed = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &monitor)
    };
    // It stays until the app exits.
    std::mem::forget(installed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, serde::Deserialize)]
    struct Case {
        key: String,
        ctrl: bool,
        shift: bool,
        alt: bool,
        meta: bool,
        mac: bool,
        action: Option<String>,
    }

    #[test]
    fn matches_the_shared_cases() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../src/shortcuts.cases.json")).unwrap();
        assert!(cases.len() > 50);
        for c in cases {
            let got = match_shortcut(&c.key, c.ctrl, c.shift, c.alt, c.meta, c.mac);
            assert_eq!(got, c.action, "{c:?}");
        }
    }

    // Many sites have a search of their own, and tabmux only finds text in terminals.
    #[test]
    fn a_page_keeps_the_key_for_finding() {
        assert_eq!(page_shortcut("f", false, false, false, true, true), None);
        assert_eq!(page_shortcut("F", true, true, false, false, false), None);
        let close = page_shortcut("w", false, false, false, true, true);
        assert_eq!(close.as_deref(), Some("close-tab"));
    }

    #[test]
    fn mac_keys_have_browser_names() {
        for (code, text, want) in [
            (48, "\t", "Tab"),
            (48, "\u{19}", "Tab"), // With Shift.
            (126, "\u{f700}", "ArrowUp"),
            (125, "\u{f701}", "ArrowDown"),
            (13, "w", "w"),
            (13, "W", "W"),
            (12, "a", "a"), // Q on a French keyboard types A.
            (24, "=", "="),
            (69, "+", "+"),
            (122, "\u{f704}", ""), // F1
            (53, "\u{1b}", ""),
            (0, "", ""),
        ] {
            assert_eq!(mac_key_name(code, text), want, "{code}");
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn gdk_keys_have_browser_names() {
        use gdk::keys::constants as key;
        for (keyval, want) in [
            (key::T, "T"),
            (key::ISO_Left_Tab, "Tab"),
            (key::Tab, "Tab"),
            (key::Up, "ArrowUp"),
            (key::Down, "ArrowDown"),
            (key::KP_Add, "+"),
            (key::KP_Subtract, "-"),
            (key::KP_0, "0"),
            (key::equal, "="),
            (key::Cyrillic_ie, "е"),
            (key::Shift_L, ""),
        ] {
            assert_eq!(key_name(keyval), want);
        }
    }
}
