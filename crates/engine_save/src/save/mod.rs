//! Versioned, host-controlled persistence for reusable gameplay state.

mod model;
mod store;
#[doc(hidden)]
pub use store::write_atomic;
mod ui;

#[cfg(test)]
mod tests;

pub use model::{
    EntitySnapshot, MapSnapshot, MissingContent, PersistentId, SaveData, SaveMetadata, TileChange,
    capture_entities, persistent_entities,
};
pub use store::{Autosave, SaveProgress, SaveSlot, SaveStore};
pub use ui::{SaveMenu, SaveMenuAction, build_save_menu};

/// Errors while validating, reading, or writing a save.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// Persistent data or a slot name is invalid.
    #[error("invalid save data: {0}")]
    Invalid(String),
    /// The save uses an unsupported format version.
    #[error("unsupported save format version {0}")]
    UnsupportedVersion(u32),
    /// The payload checksum does not match.
    #[error("save checksum does not match")]
    Corrupt,
    /// An I/O operation failed.
    #[error("save I/O error at {path}: {source}")]
    Io {
        /// Affected file or directory.
        path: std::path::PathBuf,
        /// Original operating-system error.
        #[source]
        source: std::io::Error,
    },
    /// JSON could not be encoded or decoded.
    #[error("save JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// A menu could not be built.
    #[error(transparent)]
    Ui(#[from] rust_game_engine::UiError),
    /// A map modification could not be applied.
    #[error(transparent)]
    Tilemap(#[from] rust_game_engine::TilemapError),
    /// ECS access failed.
    #[error(transparent)]
    Ecs(#[from] rust_game_engine::EcsError),
    /// An NPC snapshot could not be captured.
    #[error(transparent)]
    Npc(#[from] engine_gameplay::NpcError),
    /// An entity transform could not be resolved.
    #[error(transparent)]
    Object(#[from] rust_game_engine::ObjectError),
}
