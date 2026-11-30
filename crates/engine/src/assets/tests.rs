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

// ---- Chapter 17 ----

use std::fs::{File, FileTimes};
use std::path::PathBuf;

use crate::{Atlas, LoadedMap, Texture};
use std::sync::Mutex;
use std::thread::ThreadId;
use std::time::{Duration, SystemTime};

fn write_png(path: &Path, width: u32) {
    image::RgbaImage::new(width, 2).save(path).unwrap();
}

// Rewrites a file's timestamp so a change is seen even on coarse filesystems.
fn touch(path: &Path, seconds_ahead: u64) {
    let file = File::options().write(true).open(path).unwrap();
    let when = SystemTime::now() + Duration::from_secs(seconds_ahead);
    file.set_times(FileTimes::new().set_modified(when)).unwrap();
}

fn atlas_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write_png(&dir.path().join("sheet.png"), 4);
    std::fs::write(
        dir.path().join("atlas.toml"),
        "image = 'sheet.png'\n[regions.a]\nx = 0\ny = 0\nwidth = 1\nheight = 1\n",
    )
    .unwrap();
    dir
}

#[test]
fn handles_dedupe_and_track_usage() {
    let mut assets = bundled();
    let first = assets.load::<Texture>("sprites.png").unwrap();
    let second = assets.load::<Texture>("./sprites.png").unwrap();
    assert_eq!(first, second);
    assert_eq!(assets.loaded_count(), 1);
    assert_eq!(assets.usage(&first), 2);
    drop(second);
    assert_eq!(assets.usage(&first), 1);
    assert_eq!(assets.status(&first), AssetStatus::Ready);
    assert_eq!(assets.unload_unused(), 0);
    let id = first.id().clone();
    drop(first);
    assert_eq!(assets.unload_unused(), 1);
    assert_eq!(assets.loaded_count(), 0);
    assert!(
        assets
            .take_events()
            .iter()
            .any(|event| event.id == id && event.kind == AssetEventKind::Unloaded)
    );
}

#[test]
fn explicit_unload_falls_back() {
    let mut assets = bundled();
    let handle = assets.load::<Texture>("sprites.png").unwrap();
    assert!(assets.unload(&handle));
    assert_eq!(assets.status(&handle), AssetStatus::Unloaded);
    assert_eq!(assets.get(&handle).unwrap().size(), [8, 8]);
}

#[test]
fn atlas_and_texture_share_pixels_and_record_dependencies() {
    let mut assets = bundled();
    let atlas = assets.load::<Atlas>("sprites.toml").unwrap();
    let texture = assets.load::<Texture>("sprites.png").unwrap();
    assert_eq!(
        *assets.get(&texture).unwrap(),
        *assets.get(&atlas).unwrap().texture()
    );
    assert_eq!(
        assets.dependencies(&atlas),
        vec![PathBuf::from("sprites.png")]
    );
}

#[test]
fn async_failures_use_the_fallback() {
    let mut assets = bundled();
    let handle = assets.load_async::<Texture>("missing.png").unwrap();
    assert_eq!(assets.status(&handle), AssetStatus::Loading);
    assert_eq!(assets.get(&handle).unwrap().size(), [8, 8]);
    assets.wait_idle();
    assert!(matches!(assets.status(&handle), AssetStatus::Failed(_)));
    assert_eq!(assets.pending(), 0);
    assert_eq!(assets.get(&handle).unwrap().size(), [8, 8]);
    assert!(matches!(
        assets.load::<Texture>("missing.png"),
        Err(AssetError::Sprite(_))
    ));
}

#[test]
fn preload_loads_everything_in_the_background() {
    let mut assets = bundled();
    let handles = assets
        .preload::<Texture, _>(["sprites.png", "sprites.png"])
        .unwrap();
    let atlas = assets.load_async::<Atlas>("sprites.toml").unwrap();
    assets.wait_idle();
    assert!(
        handles
            .iter()
            .all(|h| assets.status(h) == AssetStatus::Ready)
    );
    assert_eq!(assets.status(&atlas), AssetStatus::Ready);
    assert_eq!(assets.loaded_count(), 2);
}

struct ThreadRecorder {
    load: Mutex<Option<ThreadId>>,
    finalize: Mutex<Option<ThreadId>>,
}

struct RecordingLoader(Arc<ThreadRecorder>);

#[derive(Debug)]
struct Marker;

impl Asset for Marker {}

impl AssetLoader for RecordingLoader {
    type Asset = Marker;

    fn load(&self, _: &mut LoadContext) -> Result<Marker, AssetError> {
        *self.0.load.lock().unwrap() = Some(std::thread::current().id());
        Ok(Marker)
    }

    fn finalize(&self, asset: Marker) -> Marker {
        *self.0.finalize.lock().unwrap() = Some(std::thread::current().id());
        asset
    }
}

#[test]
fn background_loads_finalize_on_the_polling_thread() {
    let recorder = Arc::new(ThreadRecorder {
        load: Mutex::new(None),
        finalize: Mutex::new(None),
    });
    let mut assets = bundled();
    assets.register_loader(RecordingLoader(Arc::clone(&recorder)));
    let handle = assets.load_async::<Marker>("anything").unwrap();
    assets.wait_idle();
    assert_eq!(assets.status(&handle), AssetStatus::Ready);
    let here = std::thread::current().id();
    assert_ne!(recorder.load.lock().unwrap().unwrap(), here);
    assert_eq!(recorder.finalize.lock().unwrap().unwrap(), here);
}

struct PanickingLoader;

impl AssetLoader for PanickingLoader {
    type Asset = Marker;

    fn load(&self, _: &mut LoadContext) -> Result<Marker, AssetError> {
        panic!("boom");
    }
}

#[test]
fn a_panicking_loader_fails_instead_of_hanging() {
    let mut assets = bundled();
    assets.register_loader(PanickingLoader);
    let handle = assets.load_async::<Marker>("anything").unwrap();
    assets.wait_idle();
    assert!(matches!(assets.status(&handle), AssetStatus::Failed(_)));
}

#[test]
fn assets_without_a_loader_are_an_error() {
    let mut assets = bundled();
    assert!(matches!(
        assets.load::<Marker>("anything"),
        Err(AssetError::NoLoader(_))
    ));
}

#[test]
fn hot_reload_reloads_assets_whose_files_changed() {
    let dir = atlas_dir();
    let mut assets = AssetManager::new(dir.path());
    let atlas = assets.load::<Atlas>("atlas.toml").unwrap();
    assert_eq!(assets.get(&atlas).unwrap().texture().size(), [4, 2]);
    assert_eq!(assets.reload_changed(), 0);
    assets.take_events();

    write_png(&dir.path().join("sheet.png"), 6);
    touch(&dir.path().join("sheet.png"), 30);
    assert_eq!(assets.reload_changed(), 1);
    // The asset keeps working until the reload lands.
    assert_eq!(assets.get(&atlas).unwrap().texture().size(), [4, 2]);
    assets.wait_idle();
    assert_eq!(assets.get(&atlas).unwrap().texture().size(), [6, 2]);
    assert_eq!(assets.version(&atlas), 1);
    assert_eq!(assets.reload_changed(), 0);
    assert!(
        assets
            .take_events()
            .iter()
            .any(|event| event.kind == AssetEventKind::Reloaded)
    );
}

#[derive(serde::Deserialize, Debug, PartialEq)]
struct Settings {
    volume: u32,
}

#[test]
fn data_files_load_from_toml_and_json_and_keep_old_data_on_bad_reload() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.toml"), "volume = 3").unwrap();
    std::fs::write(dir.path().join("b.json"), r#"{"volume": 4}"#).unwrap();
    std::fs::write(dir.path().join("c.txt"), "volume = 5").unwrap();
    let mut assets = AssetManager::new(dir.path());
    assets.register_loader(DataLoader::<Settings>::new());
    let toml = assets.load::<DataFile<Settings>>("a.toml").unwrap();
    let json = assets.load::<DataFile<Settings>>("b.json").unwrap();
    assert_eq!(assets.get(&toml).unwrap().0, Settings { volume: 3 });
    assert_eq!(assets.get(&json).unwrap().0, Settings { volume: 4 });
    assert!(matches!(
        assets.load::<DataFile<Settings>>("c.txt"),
        Err(AssetError::Data { .. })
    ));

    std::fs::write(dir.path().join("a.toml"), "volume = [").unwrap();
    touch(&dir.path().join("a.toml"), 30);
    assert_eq!(assets.reload_changed(), 1);
    assets.wait_idle();
    assert_eq!(assets.get(&toml).unwrap().0, Settings { volume: 3 });
    assert_eq!(assets.version(&toml), 0);
    // The bad file is not retried until it changes again.
    assert_eq!(assets.reload_changed(), 0);
}

#[test]
fn maps_load_through_the_manager() {
    let mut assets = bundled();
    let map = assets.load::<LoadedMap>("example-map.json").unwrap();
    assert_eq!(assets.status(&map), AssetStatus::Ready);
    assert!(!assets.dependencies(&map).is_empty() || assets.get(&map).is_some());
}
