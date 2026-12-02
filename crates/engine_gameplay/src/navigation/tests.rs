use std::time::Duration;

use rust_game_engine::{
    Character, Grid, GridCoord, MovementConfig, Texture, TextureFilter, TextureRegion,
    TileCollision, TileDefinition, TileId, TileProperties, Tilemap, Tileset, Transform2d, Vec2,
    World,
};

use super::*;
use crate::{ObjectDefinition, ObjectRegistry, WorldObject};

fn coord(x: i32, y: i32) -> GridCoord {
    GridCoord::new(x, y)
}

fn grid(width: u32, height: u32) -> NavGrid {
    NavGrid::new(Grid::new(coord(0, 0), width, height, Vec2::ONE).unwrap())
}

#[test]
fn weighted_search_and_unreachable_paths() {
    let mut nav = grid(3, 3);
    nav.set_cost(coord(1, 0), 20).unwrap();
    let bfs = nav
        .find_path(coord(0, 0), coord(2, 0), NavAlgorithm::BreadthFirst, false)
        .unwrap()
        .unwrap();
    assert_eq!(bfs.cost, 21);
    for algorithm in [NavAlgorithm::Dijkstra, NavAlgorithm::AStar] {
        let path = nav
            .find_path(coord(0, 0), coord(2, 0), algorithm, false)
            .unwrap()
            .unwrap();
        assert_eq!(path.cost, 4);
    }
    for y in 0..3 {
        nav.set_walkable(coord(1, y), false).unwrap();
    }
    assert!(
        nav.find_path(coord(0, 0), coord(2, 0), NavAlgorithm::AStar, false)
            .unwrap()
            .is_none()
    );
    assert!(
        nav.find_path(coord(-1, 0), coord(2, 0), NavAlgorithm::AStar, false)
            .is_err()
    );
}

#[test]
fn diagonal_search_cannot_cut_corners() {
    let mut nav = grid(2, 2);
    nav.set_walkable(coord(1, 0), false).unwrap();
    let detour = nav
        .find_path(coord(0, 0), coord(1, 1), NavAlgorithm::AStar, true)
        .unwrap()
        .unwrap();
    assert_eq!(detour.cost, 2);
    nav.set_walkable(coord(1, 0), true).unwrap();
    let path = nav
        .find_path(coord(0, 0), coord(1, 1), NavAlgorithm::AStar, true)
        .unwrap()
        .unwrap();
    assert_eq!(path.cost, 1);
    assert_eq!(
        manhattan_distance(coord(i32::MIN, 0), coord(i32::MAX, 1)),
        u64::from(u32::MAX) + 1
    );
}

#[test]
fn follower_replans_for_dynamic_obstacle_and_arrives() {
    let nav = grid(3, 2);
    let mut follower = PathFollower::new(coord(2, 0), NavAlgorithm::AStar, false);
    let input = follower
        .update(&nav, Vec2::new(0.5, 0.5), 0.01, &[])
        .unwrap();
    assert_eq!(input.direction(), Vec2::X);
    let input = follower
        .update(&nav, Vec2::new(0.5, 0.5), 0.01, &[coord(1, 0)])
        .unwrap();
    assert_eq!(input.direction(), Vec2::Y);
    assert!(!follower.path().unwrap().tiles.contains(&coord(1, 0)));
    let mut at_goal = PathFollower::new(coord(2, 0), NavAlgorithm::AStar, false);
    at_goal
        .update(&nav, Vec2::new(2.5, 0.5), 0.01, &[])
        .unwrap();
    assert_eq!(at_goal.status(), PathStatus::Arrived);
    let input = at_goal
        .update(&nav, Vec2::new(2.2, 0.5), 0.01, &[])
        .unwrap();
    assert_eq!(at_goal.status(), PathStatus::Moving);
    assert_eq!(input.direction(), Vec2::X);
    assert!(at_goal.update(&nav, Vec2::new(2.5, 0.5), 0.5, &[]).is_err());
}

#[test]
fn follower_drives_character_to_waypoints() {
    let nav = grid(4, 2);
    let mut world = World::new();
    let entity = world
        .spawn_object(Transform2d {
            position: Vec2::new(0.5, 0.5),
            ..Transform2d::default()
        })
        .unwrap();
    world
        .add_character(
            entity,
            MovementConfig {
                walk_speed: 1.0,
                run_speed: 1.0,
                acceleration: 100.0,
            },
        )
        .unwrap();
    world
        .insert(
            entity,
            PathFollower::new(coord(3, 0), NavAlgorithm::AStar, false),
        )
        .unwrap();
    let mut status = PathStatus::Moving;
    for _ in 0..100 {
        status = follow_path(
            &mut world,
            entity,
            &nav,
            None,
            0.06,
            &[],
            Duration::from_millis(50),
        )
        .unwrap();
        if status == PathStatus::Arrived {
            break;
        }
    }
    assert_eq!(status, PathStatus::Arrived);
    assert!((world.get::<Character>(entity).unwrap().position().x - 3.5).abs() <= 0.06);
}

#[test]
fn directed_map_routes_and_unloaded_transit() {
    let edge = MapConnection {
        from_map: "farm".into(),
        from_tile: coord(1, 2),
        to_map: "town".into(),
        to_tile: coord(0, 0),
        duration: Duration::from_secs(5),
    };
    let mut graph = MapGraph::default();
    graph.add(edge.clone()).unwrap();
    assert_eq!(
        graph.route("farm", "town").unwrap().connections,
        vec![edge.clone()]
    );
    assert!(graph.route("town", "farm").is_none());
    let mut travel = MapTravel::new("farm", coord(1, 2)).unwrap();
    travel.begin(&edge).unwrap();
    assert_eq!(travel.advance(Duration::from_secs(3)), Duration::ZERO);
    assert!(
        matches!(travel.location(), TravelLocation::InTransit { remaining, .. } if *remaining == Duration::from_secs(2))
    );
    assert_eq!(
        travel.advance(Duration::from_secs(4)),
        Duration::from_secs(2)
    );
    assert_eq!(
        travel.location(),
        &TravelLocation::OnMap {
            map: "town".into(),
            tile: coord(0, 0)
        }
    );
}

#[test]
fn tile_and_object_refresh_preserves_other_blockers_and_costs() {
    let grid = Grid::new(coord(0, 0), 3, 2, Vec2::ONE).unwrap();
    let mut tiles = Tileset::default();
    tiles
        .register(
            TileId(1),
            TileDefinition {
                texture: Texture::from_rgba8([1, 1], vec![255; 4]).unwrap(),
                region: TextureRegion {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                filter: TextureFilter::Nearest,
                properties: TileProperties {
                    collision: TileCollision::Solid,
                    ..TileProperties::default()
                },
            },
        )
        .unwrap();
    let mut map = Tilemap::new(grid, tiles);
    let layer = map.add_layer(0).unwrap();
    map.set_tile(layer, coord(0, 0), TileId(1)).unwrap();
    let mut nav = NavGrid::from_tilemap(&map);
    nav.set_cost(coord(2, 1), 7).unwrap();

    let mut world = World::new();
    let mut registry = ObjectRegistry::new();
    registry
        .register(ObjectDefinition::new("rock", "Rock").solid())
        .unwrap();
    registry
        .register(ObjectDefinition::new("flower", "Flower"))
        .unwrap();
    world.insert_resource(registry);
    let rock = world.spawn().unwrap();
    world
        .insert(
            rock,
            WorldObject {
                id: crate::ObjectId::new("rock"),
                origin: coord(1, 0),
                rotation: 0,
                state: "default".into(),
                cells: vec![coord(1, 0), coord(1, 1)],
            },
        )
        .unwrap();
    let flower = world.spawn().unwrap();
    world
        .insert(
            flower,
            WorldObject {
                id: crate::ObjectId::new("flower"),
                origin: coord(2, 0),
                rotation: 0,
                state: "default".into(),
                cells: vec![coord(2, 0)],
            },
        )
        .unwrap();
    nav.refresh_objects(&world).unwrap();
    assert!(!nav.is_walkable(coord(0, 0)));
    assert!(!nav.is_walkable(coord(1, 0)));
    assert!(!nav.is_walkable(coord(1, 1)));
    assert!(nav.is_walkable(coord(2, 0)));
    world.despawn(rock).unwrap();
    nav.refresh_objects(&world).unwrap();
    assert!(nav.is_walkable(coord(1, 0)));
    assert!(!nav.is_walkable(coord(0, 0)));
    assert_eq!(
        nav.find_path(coord(2, 0), coord(2, 1), NavAlgorithm::Dijkstra, false)
            .unwrap()
            .unwrap()
            .cost,
        7
    );
    map.remove_tile(layer, coord(0, 0)).unwrap();
    nav.refresh_tiles(&map).unwrap();
    assert!(nav.is_walkable(coord(0, 0)));
}

#[test]
fn astar_matches_dijkstra_on_weighted_grids() {
    let mut nav = grid(5, 5);
    nav.set_walkable(coord(2, 2), false).unwrap();
    nav.set_walkable(coord(1, 3), false).unwrap();
    nav.set_cost(coord(3, 1), 7).unwrap();
    nav.set_cost(coord(0, 2), 3).unwrap();
    for diagonal in [false, true] {
        for start in 0..25 {
            for goal in 0..25 {
                let a = nav.grid().coord_at(start).unwrap();
                let b = nav.grid().coord_at(goal).unwrap();
                let dijkstra = nav
                    .find_path(a, b, NavAlgorithm::Dijkstra, diagonal)
                    .unwrap();
                let astar = nav.find_path(a, b, NavAlgorithm::AStar, diagonal).unwrap();
                assert_eq!(astar.map(|p| p.cost), dijkstra.map(|p| p.cost));
            }
        }
    }
}
