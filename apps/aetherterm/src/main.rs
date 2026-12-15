#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! AetherTerm: the window, and everything wired together.

mod app;
mod chrome;
mod complete;
mod keymap;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod menu;
mod overlay;
mod painter;
mod pane;
mod smoke;
mod window;
mod workers;

use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
AetherTerm, a terminal emulator

Usage: aetherterm [options]

  --config FILE      use FILE instead of the default configuration
  --directory DIR    start in DIR
  --cpu              draw without the GPU
  --smoke-test DIR   run the built-in self-test and save screenshots in DIR
  --version          print the version
  --help             print this help
";

#[derive(Debug, Default)]
pub struct Options {
    pub config: Option<PathBuf>,
    pub directory: Option<PathBuf>,
    pub cpu: bool,
    pub smoke: Option<PathBuf>,
}

fn parse(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        let mut value =
            || args.next().map(PathBuf::from).ok_or(format!("{} needs a value", arg.display()));
        match arg.to_str() {
            Some("--config") => options.config = Some(value()?),
            Some("--directory") => options.directory = Some(value()?),
            Some("--smoke-test") => options.smoke = Some(value()?),
            Some("--cpu") => options.cpu = true,
            Some("--version" | "-V") => {
                println!("aetherterm {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Some("--help" | "-h") => {
                print!("{HELP}");
                return Ok(None);
            }
            _ => return Err(format!("unknown option {}", arg.display())),
        }
    }
    Ok(Some(options))
}

fn main() -> ExitCode {
    #[cfg(feature = "preview")]
    if std::env::args_os().nth(1).is_some_and(|a| a == aether_preview::HELPER_FLAG) {
        let (limit, side) = (std::env::args().nth(2), std::env::args().nth(3));
        return ExitCode::from(aether_preview::helper_main(limit.as_deref(), side.as_deref()));
    }
    match parse(std::env::args_os().skip(1)) {
        Ok(Some(options)) => match app::run(options) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("aetherterm: {e}");
                ExitCode::FAILURE
            }
        },
        Ok(None) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("aetherterm: {e}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}
