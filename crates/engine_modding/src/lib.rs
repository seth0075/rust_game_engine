//! Content packs and bounded game scripting.

#![deny(unreachable_pub)]

mod modding;

pub use modding::{
    CONTENT_SCHEMA_VERSION, ContentId, ContentKind, ContentPack, ModError, ModSettings,
    PackContent, PackFiles, PackManifest, PackSet, SCRIPT_API_VERSION, load_pack_content,
};
