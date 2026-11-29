use rust_game_engine::{Application, ApplicationResult, Engine, EngineConfig};
use std::error::Error;
use std::io;
use std::process::ExitCode;
use std::time::Duration;

struct Sandbox;

// The engine drives these callbacks; sandbox logic does not depend on winit.
impl Application for Sandbox {
    fn initialize(&mut self) -> ApplicationResult {
        log::info!("Sandbox initialized");
        Ok(())
    }

    fn update(&mut self, _elapsed: Duration) -> ApplicationResult {
        Ok(())
    }

    fn shutdown(&mut self) -> ApplicationResult {
        log::info!("Sandbox shutting down");
        Ok(())
    }
}

// The executable can return different error types in one Result. `()` is the
// success value, while Box<dyn Error> holds any compatible error on the heap.
fn run() -> Result<(), Box<dyn Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init()?;

    // args_os preserves paths that are not valid Unicode; skip the program name.
    let mut args = std::env::args_os().skip(1);
    let config_path = args.next();
    if args.next().is_some() {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "usage: sandbox [config.toml]").into(),
        );
    }
    // An Option is either Some(value) or None; match handles both cases.
    // The ? operator propagates a loading error instead of using defaults.
    let config = match config_path {
        Some(path) => EngineConfig::from_file(path)?,
        None => EngineConfig::default(),
    };
    log::info!("Engine configuration: {config:?}");
    Engine::new(config)?.run_application(Sandbox)?;
    Ok(())
}

fn main() -> ExitCode {
    // Report errors once at the application boundary and return a failure code.
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
