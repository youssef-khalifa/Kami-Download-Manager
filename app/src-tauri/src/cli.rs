//! Command line (API design, surface D): `sluice.exe [--background] [--add <url>]... [--quit]`.
//! A second launch hands its arguments to the running instance, which applies them here too.

use std::fmt;

use sluice_engine::NewDownload;
use sluice_protocol::{DownloadSource, StartMode};
use tauri::{AppHandle, Manager};
use tracing::{info, warn};

use crate::state::AppState;
use crate::window;

pub const USAGE: &str = "usage: sluice.exe [--background] [--add <url>]... [--quit]";

/// Longest piece of an unknown argument that reaches the log.
const ECHO_LIMIT: usize = 32;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    /// Stay in the tray (used by the host and by start with Windows).
    pub background: bool,
    pub add: Vec<String>,
    pub quit: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliError {
    MissingUrl,
    Unknown(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::MissingUrl => f.write_str("--add needs an address"),
            CliError::Unknown(argument) => write!(f, "unknown argument {argument:?}"),
        }
    }
}

impl std::error::Error for CliError {}

pub fn parse<I, S>(args: I) -> Result<Cli, CliError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut cli = Cli::default();
    let mut args = args.into_iter().map(Into::into);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--background" => cli.background = true,
            "--quit" => cli.quit = true,
            "--add" => cli.add.push(args.next().ok_or(CliError::MissingUrl)?),
            other => match other.strip_prefix("--add=") {
                Some(url) => cli.add.push(url.to_owned()),
                None => return Err(CliError::Unknown(other.chars().take(ECHO_LIMIT).collect())),
            },
        }
    }
    Ok(cli)
}

/// Arguments of a second launch (the first entry is the program path).
pub fn forwarded(app: &AppHandle, argv: Vec<String>) {
    match parse(argv.into_iter().skip(1)) {
        Ok(cli) => apply(app, cli),
        Err(problem) => warn!(%problem, "ignored the arguments of a second launch; {USAGE}"),
    }
}

/// Quits, or adds each address and opens the window unless `--background` was given.
pub fn apply(app: &AppHandle, cli: Cli) {
    if cli.quit {
        info!("asked to quit from the command line");
        app.exit(0);
        return;
    }
    if !cli.add.is_empty() {
        let engine = app.state::<AppState>().engine.clone();
        tauri::async_runtime::spawn(async move {
            for url in cli.add {
                let new = NewDownload {
                    start: StartMode::Now,
                    ..NewDownload::new(url, DownloadSource::CommandLine)
                };
                if let Err(problem) = engine.add(new).await {
                    // The address itself stays out of the log (it may carry tokens).
                    warn!(code = %problem.code(), "skipped an address from the command line");
                }
            }
        });
    }
    if !cli.background {
        window::show_main(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_opens_the_window() {
        assert_eq!(parse(Vec::<String>::new()), Ok(Cli::default()));
    }

    #[test]
    fn every_form_is_understood() {
        let cli = parse([
            "--background",
            "--add",
            "https://example.org/a.zip",
            "--add=https://example.org/b.zip",
        ])
        .unwrap();
        assert!(cli.background && !cli.quit);
        assert_eq!(
            cli.add,
            ["https://example.org/a.zip", "https://example.org/b.zip"]
        );
        assert!(parse(["--quit"]).unwrap().quit);
    }

    #[test]
    fn mistakes_are_reported() {
        assert_eq!(parse(["--add"]), Err(CliError::MissingUrl));
        let long = format!("--{}", "x".repeat(100));
        match parse([long.as_str()]) {
            Err(CliError::Unknown(echo)) => assert_eq!(echo.chars().count(), ECHO_LIMIT),
            other => panic!("unexpected {other:?}"),
        }
    }
}
