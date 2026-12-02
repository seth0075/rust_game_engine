//! Optional audio playback, mixing, and event-driven sound cues.

mod cues;
mod mixer;
mod soundtrack;

#[cfg(test)]
mod tests;

pub use cues::{
    FootstepSurface, SoundCue, SoundCues, SoundEvent, terrain_footstep, update_footstep_surface,
};
pub use engine_runtime::{AudioError, PlaybackId, Sound, SoundLoader};
pub use mixer::{Audio, AudioChannel, AudioOptions, AudioPlugin, AudioPosition};
pub use soundtrack::{Soundtrack, SoundtrackRule};
