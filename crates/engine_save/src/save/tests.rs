use std::time::Duration;

use super::*;
use engine_gameplay::{
    GameClock, GameClockConfig, GameplayProgress, Inventory, ItemDefinition, ItemRegistry,
    Lifecycle, Stat,
};

fn data(name: &str) -> SaveData {
    let mut save = SaveData::new(SaveMetadata {
        name: name.into(),
        saved_at_unix: 123,
        play_seconds: 45,
        location: "farm".into(),
    });
    save.flags.set_flag("opened", true).unwrap();
    save.entities.insert(
        PersistentId::new("player").unwrap(),
        EntitySnapshot {
            position: Some([10.0, -5.0]),
            inventory: Some(Inventory::new(4)),
            ..EntitySnapshot::default()
        },
    );
    save.resources
        .insert("clock".into(), serde_json::json!({"minute": 30}));
    save
}

#[test]
fn round_trip_backup_corruption_and_slots() {
    let dir = tempfile::tempdir().unwrap();
    let store = SaveStore::new(dir.path()).unwrap();
    let slot = SaveSlot::new("slot_1").unwrap();
    let mut stages = Vec::new();
    store
        .save(&slot, &data("first"), |stage| stages.push(stage))
        .unwrap();
    assert_eq!(stages.last(), Some(&SaveProgress::Complete));
    assert_eq!(store.load(&slot, |_| {}).unwrap(), data("first"));
    store.save(&slot, &data("second"), |_| {}).unwrap();
    assert_eq!(store.metadata(&slot).unwrap().name, "second");
    assert_eq!(store.load_backup(&slot, |_| {}).unwrap(), data("first"));
    assert_eq!(store.slots().unwrap(), vec![slot.clone()]);
    let path = dir.path().join("slot_1.save");
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    envelope["checksum"] = serde_json::json!(0);
    std::fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();
    assert!(matches!(store.load(&slot, |_| {}), Err(SaveError::Corrupt)));
    assert!(matches!(
        store.save(&slot, &data("third"), |_| {}),
        Err(SaveError::Corrupt)
    ));
    assert_eq!(store.load_backup(&slot, |_| {}).unwrap(), data("first"));
    store.restore_backup(&slot).unwrap();
    assert_eq!(store.load(&slot, |_| {}).unwrap(), data("first"));
    store.delete(&slot).unwrap();
    assert!(store.slots().unwrap().is_empty());
}

#[test]
fn simultaneous_saves_preserve_the_previous_completed_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = SaveStore::new(dir.path()).unwrap();
    let slot = SaveSlot::new("shared").unwrap();
    store.save(&slot, &data("initial"), |_| {}).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|name| {
            let directory = dir.path().to_owned();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let store = SaveStore::new(directory).unwrap();
                barrier.wait();
                store
                    .save(&SaveSlot::new("shared").unwrap(), &data(name), |_| {})
                    .unwrap();
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let names = [
        store.load(&slot, |_| {}).unwrap().metadata.name,
        store.load_backup(&slot, |_| {}).unwrap().metadata.name,
    ];
    assert!(names.contains(&"one".to_owned()));
    assert!(names.contains(&"two".to_owned()));
}

#[test]
fn validation_and_unresolved_references_preserve_missing_data() {
    let mut save = data("test");
    let missing = PersistentId::new("missing").unwrap();
    save.entities
        .get_mut(&PersistentId::new("player").unwrap())
        .unwrap()
        .references
        .insert("friend".into(), missing);
    assert_eq!(save.unresolved_references().len(), 1);
    save.entities
        .get_mut(&PersistentId::new("player").unwrap())
        .unwrap()
        .position = Some([f32::NAN, 0.0]);
    assert!(save.validate().is_err());
    assert!(SaveSlot::new("../escape").is_err());
    assert!(PersistentId::new(" ").is_err());
}

#[test]
fn autosave_remains_due_until_success() {
    let mut timer = Autosave::new(Duration::from_secs(5)).unwrap();
    assert!(!timer.advance(Duration::from_secs(4)));
    assert!(timer.advance(Duration::from_secs(1)));
    assert!(timer.due());
    timer.saved();
    assert!(!timer.due());
    assert!(Autosave::new(Duration::ZERO).is_err());
}

#[test]
fn rejects_unknown_versions_and_migrates_registered_old_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = SaveStore::new(dir.path()).unwrap();
    let slot = SaveSlot::new("old").unwrap();
    let payload = serde_json::to_string(&data("legacy")).unwrap();
    let path = dir.path().join("old.save");
    let write = |version| {
        let mut hash = crc32fast::Hasher::new();
        hash.update(&u32::to_le_bytes(version));
        hash.update(payload.as_bytes());
        let file = serde_json::json!({
            "version": version,
            "checksum": hash.finalize(),
            "payload": payload
        });
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    };
    write(0);
    assert!(matches!(
        store.load(&slot, |_| {}),
        Err(SaveError::UnsupportedVersion(0))
    ));
    store.register_migration(0, Ok).unwrap();
    assert_eq!(store.load(&slot, |_| {}).unwrap(), data("legacy"));
    write(2);
    assert!(matches!(
        store.load(&slot, |_| {}),
        Err(SaveError::UnsupportedVersion(2))
    ));
}

#[test]
fn clock_restores_fractional_progress_without_replaying_events() {
    let mut clock = GameClock::new(GameClockConfig::default()).unwrap();
    clock.advance(Duration::from_millis(1500)).unwrap();
    let snapshot = clock.snapshot();
    let mut restored = GameClock::new(GameClockConfig::default()).unwrap();
    restored.restore(&snapshot).unwrap();
    assert_eq!(
        (restored.day(), restored.hour(), restored.minute()),
        (1, 6, 1)
    );
    restored.advance(Duration::from_millis(500)).unwrap();
    assert_eq!(restored.minute(), 2);
    let mut bad = snapshot.clone();
    bad.fractional_real_time = Duration::from_secs(1);
    let before = restored.snapshot();
    assert!(restored.restore(&bad).is_err());
    assert_eq!(restored.snapshot(), before);
}

#[test]
fn capture_persistent_components_and_reserve_unique_items() {
    use rust_game_engine::{Transform2d, Vec2, World};
    let mut registry = ItemRegistry::new();
    let mut definition = ItemDefinition::new("charm", "Charm").unwrap();
    definition.unique = true;
    definition.max_stack = 1;
    registry.register(definition.clone()).unwrap();
    let mut inventory = Inventory::new(1);
    inventory
        .add(&registry, registry.create_stack("charm", 1).unwrap())
        .unwrap();
    let mut world = World::new();
    let player = world
        .spawn_object(Transform2d {
            position: Vec2::new(10.0, 20.0),
            ..Transform2d::default()
        })
        .unwrap();
    world
        .insert(player, PersistentId::new("player").unwrap())
        .unwrap();
    world.insert(player, inventory).unwrap();
    world.insert(player, Lifecycle::new("seed")).unwrap();
    let mut progress = GameplayProgress::default();
    progress
        .statistics
        .define("health", Stat::new(20.0, 0.0, 30.0).unwrap())
        .unwrap();
    world.insert(player, progress).unwrap();
    let mut save = data("snapshot");
    save.entities = capture_entities(&world).unwrap();
    save.clock = Some(
        GameClock::new(GameClockConfig::default())
            .unwrap()
            .snapshot(),
    );
    let dir = tempfile::tempdir().unwrap();
    let store = SaveStore::new(dir.path()).unwrap();
    let slot = SaveSlot::new("world").unwrap();
    store.save(&slot, &save, |_| {}).unwrap();
    save = store.load(&slot, |_| {}).unwrap();
    let captured = &save.entities[&PersistentId::new("player").unwrap()];
    assert_eq!(captured.position, Some([10.0, 20.0]));
    assert_eq!(
        captured
            .statistics
            .as_ref()
            .unwrap()
            .get("health")
            .unwrap()
            .current(),
        20.0
    );
    assert_eq!(captured.lifecycle.as_ref().unwrap().definition, "seed");
    assert!(
        save.validate_items(&ItemRegistry::new())
            .unwrap()
            .contains(&"charm".into())
    );
    assert!(save.validate_items(&registry).unwrap().is_empty());
    let mut after_restart = ItemRegistry::new();
    after_restart.register(definition).unwrap();
    save.reserve_unique_item_ids(&after_restart).unwrap();
    assert_eq!(
        after_restart
            .create_stack("charm", 1)
            .unwrap()
            .unique_id()
            .unwrap()
            .get(),
        2
    );
    let duplicate = world.spawn().unwrap();
    world
        .insert(duplicate, PersistentId::new("player").unwrap())
        .unwrap();
    assert!(capture_entities(&world).is_err());
}

#[test]
fn menu_builds_for_empty_saved_and_corrupt_slots() {
    fn themed_ui() -> rust_game_engine::Ui {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("fonts")
            .join("PressStart2P-Regular.ttf");
        let font = rust_game_engine::Fonts::new().load(path).unwrap();
        let mut ui = rust_game_engine::Ui::new();
        ui.set_theme(rust_game_engine::Theme::new(font));
        ui
    }
    let dir = tempfile::tempdir().unwrap();
    let store = SaveStore::new(dir.path()).unwrap();
    let saved = SaveSlot::new("saved").unwrap();
    let empty = SaveSlot::new("empty").unwrap();
    store.save(&saved, &data("name"), |_| {}).unwrap();
    let mut ui = themed_ui();
    let menu = build_save_menu(
        &mut ui,
        &store,
        &[saved.clone(), empty],
        "Loading 50%",
        None,
    )
    .unwrap();
    assert!(ui.node(menu.root()).is_some());
    std::fs::write(dir.path().join("saved.save"), b"broken").unwrap();
    let mut ui = themed_ui();
    build_save_menu(&mut ui, &store, std::slice::from_ref(&saved), "", None).unwrap();
    let mut ui = themed_ui();
    build_save_menu(&mut ui, &store, &[saved], "", Some("Delete save?")).unwrap();
}

#[test]
fn failed_map_change_does_not_partially_modify_map() {
    use rust_game_engine::{
        Grid, GridCoord, Texture, TextureFilter, TextureRegion, TileDefinition, TileId,
        TileProperties, Tilemap, Tileset, Vec2,
    };
    let grid = Grid::new(GridCoord::new(0, 0), 2, 1, Vec2::ONE).unwrap();
    let mut tiles = Tileset::default();
    tiles
        .register(
            TileId(1),
            TileDefinition {
                texture: Texture::placeholder(),
                region: TextureRegion {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                filter: TextureFilter::Nearest,
                properties: TileProperties::default(),
            },
        )
        .unwrap();
    let mut map = Tilemap::new(grid, tiles);
    map.add_layer(0).unwrap();
    map.set_tile(0, GridCoord::new(0, 0), TileId(1)).unwrap();
    let changes = MapSnapshot {
        tiles: vec![
            TileChange {
                layer: 0,
                x: 0,
                y: 0,
                tile: None,
            },
            TileChange {
                layer: 0,
                x: 1,
                y: 0,
                tile: Some(99),
            },
        ],
        ..MapSnapshot::default()
    };
    assert!(changes.apply_tiles(&mut map).is_err());
    assert_eq!(map.tile(0, GridCoord::new(0, 0)).unwrap(), Some(TileId(1)));
}
