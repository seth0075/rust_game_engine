# Rust game engine

A minimal starting point for a game engine. The Cargo workspace contains:

- `engine`: the `rust_game_engine` library and its initial configuration.
- `sandbox`: an executable that depends on the engine library.
- `assets`: a shared place for future game assets.

No rendering or game features have been added yet.

## Development setup

On Windows, install the stable Rust toolchain using
[rustup](https://rustup.rs/), and install Visual Studio Build Tools with the
Desktop development with C++ workload and a Windows SDK. The Rust installation
includes Cargo, rustfmt, and Clippy by default. In VS Code, install the
recommended rust-analyzer extension. Restart VS Code and terminals after
installing Rust so they pick up the updated PATH.

From the project directory:

```powershell
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p sandbox
cargo build --workspace --release
```

VS Code formats Rust files on save and uses Clippy for rust-analyzer checks.

The workspace defines development and release profiles using Cargo's standard
optimization and debug-information settings. `cargo run` uses the development
profile; add `--release` to use the release profile.

`EngineConfig::default()` sets the asset root to `assets`. Relative asset paths
are resolved from the process's working directory, so run the sandbox from the
workspace root or set an appropriate `asset_root`. Assets are not loaded yet.
