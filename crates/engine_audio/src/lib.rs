//! Audio playback, mixing, cues and soundtracks.

#![deny(unreachable_pub)]

// The implementation uses the same runtime types as the public engine facade.
use engine_runtime::*;

mod audio;

pub use audio::{
    Audio, AudioChannel, AudioError, AudioOptions, AudioPlugin, AudioPosition, FootstepSurface,
    PlaybackId, Sound, SoundCue, SoundCues, SoundEvent, SoundLoader, Soundtrack, SoundtrackRule,
    terrain_footstep, update_footstep_surface,
};
