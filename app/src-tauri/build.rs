//! Generates Tauri's context and one permission per app command (`allow-<command>`, granted
//! in capabilities/main.json). Writes a placeholder interface when `../ui/dist` has not been
//! built yet (plan S8), so `cargo build` and `cargo test` work before `trunk build`.

use std::path::Path;

const PLACEHOLDER: &str = "<!doctype html>
<html lang=\"en\">
  <head><meta charset=\"utf-8\" /><title>Sluice</title></head>
  <body><p>The interface has not been built yet: run <code>trunk build --release</code> in <code>app/ui</code>.</p></body>
</html>
";

fn main() {
    let index = Path::new("../ui/dist/index.html");
    if !index.exists() {
        std::fs::create_dir_all("../ui/dist").expect("cannot create ../ui/dist");
        std::fs::write(index, PLACEHOLDER).expect("cannot write the placeholder interface");
    }
    let manifest = tauri_build::AppManifest::new().commands(sluice_protocol::ui::command::ALL);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("tauri-build failed");
}
