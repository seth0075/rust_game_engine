//! Asset management: identifiers, typed handles, loaders, background loading,
//! usage tracking, and hot reload.
//!
//! Paths are relative to the asset root. Loading the same path twice shares
//! one copy, so several sprites or animators can use one texture without
//! loading it twice.

use std::path::PathBuf;

use crate::{MapLoadError, SpriteError};

mod id;
mod loader;
mod manager;
mod store;
mod worker;

pub use id::{AssetId, Handle};
pub use loader::{
    AnimationLoader, Asset, AssetLoader, AtlasLoader, DataFile, DataLoader, FontLoader,
    LoadContext, MapLoader, TextureLoader,
};
pub(crate) use loader::{DirectSources, SourceFiles};
pub use manager::AssetManager;

/// Errors from loading assets.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The path is absolute or leaves the asset directory with `..`.
    #[error("asset path {0:?} must be relative and stay inside the asset root")]
    InvalidPath(PathBuf),
    /// A texture or atlas failed to load.
    #[error(transparent)]
    Sprite(#[from] SpriteError),
    /// An animation file failed to load.
    #[error(transparent)]
    Animation(#[from] crate::AnimationError),
    /// A map failed to load.
    #[error(transparent)]
    Map(#[from] MapLoadError),
    /// No loader is registered for this asset type.
    #[error("no loader registered for {0}")]
    NoLoader(&'static str),
    /// A file could not be read.
    #[error("failed to read {path:?}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A data file could not be parsed.
    #[error("invalid data file {path:?}: {message}")]
    Data { path: PathBuf, message: String },
    /// An earlier load of this asset failed or the asset disappeared.
    #[error("asset {id} is unavailable: {message}")]
    Failed { id: AssetId, message: String },
    /// A loader panicked.
    #[error("the asset loader panicked")]
    LoaderPanicked,
}

/// Where an asset is in its lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetStatus {
    /// A load is in flight.
    Loading,
    Ready,
    /// The load failed with this message.
    Failed(String),
    /// The asset is not stored (never loaded, or unloaded).
    Unloaded,
}

/// What happened to an asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetEventKind {
    Loaded,
    /// A changed file was hot reloaded.
    Reloaded,
    Failed(String),
    Unloaded,
}

/// A change in an asset's lifecycle, reported by
/// [`AssetManager::take_events`] (or as an ECS event via `asset_system`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetEvent {
    pub id: AssetId,
    /// The Rust type name of the asset.
    pub asset_type: &'static str,
    pub kind: AssetEventKind,
}

#[cfg(test)]
mod tests;
