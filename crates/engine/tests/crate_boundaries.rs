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
