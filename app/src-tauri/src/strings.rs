//! Text the app shows outside the interface (window title, tray). The interface keeps its own
//! table in `sluice-ui::i18n`.

pub struct Strings {
    pub window_title: &'static str,
    pub tray_tooltip: &'static str,
    pub tray_open: &'static str,
    pub tray_quit: &'static str,
}

pub const EN: Strings = Strings {
    window_title: "Sluice",
    tray_tooltip: "Sluice",
    tray_open: "Open Sluice",
    tray_quit: "Quit Sluice",
};
