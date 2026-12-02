//! Audio asset types shared with the audio playback crate.

mod asset;

pub use asset::{Sound, SoundLoader};

/// Identifies one playback instance, not the sound asset itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaybackId(u64);

impl PlaybackId {
    /// Constructs an identifier for the audio playback implementation.
    #[doc(hidden)]
    pub fn new(id: u64) -> Self {
        Self(id)
    }
}

/// Errors loading, playing, or configuring audio.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// The output device could not be opened.
    #[error("audio output initialization failed: {0}")]
    Output(#[from] rodio::StreamError),
    /// The output stream could not start a voice.
    #[error("audio playback failed: {0}")]
    Playback(#[from] rodio::PlayError),
    /// The audio data could not be decoded.
    #[error("invalid or unsupported audio data: {0}")]
    Decode(#[from] rodio::decoder::DecoderError),
    /// A terrain tile lookup failed.
    #[error(transparent)]
    Tilemap(#[from] crate::TilemapError),
    /// An entity or component operation failed.
    #[error(transparent)]
    Ecs(#[from] crate::EcsError),
    /// An entity's transform could not be resolved.
    #[error(transparent)]
    Object(#[from] crate::ObjectError),
    /// A handle is not currently loaded.
    #[error("sound asset {0} is not ready")]
    SoundUnavailable(crate::AssetId),
    /// An instance id is no longer active.
    #[error("audio instance {0:?} is not active")]
    UnknownPlayback(PlaybackId),
    /// All available voices are in use.
    #[error("audio instance limit ({0}) reached")]
    InstanceLimit(usize),
    /// A configuration parameter is invalid.
    #[error("invalid audio setting: {0}")]
    Invalid(&'static str),
    /// A cue name is not registered.
    #[error("unknown sound cue {0:?}")]
    UnknownCue(String),
    /// A cue name is already registered.
    #[error("sound cue {0:?} is already registered")]
    DuplicateCue(String),
    /// The instance identifier space was exhausted.
    #[error("audio instance identifier overflow")]
    IdOverflow,
}
