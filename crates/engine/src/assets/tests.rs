use std::path::Path;
use std::sync::Arc;

use super::*;

fn bundled() -> AssetManager {
    AssetManager::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"))
}

#[test]
fn loaded_assets_are_cached_and_shared() {
    let mut assets = bundled();
    assert_eq!(assets.loaded_count(), 0);
    let first = assets.animation_set("player.toml").unwrap();
    // "./" is dropped, so this is the same cache entry.
    let second = assets.animation_set("./player.toml").unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    let atlas = assets.atlas("sprites.toml").unwrap();
    assert!(Arc::ptr_eq(&atlas, &assets.atlas("sprites.toml").unwrap()));
    assets.texture("sprites.png").unwrap();
    assert_eq!(assets.loaded_count(), 3);
    assets.clear();
    assert_eq!(assets.loaded_count(), 0);
}

#[test]
fn paths_outside_the_root_and_missing_files_are_rejected() {
    let mut assets = bundled();
    for path in ["../Cargo.toml", "", "."] {
        assert!(matches!(
            assets.texture(path),
            Err(AssetError::InvalidPath(_))
        ));
    }
    let absolute = std::env::current_dir().unwrap();
    assert!(matches!(
        assets.texture(absolute),
        Err(AssetError::InvalidPath(_))
    ));
    assert!(matches!(
        assets.texture("missing.png"),
        Err(AssetError::Sprite(_))
    ));
    assert_eq!(assets.loaded_count(), 0);
}
