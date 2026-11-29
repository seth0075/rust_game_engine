# Rust game engine

A minimal starting point for a game engine. The project is currently a Rust
library; no rendering or game features have been added yet.

## Development setup

On Windows, install the stable Rust toolchain using
[rustup](https://rustup.rs/), and install Visual Studio Build Tools with the
Desktop development with C++ workload and a Windows SDK. The Rust installation
includes Cargo, rustfmt, and Clippy by default. In VS Code, install the
recommended rust-analyzer extension. Restart VS Code and terminals after
installing Rust so they pick up the updated PATH.

From the project directory:

```powershell
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

VS Code formats Rust files on save and uses Clippy for rust-analyzer checks.
