//! Sluice interface: a Leptos client-side app in the Tauri window. In an ordinary browser
//! (`trunk serve`) it runs against an in-memory stand-in for the app (see `bridge`).

mod api;
mod app;
mod bridge;
mod components;
mod i18n;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
