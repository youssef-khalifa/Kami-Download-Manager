//! `sluice.exe`: the tray app. One instance per user owns the engine, the SQLite store and the
//! browser pipe; the window is created on demand and destroyed when closed (plan, runtime
//! picture). Only this binary reads the environment (`SLUICE_DATA_DIR`, `SLUICE_DOWNLOAD_DIR`,
//! `SLUICE_LOG`, `SLUICE_PIPE`) and passes explicit configuration down.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod commands;
mod dto;
mod events;
mod logging;
mod pipe;
mod state;
mod strings;
mod tray;
mod window;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use sluice_engine::{DataDirs, Engine, EngineConfig, MediaConfig, TransferConfig};
use sluice_ipc::PipeName;
use tauri::{App, AppHandle, Manager, RunEvent};
use tracing::{error, info, warn};

use crate::state::{AppState, BrowserCount};

/// Exit code for unusable command-line arguments (API design, surface D).
const USAGE_EXIT: i32 = 2;

struct Startup {
    data_dir: PathBuf,
    download_dir: Option<PathBuf>,
    /// The folders of `PATH`, where FFmpeg is looked for when its setting is empty. The engine
    /// reads no environment variables, so the app passes them in.
    ffmpeg_search: Vec<PathBuf>,
    pipe: PipeName,
    cli: Result<cli::Cli, cli::CliError>,
}

fn main() -> ExitCode {
    let Some(data_dir) = std::env::var_os("SLUICE_DATA_DIR")
        .map(PathBuf::from)
        .or_else(DataDirs::default_root)
    else {
        return ExitCode::FAILURE;
    };
    let _log_guard = logging::init(&DataDirs::new(&data_dir).logs());
    let pipe = match std::env::var("SLUICE_PIPE") {
        Ok(name) => PipeName::new(name),
        Err(_) => PipeName::for_current_user(),
    };
    let pipe = match pipe {
        Ok(pipe) => pipe,
        Err(problem) => {
            error!(%problem, "no usable pipe name");
            return ExitCode::FAILURE;
        }
    };
    let startup = Startup {
        data_dir,
        download_dir: std::env::var_os("SLUICE_DOWNLOAD_DIR").map(PathBuf::from),
        ffmpeg_search: std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default(),
        pipe,
        cli: cli::parse(std::env::args().skip(1)),
    };

    let app = tauri::Builder::default()
        // First, so a second launch hands over its arguments before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            cli::forwarded(app, argv)
        }))
        .setup(move |app| setup(app, startup))
        .invoke_handler(tauri::generate_handler![
            commands::list_downloads,
            commands::get_download,
            commands::add_download,
            commands::remove_download,
            commands::start_download,
            commands::pause_download,
            commands::get_settings,
            commands::update_settings,
            commands::app_info,
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(problem) => {
            error!(%problem, "Sluice could not start");
            return ExitCode::FAILURE;
        }
    };
    let code = app.run_return(|app, event| match event {
        // The last window closed: stay in the tray. Quitting passes an exit code.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => stop_transfers(app),
        _ => {}
    });
    info!(code, "Sluice stopped");
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// The folder new downloads go to while the data folder holds no settings yet:
/// `SLUICE_DOWNLOAD_DIR` when set (the live check uses a throwaway folder), else the user's
/// Downloads folder. An empty value counts as unset.
fn default_download_dir(chosen: Option<PathBuf>, data_dir: &Path) -> PathBuf {
    chosen
        .filter(|dir| !dir.as_os_str().is_empty())
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .unwrap_or_else(|| data_dir.join("Downloads"))
}

/// How long quitting waits for the transfers to save their progress.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(3);

/// Stops every transfer before the process ends. Each saves its progress and waits as `queued`
/// for the next start (D1). A transfer still running after the budget is covered by its last
/// checkpoint, and the next start pauses it.
fn stop_transfers(app: &AppHandle) {
    // `setup` may have ended before managing the state (`--quit`, bad arguments).
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let engine = state.engine.clone();
    let stopped = tauri::async_runtime::block_on(async move {
        tokio::time::timeout(SHUTDOWN_BUDGET, engine.shutdown()).await
    });
    if stopped.is_err() {
        warn!("the transfers did not stop within 3 s; the next start pauses them");
    }
}

fn setup(app: &mut App, startup: Startup) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let cli = match startup.cli {
        Ok(cli) => cli,
        Err(problem) => {
            warn!(%problem, "{}", cli::USAGE);
            handle.exit(USAGE_EXIT);
            return Ok(());
        }
    };
    if cli.quit {
        info!("--quit given, but no other instance is running");
        handle.exit(0);
        return Ok(());
    }

    let default_download_dir = default_download_dir(startup.download_dir, &startup.data_dir);
    let engine = Engine::open(EngineConfig {
        data_dir: startup.data_dir,
        default_download_dir,
        transfer: TransferConfig::default(),
        media: MediaConfig {
            ffmpeg_search: startup.ffmpeg_search,
            ..MediaConfig::default()
        },
        // `setup` runs outside the runtime, so the scheduler is given Tauri's.
        runtime: tauri::async_runtime::handle().inner().clone(),
    })
    .inspect_err(|problem| error!(%problem, "cannot open the download store"))?;
    info!(version = env!("CARGO_PKG_VERSION"), data_dir = %engine.data_dirs().root().display(), "Sluice started");

    let browsers = BrowserCount::default();
    app.manage(AppState {
        engine: engine.clone(),
        pipe_name: startup.pipe.to_string(),
        browsers: browsers.clone(),
    });
    events::forward(handle.clone(), engine.subscribe());
    let notifier = handle.clone();
    let service = pipe::Service::new(
        engine,
        browsers,
        Arc::new(move |count| events::browsers_changed(&notifier, count)),
    );
    pipe::start(service, startup.pipe);
    tray::create(&handle)?;
    cli::apply(&handle, cli);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_download_folder_wins_over_the_users_downloads() {
        let chosen = PathBuf::from(r"D:\scratch\sluice-live\downloads");
        assert_eq!(
            default_download_dir(Some(chosen.clone()), Path::new(r"D:\data")),
            chosen
        );
    }

    #[test]
    fn an_empty_choice_is_no_choice() {
        let data = Path::new(r"D:\data");
        assert_eq!(
            default_download_dir(Some(PathBuf::new()), data),
            default_download_dir(None, data)
        );
    }
}
