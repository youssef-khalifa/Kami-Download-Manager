//! `sluice-host.exe`: started by the browser through native messaging; relays the browser
//! protocol to the app over the current user's pipe (API design, surfaces B and C).

mod launch;
mod logging;
mod origin;
mod relay;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use sluice_ipc::PipeName;
use tracing::{error, info};

fn main() -> ExitCode {
    let data_dir = std::env::var_os("SLUICE_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|dir| dir.join("Sluice")));
    let _log_guard = data_dir
        .as_ref()
        .and_then(|dir| logging::init(&dir.join("logs")));

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(origin) = origin::parse(&args) else {
        error!(
            "started without a browser origin; browsers start this host through native messaging"
        );
        return ExitCode::from(2);
    };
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
    let app_path = match std::env::current_exe() {
        Ok(exe) => launch::app_path_next_to(&exe),
        Err(problem) => {
            error!(%problem, "cannot locate the host executable");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(problem) => {
            error!(%problem, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    info!(family = %origin.family, "host started");
    let config = relay::Config {
        pipe,
        origin,
        app_path,
        launch_wait: Duration::from_secs(10),
        poll_every: Duration::from_secs(2),
    };
    match runtime.block_on(relay::run(config, tokio::io::stdin(), tokio::io::stdout())) {
        Ok(()) => {
            info!("browser closed the connection");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            error!(%problem, "host stopped");
            ExitCode::FAILURE
        }
    }
}
