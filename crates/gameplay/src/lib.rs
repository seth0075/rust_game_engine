//! Compatibility facade for the gameplay, persistence and modding crates.

#![deny(unreachable_pub)]

mod debug;
#[cfg(test)]
mod debug_tests;
#[cfg(test)]
mod modding_tests;

pub use debug::{draw_debug_interactions, draw_debug_path, register_gameplay_debug_commands};
pub use engine_gameplay::*;
pub use engine_modding::*;
pub use engine_save::*;
pub use engine_scripting::*;
