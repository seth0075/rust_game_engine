//! Reusable particles and time-based visual effects.

mod particles;
mod post;
#[cfg(test)]
mod tests;
mod timed;

pub use particles::{EmitterDefinition, EmitterLoader, Particle, ParticleEmitter};
pub use post::PostProcess;
pub use timed::{
    CameraShake, Easing, EnvironmentalMotion, FloatingText, ScreenOverlay, SpriteFlash, Tween,
};

/// Errors loading, configuring, simulating, or drawing visual effects.
#[derive(Debug, thiserror::Error)]
pub enum EffectsError {
    /// An effect parameter is invalid.
    #[error("invalid effect setting: {0}")]
    Invalid(&'static str),
    /// An effect could not allocate its pool.
    #[error("failed to allocate particle pool: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
    /// An emitter definition file could not be read.
    #[error("failed to read emitter definition {path:?}: {source}")]
    Read {
        /// File path.
        path: std::path::PathBuf,
        /// Read failure.
        source: std::io::Error,
    },
    /// An emitter definition file is invalid TOML.
    #[error("invalid emitter definition {path:?}: {source}")]
    Parse {
        /// File path.
        path: std::path::PathBuf,
        /// Parse failure.
        source: Box<toml::de::Error>,
    },
    /// A draw command could not be submitted.
    #[error(transparent)]
    Graphics(#[from] crate::GraphicsError),
    /// A camera operation failed.
    #[error(transparent)]
    Camera(#[from] crate::CameraError),
    /// Text could not be laid out or drawn.
    #[error(transparent)]
    Text(#[from] crate::TextError),
}
