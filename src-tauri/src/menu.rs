//! The menu bar on macOS. It has no "Close Window", because macOS runs a menu's
//! `Cmd` keys whenever nothing else uses them, and closing the window
//! belongs to the whole app. "Quit" is our own, because the standard one does not ask
//! whether the shells go on.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem as Item, Submenu, WINDOW_SUBMENU_ID};
use tauri::{AppHandle, Wry};

pub const QUIT: &str = "full-quit";
pub const INSTALL_CLI: &str = "install-cli";

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let tabmux = Submenu::with_items(
        app,
        "tabmux",
        true,
        &[
            &Item::about(app, None, None)?,
            &Item::separator(app)?,
            &MenuItem::with_id(
                app,
                INSTALL_CLI,
                "Install 'tabmux' Command in PATH…",
                true,
                None::<&str>,
            )?,
            &Item::separator(app)?,
            &Item::services(app, None)?,
            &Item::separator(app)?,
            &Item::hide(app, None)?,
            &Item::hide_others(app, None)?,
            &Item::show_all(app, None)?,
            &Item::separator(app)?,
            &MenuItem::with_id(app, QUIT, "Quit tabmux", true, Some("Cmd+Q"))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &Item::undo(app, None)?,
            &Item::redo(app, None)?,
            &Item::separator(app)?,
            &Item::cut(app, None)?,
            &Item::copy(app, None)?,
            &Item::paste(app, None)?,
            &Item::select_all(app, None)?,
        ],
    )?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &Item::minimize(app, None)?,
            &Item::maximize(app, None)?,
            &Item::fullscreen(app, None)?,
        ],
    )?;
    Menu::with_items(app, &[&tabmux, &edit, &window])
}
