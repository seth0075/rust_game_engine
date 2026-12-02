use engine_core::{EventCursor, Events};
use engine_world::{Grid, GridCoord};
use rust_game_engine::{Vec2, World};

#[test]
fn facade_and_foundation_crates_share_event_types() {
    let _: Events<i32> = rust_game_engine::Events::new();
    let mut world = World::new();
    world.register_event::<i32>();
    world.send_event(42).unwrap();
    let mut cursor = EventCursor::new();
    assert_eq!(
        world
            .events::<i32>()
            .unwrap()
            .read(&mut cursor)
            .copied()
            .collect::<Vec<_>>(),
        vec![42]
    );
}

#[test]
fn facade_and_world_crate_share_grid_types() {
    let grid = Grid::new(GridCoord::new(0, 0), 2, 2, Vec2::ONE).unwrap();
    let facade_grid: rust_game_engine::Grid = grid;
    let coord: rust_game_engine::GridCoord = GridCoord::new(1, 1);
    assert!(facade_grid.contains(coord));
}

#[test]
fn facade_and_core_share_time_types() {
    let time = engine_core::Time::new(std::time::Instant::now());
    let facade_time: rust_game_engine::Time = time;
    assert_eq!(facade_time.elapsed(), std::time::Duration::ZERO);
}

#[test]
fn facade_and_subsystem_crates_share_types() {
    let _: rust_game_engine::InputConfig = engine_platform::InputConfig::default();
    let _: rust_game_engine::Camera2d = engine_render::Camera2d::new([320, 180]).unwrap();
    let _: rust_game_engine::UiRect = engine_ui::UiRect::new(0.0, 0.0, 10.0, 10.0);
    let _: rust_game_engine::AssetStatus = engine_assets::AssetStatus::Ready;
    let _: rust_game_engine::AudioOptions = engine_audio::AudioOptions::default();
    let _: rust_game_engine::Console = engine_debug::Console::new();
}

#[test]
fn default_asset_manager_still_registers_the_audio_loader() {
    let directory = tempfile::tempdir().unwrap();
    let mut assets = rust_game_engine::AssetManager::new(directory.path());
    assert!(matches!(
        assets.load::<engine_audio::Sound>("missing.wav"),
        Err(rust_game_engine::AssetError::Io { .. })
    ));
}
