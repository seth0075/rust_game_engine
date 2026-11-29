# Rust game engine

A minimal starting point for a game engine. The Cargo workspace contains:

- `crates/engine`: the `rust_game_engine` library and its configuration.
- `crates/sandbox`: an executable that depends on the engine library.
- `assets`: a shared place for future game assets.

The sandbox opens an empty window; no rendering or game features have been
added yet.

## Development setup

On Windows, install the stable Rust toolchain using
[rustup](https://rustup.rs/), and install Visual Studio Build Tools with the
Desktop development with C++ workload and a Windows SDK. The Rust installation
includes Cargo, rustfmt, and Clippy by default. In VS Code, install the
recommended rust-analyzer extension. Restart VS Code and terminals after
installing Rust so they pick up the updated PATH.

On Linux, controller support also requires `pkg-config` and the libudev
development headers (for example, `pkg-config` and `libudev-dev` on Debian
or Ubuntu), in addition to the system dependencies required by winit.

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

## Configuration and logging

The sandbox uses `EngineConfig::default()` when no file is supplied. To load a
TOML file instead, for example:

```toml
asset_root = "assets"

[window]
title = "Rust Game Engine"
width = 1280
height = 720
mode = "windowed"
```

Save it as `engine.toml` and run `cargo run -p sandbox -- engine.toml`. Missing
fields use their defaults, while unknown fields, invalid TOML, and unreadable
files produce errors. The default asset root is `assets`. Relative asset paths
are resolved from the process's working directory, not the configuration file's
directory. Assets are not loaded yet.

Window dimensions are initial client-area dimensions in logical pixels; the
operating system may adjust them. The title and dimensions have the defaults
shown above and may be configured independently. Run `cargo run -p sandbox`
from a graphical desktop session, and close the window to stop the event loop.

The window `mode` can be `windowed` (default), `fullscreen` (fills the
monitor without changing its video mode), or `borderless_windowed` (an
undecorated window). The configured size is the initial client size; a window
manager may adjust it when modes change.

For runtime control, create `Engine::new(config)` on the main thread and use
`engine.window_handle()` before calling `engine.run_application(app)`. A cloned
`WindowHandle` can be passed to the application or sent to another thread:
`set_mode(WindowMode::Fullscreen)` queues a mode
request, and `state()` returns the latest snapshot (or `None` before window
creation or after exit). The snapshot tracks physical client size, DPI scale,
focus, minimized state, and the last requested mode; `logical_size()` converts
the current size using the current scale factor. Minimized state is `None`
where the platform cannot determine it. A resize may temporarily report zero
dimensions; DPI changes use the OS-suggested size. No keyboard shortcuts are
installed by the engine or sandbox.

## Application lifecycle

Implement `Application` to provide `initialize`, `update`, `fixed_update`,
`render`, and `shutdown` callbacks; all have default implementations. The
engine creates the window before initialization and runs callbacks on the
event-loop thread. Frames are scheduled at approximately 60 Hz. All callbacks
pause while the window is known to be minimized. On platforms where minimized
state is unavailable, frames continue.

After successful initialization, shutdown runs exactly once, including when an
update or the event loop fails. If initialization fails, shutdown is not
called; application-owned resources should use Rust's normal drop behavior.
Callback errors are returned to the caller, including a shutdown error alongside
an earlier failure. The sandbox demonstrates the interface; `Engine::run()`
and `rust_game_engine::run(config)` remain available for an empty application.

## Game loop and time

Each frame runs variable `update`, zero or more `fixed_update` callbacks, then
`render`. Existing `update(Duration)` implementations receive the clamped,
scaled simulation delta. Override `update_with_time(&mut Time)` instead when
you need the complete time resource; its default implementation calls
`update`. A frame admits at most 250 ms of active real time, then applies the
simulation scale. Fixed updates use a 16,666,666 ns step (approximately 60 Hz)
and run at most five times per frame. Excess whole steps are dropped, while
the fractional remainder is kept for interpolation.

The render callback receives an interpolation factor from zero up to, but not
including, one. Applications maintain their own previous and current fixed
states; use `interpolate(previous, current, alpha)` for numeric values, or
interpolate complex states field by field. This is a rendering callback only:
the engine does not yet draw anything.

For example, an application could implement these callbacks:

```rust
use rust_game_engine::{interpolate, Application, ApplicationResult, Time};

struct MovingObject {
    previous: f64,
    current: f64,
}

impl Application for MovingObject {
    fn fixed_update(&mut self, time: &Time) -> ApplicationResult {
        self.previous = self.current;
        self.current += 10.0 * time.fixed_delta().as_secs_f64();
        Ok(())
    }

    fn render(&mut self, _time: &mut Time, alpha: f64) -> ApplicationResult {
        let _position_to_draw = interpolate(self.previous, self.current, alpha);
        // A future renderer can use this interpolated position.
        Ok(())
    }
}
```

`Time::real_elapsed()` and `real_delta()` use a monotonic clock and include
time spent minimized; `delta()` and `elapsed()` are clamped, scaled simulation
time and exclude minimized time. `fixed_elapsed()` counts completed fixed
steps, and `dropped_fixed_time()` counts whole steps discarded by the catch-up
limit. `frames_per_second()` is the instantaneous rate from the real delta,
not an average or a measured GPU presentation rate.

Use `set_paused(true)` to skip variable and fixed simulation updates while
continuing the render callback. Use `set_scale()` for a finite nonnegative
simulation-time multiplier. Changes take effect on the next frame, so the
render callback can also resume a paused simulation. A scale of zero produces
zero simulation delta but does not suppress variable callbacks; use pause to
skip them. Real-time timers can advance in `render` while simulation is paused.

`Timer::once`, `Timer::repeating`, and `Cooldown::new` take nonzero durations.
Advance them explicitly with `time.delta()` for simulation time or
`time.real_delta()` for real time. A repeating timer's `tick` returns the number
of completions and retains the fractional remainder. A cooldown starts ready,
and `trigger()` succeeds only when it is ready. As no frames run while the
window is minimized, real-time timers observe that elapsed time on the first
frame after restoration.

## Input

Bindings are optional. Define named contexts and their initial priority stack
in the engine TOML file. Key names represent physical positions, not typed
characters; for example, `KeyW` refers to that physical key regardless of
keyboard layout.

```toml
[input]
active_contexts = ["gameplay", "menu"]

[input.contexts.gameplay.actions]
jump = ["Space", "KeyW"]

[input.contexts.gameplay.axes.horizontal]
negative = ["KeyA", "ArrowLeft"]
positive = ["KeyD", "ArrowRight"]

[input.contexts.menu.actions]
confirm = ["Space"]
```

The last active context has highest priority. An action is held while any of
its keys is held; its pressed and released edges describe changes to that
aggregate state. A digital axis returns -1, 0, or 1, with opposite directions
canceling. `set_context`, `push_context`, and `pop_context` allow bindings
and active contexts to change at runtime. Pushing an unknown or already active
context returns an error; replacing bindings does not synthesize new edges.

Override the input-aware callbacks when input is needed. Their default
implementations call the existing callbacks, so existing applications continue
to work.

```rust
use rust_game_engine::{Application, ApplicationResult, Input, KeyCode, Time};

struct Game;

impl Application for Game {
    fn update_with_input(&mut self, _time: &mut Time, input: &mut Input) -> ApplicationResult {
        // Higher-priority contexts get the first opportunity to consume input.
        if input.consume_action("menu", "confirm")?.pressed {
            // Handle menu confirmation.
        }
        let _move_x = input.axis("gameplay", "horizontal")?;
        let _space_held = input.key_held(KeyCode::Space);
        Ok(())
    }

    fn fixed_update_with_input(&mut self, _time: &Time, input: &mut Input) -> ApplicationResult {
        // Consumption is separate in each fixed update.
        input.consume_action("menu", "confirm")?;
        if input.action("gameplay", "jump")?.pressed {
            // Apply a jump in the fixed simulation.
        }
        Ok(())
    }
}
```

The example assumes both contexts from the TOML are active. Consumption is
explicit: process contexts highest-first and use `consume_action`,
`consume_axis`, or `consume_button` to hide their bound buttons from lower
contexts. Raw `key_*`, `mouse_*`, and `gamepad_*` queries bypass consumption.
Action edges are computed from all bound keys before consumption, then hidden
if the key responsible for the edge was consumed. Consumption in variable
update is shared with render; fixed updates have separate consumption state.

Variable update and `render_with_input` see the same frame transitions.
Fixed transitions accumulate across frames without a fixed update and are
delivered only to the first fixed update; held state remains available in
subsequent updates. Fixed transitions received while simulation is paused or
the window is minimized are discarded, while render can still read frame input
when simulation is paused. Losing focus resets held state and reports releases.
Key repeats are available separately from presses.

Mouse positions and movement are available in physical and logical pixels;
scroll events retain their line or pixel units. Logical movement and pixel
scroll use the DPI scale at event time. The cursor position becomes unknown
when it leaves the window or the DPI changes until the next movement event.
Use `WindowHandle::set_cursor_visible(false)` to request a hidden cursor.

`gilrs` supplies controller IDs, button transitions, and axis values via the
`gamepad_*` methods. Controller input is ignored while the window is unfocused
and held state is synchronized on focus regain. Controller buttons may be
routed using `InputButton::Gamepad`; named action and axis bindings currently
support keyboard keys only. Controller initialization errors are returned by
`Engine::new`.

The engine uses the `log` facade without installing a global logger; the
application chooses and initializes one. The sandbox uses `env_logger`, with
`info` as the default level. Set `RUST_LOG` to control the level, for example
`$env:RUST_LOG = "debug"` in PowerShell.

Fallible engine operations return `EngineResult<T>` with an `EngineError`;
errors retain underlying sources where available and relevant paths. Propagate
errors to the application boundary rather than silently falling back or logging
them multiple times. The sandbox reports errors to standard error and exits
unsuccessfully.
