//! Public engine facade.
//!
//! The facade keeps existing imports working while implementation crates
//! provide the actual types and behavior.

pub use engine_audio::{
    Audio, AudioChannel, AudioOptions, AudioPlugin, AudioPosition, FootstepSurface, SoundCue,
    SoundCues, SoundEvent, Soundtrack, SoundtrackRule, terrain_footstep, update_footstep_surface,
};
pub use engine_debug::{
    Console, ConsoleError, ConsoleView, DebugDraw, DebugDrawError, DebugMetrics, Inspector,
    InspectorAction, InspectorError, InspectorView, parse_command,
};
pub use engine_runtime::*;
