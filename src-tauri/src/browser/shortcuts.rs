//! Shortcuts pressed while a web page has the keyboard. The interface cannot see
//! those keys, so the window catches them first. Same list as `src/shortcuts.ts`.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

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
            let action = match_shortcut(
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
