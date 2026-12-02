use std::io::Cursor;
use std::sync::Arc;

use rodio::{Decoder, Source};

use super::AudioError;
use crate::{Asset, AssetError, AssetLoader, LoadContext};

/// Encoded audio shared by all instances of a sound.
#[derive(Debug, Clone)]
pub struct Sound {
    pub(super) bytes: Arc<[u8]>,
}

impl Asset for Sound {}

impl Sound {
    /// Validates audio data. WAV, Ogg Vorbis, MP3 and FLAC are supported.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, AudioError> {
        let bytes: Arc<[u8]> = bytes.into();
        let mut decoder = Decoder::new(Cursor::new(Arc::clone(&bytes)))?;
        if decoder.channels() == 0 || decoder.sample_rate() == 0 {
            return Err(AudioError::Invalid("sound channels or sample rate"));
        }
        if decoder.next().is_none() {
            return Err(AudioError::Invalid("sound contains no samples"));
        }
        Ok(Self { bytes })
    }

    /// Creates a decoder for the audio playback implementation.
    #[doc(hidden)]
    pub fn decoder(&self) -> Result<Decoder<Cursor<Arc<[u8]>>>, AudioError> {
        Ok(Decoder::new(Cursor::new(Arc::clone(&self.bytes)))?)
    }
}

/// Loads and validates a sound using the engine asset manager.
#[derive(Debug, Default)]
pub struct SoundLoader;

impl AssetLoader for SoundLoader {
    type Asset = Sound;

    fn load(&self, context: &mut LoadContext) -> Result<Sound, AssetError> {
        let path = context.path();
        let bytes = context.read_bytes(&path)?;
        Sound::from_bytes(bytes).map_err(|error| AssetError::Data {
            path,
            message: error.to_string(),
        })
    }
}
