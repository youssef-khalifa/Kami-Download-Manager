//! The main window: created when first needed and destroyed when closed, so a tray-only
//! Sluice holds no WebView2 process.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tracing::error;

use crate::strings;

/// Label the capability (capabilities/main.json) grants the app commands to.
pub const MAIN: &str = "main";

pub fn show_main(app: &AppHandle) {
    if focus_existing(app) {
        return;
    }
    // Building a WebView2 window on the thread that runs the event loop can deadlock, so the
    // window is built from a runtime thread (Tauri forwards the work to the main thread).
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if focus_existing(&app) {
            return;
        }
        let built = WebviewWindowBuilder::new(&app, MAIN, WebviewUrl::App("index.html".into()))
            .title(strings::EN.window_title)
            .inner_size(960.0, 600.0)
            .min_inner_size(640.0, 400.0)
            .build();
        if let Err(problem) = built {
            error!(%problem, "could not open the window");
        }
    });
}

fn focus_existing(app: &AppHandle) -> bool {
    let Some(window) = app.get_webview_window(MAIN) else {
        return false;
    };
    // Best effort: a window that refuses focus is still open.
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
    true
}
