//! Shared asset types used by the engine's asset manager.

#![deny(unreachable_pub)]

/// Marker for values that can be stored by the asset manager.
///
/// `Send + Sync` allows an asset to move from a loading thread to the manager.
pub trait Asset: Send + Sync + 'static {}

/// Where an asset is in its lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetStatus {
    /// A load is in flight.
    Loading,
    /// The asset is available.
    Ready,
    /// The load failed with this message.
    Failed(String),
    /// The asset is not stored (never loaded, or unloaded).
    Unloaded,
}

/// What happened to an asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetEventKind {
    /// An asset was loaded.
    Loaded,
    /// A changed file was hot reloaded.
    Reloaded,
    /// Loading failed.
    Failed(String),
    /// The asset was unloaded.
    Unloaded,
}
