mod sandbox;

use rust_game_engine::{Atlas, Engine, EngineConfig};
use std::error::Error;
use std::io;
use std::process::ExitCode;

// The executable can return different error types in one Result. `()` is the
// success value, while Box<dyn Error> holds any compatible error on the heap.
fn run() -> Result<(), Box<dyn Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init()?;

    // args_os preserves paths that are not valid Unicode; skip the program name.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let validate = first.as_deref() == Some(std::ffi::OsStr::new("--validate-assets"));
    let config_path = if validate { args.next() } else { first };
    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: sandbox [--validate-assets] [config.toml]",
        )
        .into());
    }
    // An Option is either Some(value) or None; match handles both cases.
    // The ? operator propagates a loading error instead of using defaults.
    let mut config = match config_path {
        Some(path) => EngineConfig::from_file(path)?,
        None => EngineConfig::default(),
    };
    sandbox::install_player_bindings(&mut config);
    log::info!("Engine configuration: {config:?}");
    let atlas = Atlas::load(config.asset_root.join("sprites.toml"))?;
    let sandbox = sandbox::Sandbox::new(&atlas, &config.asset_root)?;
    if validate {
        sandbox::validate_assets(&config.asset_root)?;
        println!("Sandbox assets validated.");
        return Ok(());
    }
    Engine::new(config)?.run_application(sandbox)?;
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
