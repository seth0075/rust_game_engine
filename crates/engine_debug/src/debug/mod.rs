//! Opt-in tools for drawing, inspecting, and controlling a running game.

mod console;
mod draw;
mod inspect;

#[cfg(test)]
mod tests;

pub use console::{Console, ConsoleError, ConsoleView, parse_command};
pub use draw::{DebugDraw, DebugDrawError};
pub use inspect::{DebugMetrics, Inspector, InspectorAction, InspectorError, InspectorView};
