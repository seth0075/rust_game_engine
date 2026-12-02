//! Versioned persistence for gameplay state.

#![deny(unreachable_pub)]

mod save;

pub use save::{
    Autosave, EntitySnapshot, MapSnapshot, MissingContent, PersistentId, SaveData, SaveError,
    SaveMenu, SaveMenuAction, SaveMetadata, SaveProgress, SaveSlot, SaveStore, TileChange,
    build_save_menu, capture_entities, persistent_entities,
};

#[doc(hidden)]
pub use save::write_atomic;
