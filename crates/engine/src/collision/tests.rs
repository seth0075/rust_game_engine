use std::sync::Arc;

use super::*;
use crate::sprite::TextureData;
use crate::{
    Character, GameObject, Grid, GridCoord, MovementConfig, MovementInput, ObjectId, ObjectWorld,
    TileCollision, TileDefinition, TileId, TileProperties, Tilemap, Tileset, Transform2d, Vec2,
};
use crate::{Texture, TextureFilter, TextureRegion};

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn square(min_x: f32, min_y: f32, size: f32) -> Aabb {
    Aabb::new(v(min_x, min_y), v(min_x + size, min_y + size)).unwrap()
}

/// A 10x10 map of 1-unit tiles whose tile 1 is solid and tile 2 is walkable.
fn map(solid: &[(i32, i32)]) -> Tilemap {
    let tile = |collision| TileDefinition {
        texture: Texture {
            data: Arc::new(TextureData {
                size: [1, 1],
                pixels: vec![255; 4],
            }),
        },
        region: TextureRegion {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        filter: TextureFilter::Nearest,
        properties: TileProperties {
            collision,
            ..TileProperties::default()
        },
    };
    let mut tileset = Tileset::default();
    tileset
        .register(TileId(1), tile(TileCollision::Solid))
        .unwrap();
    tileset
        .register(TileId(2), tile(TileCollision::None))
        .unwrap();
    let grid = Grid::new(GridCoord::new(0, 0), 10, 10, Vec2::ONE).unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let layer = map.add_layer(0).unwrap();
    map.set_tile(layer, GridCoord::new(0, 9), TileId(2))
        .unwrap();
    for &(x, y) in solid {
        map.set_tile(layer, GridCoord::new(x, y), TileId(1))
            .unwrap();
    }
    map
}

fn object(
    world: &mut ObjectWorld,
    position: Vec2,
    configure: impl FnOnce(&mut Collider),
) -> ObjectId {
    let mut collider = Collider::new(Vec2::ZERO, Vec2::ONE).unwrap();
    configure(&mut collider);
    let mut object = GameObject::new();
    object
        .set_transform(Transform2d {
            position,
            ..Transform2d::default()
        })
        .unwrap();
    object.set_collider(Some(collider)).unwrap();
    world.create(object).unwrap()
}

#[test]
fn boxes_intersect_only_with_shared_area_and_contain_points_half_open() {
    let a = square(0.0, 0.0, 2.0);
    assert!(a.intersects(&square(1.0, 1.0, 2.0)));
    assert!(!a.intersects(&square(2.0, 0.0, 2.0)), "touching edges");
    assert!(a.contains_point(v(0.0, 0.0)));
    assert!(!a.contains_point(v(2.0, 1.0)));
    assert!(Aabb::new(v(0.0, 0.0), v(0.0, 1.0)).is_err());
    assert!(Aabb::new(v(f32::NAN, 0.0), v(1.0, 1.0)).is_err());
}

#[test]
fn collider_offset_and_size_place_the_box_around_the_object() {
    let collider = Collider::new(v(0.0, -2.0), v(4.0, 2.0)).unwrap();
    let aabb = collider.aabb_at(v(10.0, 10.0)).unwrap();
    assert_eq!((aabb.min(), aabb.max()), (v(8.0, 7.0), v(12.0, 9.0)));
    assert!(Collider::new(Vec2::ZERO, v(0.0, 1.0)).is_err());
}

#[test]
fn finds_tiles_under_a_box_and_only_solid_ones() {
    let map = map(&[(2, 2), (3, 3)]);
    let aabb = Aabb::new(v(1.5, 1.5), v(3.5, 3.5)).unwrap();
    assert_eq!(map.tiles_overlapping(&aabb).len(), 9);
    assert_eq!(
        map.solid_tiles_overlapping(&aabb),
        [GridCoord::new(2, 2), GridCoord::new(3, 3)]
    );
    // A box exactly filling one tile overlaps only that tile.
    assert_eq!(map.tiles_overlapping(&square(4.0, 4.0, 1.0)).len(), 1);
    assert!(map.tiles_overlapping(&square(-9.0, -9.0, 2.0)).is_empty());
}

#[test]
fn horizontal_and_vertical_collisions_stop_at_wall_faces() {
    let map = map(&[(5, 2), (1, 6)]);
    let right = map
        .sweep_axis(&square(1.0, 2.0, 1.0), Axis::Horizontal, 10.0)
        .unwrap();
    assert_eq!(right.travel, 3.0);
    assert!(right.blocked);
    assert_eq!(right.tile, Some(GridCoord::new(5, 2)));

    let left = map
        .sweep_axis(&square(8.0, 2.0, 1.0), Axis::Horizontal, -10.0)
        .unwrap();
    assert_eq!((left.travel, left.tile), (-2.0, Some(GridCoord::new(5, 2))));

    let up = map
        .sweep_axis(&square(1.0, 2.0, 1.0), Axis::Vertical, 10.0)
        .unwrap();
    assert_eq!((up.travel, up.tile), (3.0, Some(GridCoord::new(1, 6))));

    let free = map
        .sweep_axis(&square(1.0, 2.0, 1.0), Axis::Horizontal, 2.0)
        .unwrap();
    assert!(!free.blocked && free.travel == 2.0 && free.tile.is_none());
}

#[test]
fn fast_movement_cannot_tunnel_through_thin_walls() {
    let map = map(&[(5, 4)]);
    let moved = map
        .move_and_collide(&square(0.0, 4.0, 1.0), v(1000.0, 0.0))
        .unwrap();
    assert_eq!(moved.aabb.max().x, 5.0);
    assert!(moved.blocked_x && !moved.blocked_y);
}

#[test]
fn boxes_slide_along_walls_and_floors_without_snagging() {
    let wall = map(&[(5, 0), (5, 1), (5, 2), (5, 3)]);
    let slid = wall
        .move_and_collide(&square(4.0, 1.0, 1.0), v(1.0, 1.0))
        .unwrap();
    assert!(slid.blocked_x && !slid.blocked_y);
    assert_eq!(slid.moved, v(0.0, 1.0));

    let floor: Vec<_> = (0..10).map(|x| (x, 0)).collect();
    let floor = map(&floor);
    let mut aabb = square(0.5, 1.0, 1.0);
    for _ in 0..20 {
        let step = floor.move_and_collide(&aabb, v(0.3, -0.1)).unwrap();
        assert!(!step.blocked_x, "resting on a floor must not block sliding");
        assert!(step.blocked_y);
        aabb = step.aabb;
        if aabb.max().x > 9.0 {
            break;
        }
    }
    assert!(aabb.min().x > 2.0);
}

#[test]
fn map_edges_keep_boxes_inside() {
    let map = map(&[]);
    assert_eq!(map.world_bounds().unwrap(), square(0.0, 0.0, 10.0));
    let moved = map
        .move_and_collide(&square(1.0, 1.0, 1.0), v(-50.0, 50.0))
        .unwrap();
    assert_eq!(moved.aabb.min().x, 0.0);
    assert_eq!(moved.aabb.max().y, 10.0);
    assert!(moved.blocked_x && moved.blocked_y);
    assert!(
        map.move_and_collide(&square(1.0, 1.0, 1.0), v(f32::NAN, 0.0))
            .is_err()
    );
}

#[test]
fn objects_report_enter_and_exit_events_once() {
    let mut world = ObjectWorld::new();
    let a = object(&mut world, v(0.0, 0.0), |_| {});
    let b = object(&mut world, v(5.0, 0.0), |_| {});
    let mut collisions = CollisionWorld::new(2.0).unwrap();
    assert!(collisions.update(&world).unwrap().is_empty());

    world
        .get_mut(b)
        .unwrap()
        .set_transform(Transform2d {
            position: v(0.5, 0.0),
            ..Transform2d::default()
        })
        .unwrap();
    let events = collisions.update(&world).unwrap();
    assert_eq!(
        events,
        [CollisionEvent {
            kind: CollisionEventKind::Enter,
            a,
            b,
            trigger: false
        }]
    );
    assert!(collisions.is_touching(b, a));
    assert_eq!(collisions.touching(a), [b]);
    assert!(
        collisions.update(&world).unwrap().is_empty(),
        "no repeat events"
    );

    world.destroy(b).unwrap();
    let events = collisions.update(&world).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, CollisionEventKind::Exit);
    assert!(!collisions.is_touching(a, b));
}

#[test]
fn layers_masks_static_bodies_and_triggers_filter_pairs() {
    let mut world = ObjectWorld::new();
    let player = object(&mut world, v(0.0, 0.0), |c| {
        c.layers = 0b01;
        c.mask = 0b10;
    });
    let wall = object(&mut world, v(0.2, 0.0), |c| {
        c.layers = 0b10;
        c.body = BodyKind::Static;
    });
    // Overlaps the player, but the player's mask excludes layer 3.
    object(&mut world, v(0.0, 0.2), |c| {
        c.layers = 0b100;
        c.mask = 0b100;
    });
    // Two static colliders never collide with each other.
    let wall2 = object(&mut world, v(10.0, 10.0), |c| {
        c.layers = 0b10;
        c.body = BodyKind::Static;
    });
    object(&mut world, v(10.2, 10.0), |c| {
        c.layers = 0b10;
        c.body = BodyKind::Static;
    });
    let zone = object(&mut world, v(0.0, -0.2), |c| {
        c.layers = 0b10;
        c.body = BodyKind::Static;
        c.trigger = true;
    });
    let mut collisions = CollisionWorld::new(4.0).unwrap();
    let events = collisions.update(&world).unwrap();
    let pairs: Vec<_> = events.iter().map(|e| (e.a, e.b, e.trigger)).collect();
    assert_eq!(pairs, [(player, wall, false), (player, zone, true)]);
    assert!(collisions.touching(wall2).is_empty());
}

#[test]
fn child_colliders_follow_their_parent() {
    let mut world = ObjectWorld::new();
    let parent = object(&mut world, v(20.0, 0.0), |c| c.layers = 0);
    let child = object(&mut world, v(1.0, 0.0), |_| {});
    world.set_parent(child, Some(parent)).unwrap();
    let mut collisions = CollisionWorld::new(4.0).unwrap();
    collisions.update(&world).unwrap();
    assert_eq!(collisions.aabb(child).unwrap().center(), v(21.0, 0.0));
}

#[test]
fn rectangle_and_radius_queries_respect_masks() {
    let mut world = ObjectWorld::new();
    let near = object(&mut world, v(1.0, 1.0), |_| {});
    let far = object(&mut world, v(20.0, 20.0), |_| {});
    let other_layer = object(&mut world, v(1.5, 1.0), |c| c.layers = 0b10);
    let mut collisions = CollisionWorld::new(4.0).unwrap();
    collisions.update(&world).unwrap();

    let rect = Aabb::new(v(0.0, 0.0), v(3.0, 3.0)).unwrap();
    assert_eq!(
        collisions.query_rect(&rect, u32::MAX).unwrap(),
        [near, other_layer]
    );
    assert_eq!(collisions.query_rect(&rect, 0b01).unwrap(), [near]);

    assert_eq!(
        collisions.query_radius(v(4.0, 1.0), 2.5, u32::MAX).unwrap(),
        [near, other_layer]
    );
    assert!(
        collisions
            .query_radius(v(4.0, 1.0), 1.0, u32::MAX)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        collisions
            .query_radius(v(20.0, 24.0), 3.6, u32::MAX)
            .unwrap(),
        [far]
    );
    assert!(collisions.query_radius(v(0.0, 0.0), 0.0, 1).is_err());
}

#[test]
fn raycasts_find_the_nearest_matching_object() {
    let mut world = ObjectWorld::new();
    let first = object(&mut world, v(5.0, 0.0), |_| {});
    let second = object(&mut world, v(12.0, 0.0), |_| {});
    let ignored = object(&mut world, v(3.0, 0.0), |c| c.layers = 0b10);
    let mut collisions = CollisionWorld::new(2.0).unwrap();
    collisions.update(&world).unwrap();

    let hit = collisions
        .raycast(v(0.0, 0.0), v(2.0, 0.0), 100.0, 0b01)
        .unwrap()
        .unwrap();
    assert_eq!(hit.object, first);
    assert!((hit.distance - 4.5).abs() < 1e-4);
    assert_eq!(hit.normal, v(-1.0, 0.0));
    let blocked = collisions
        .raycast(v(0.0, 0.0), v(1.0, 0.0), 3.0, u32::MAX)
        .unwrap();
    assert_eq!(blocked.map(|hit| hit.object), Some(ignored));
    assert!(
        collisions
            .raycast(v(0.0, 0.0), v(1.0, 0.0), 4.0, 0b01)
            .unwrap()
            .is_none()
    );
    assert!(
        collisions
            .raycast(v(0.0, 5.0), v(1.0, 0.0), 100.0, u32::MAX)
            .unwrap()
            .is_none()
    );
    assert!(collisions.raycast(Vec2::ZERO, Vec2::ZERO, 1.0, 1).is_err());
    let _ = second;
}

#[test]
fn grid_traversal_visits_every_crossed_cell_in_order() {
    let cells = grid_ray_cells(v(0.5, 0.5), v(1.0, 1.0), 3.0, Vec2::ONE).unwrap();
    let coords: Vec<_> = cells
        .iter()
        .map(|cell| (cell.coord.x, cell.coord.y))
        .collect();
    assert_eq!(coords.first(), Some(&(0, 0)));
    assert!(coords.contains(&(1, 1)) && coords.contains(&(2, 2)));
    assert!(
        cells
            .windows(2)
            .all(|pair| pair[0].distance <= pair[1].distance)
    );

    let along = grid_ray_cells(v(0.5, 0.5), v(-1.0, 0.0), 2.0, Vec2::ONE).unwrap();
    let coords: Vec<_> = along.iter().map(|cell| cell.coord.x).collect();
    assert_eq!(coords, [0, -1, -2]);
    assert_eq!(
        grid_ray_cells(v(0.0, 0.0), v(1.0, 0.0), 1e12, Vec2::splat(1e-3))
            .unwrap_err()
            .to_string(),
        CollisionError::RayTooLong.to_string()
    );
}

#[test]
fn tile_raycast_reports_the_first_solid_tile() {
    let map = map(&[(6, 3), (8, 3)]);
    let hit = map
        .raycast(v(1.5, 3.5), v(1.0, 0.0), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!(hit.coord, GridCoord::new(6, 3));
    assert!((hit.distance - 4.5).abs() < 1e-4);
    assert!((hit.point.x - 6.0).abs() < 1e-4);
    assert!(
        map.raycast(v(1.5, 3.5), v(1.0, 0.0), 4.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn spatial_hash_returns_each_nearby_object_once() {
    let mut world = ObjectWorld::new();
    let big = object(&mut world, v(0.0, 0.0), |c| c.size = v(9.0, 9.0));
    let far = object(&mut world, v(100.0, 100.0), |_| {});
    let mut hash = SpatialHash::new(2.0).unwrap();
    for id in [big, far] {
        let collider = world.get(id).unwrap().collider().unwrap();
        let position = world.get(id).unwrap().transform().position;
        hash.insert(id, &collider.aabb_at(position).unwrap())
            .unwrap();
    }
    assert_eq!(hash.query(&square(-1.0, -1.0, 2.0)).unwrap(), [big]);
    hash.clear();
    assert!(hash.query(&square(-1.0, -1.0, 2.0)).unwrap().is_empty());
    assert!(SpatialHash::new(0.0).is_err());
}

#[test]
fn characters_stop_at_solid_tiles_and_keep_sliding() {
    let wall: Vec<_> = (0..10).map(|y| (5, y)).collect();
    let map = map(&wall);
    let mut world = ObjectWorld::new();
    let id = object(&mut world, v(2.5, 4.5), |_| {});
    let collider = world.get(id).unwrap().collider().unwrap();
    let mut character = Character::new(
        &world,
        id,
        MovementConfig {
            walk_speed: 10.0,
            run_speed: 10.0,
            acceleration: 1000.0,
        },
    )
    .unwrap();
    let step = std::time::Duration::from_millis(16);
    let toward_wall = MovementInput::new(v(1.0, 0.5), v(0.0, 0.0), false).unwrap();
    for _ in 0..120 {
        character
            .fixed_update_with_tiles(&mut world, toward_wall, step, &collider, &map)
            .unwrap();
    }
    let position = character.position();
    assert!(
        (position.x - 4.5).abs() < 1e-3,
        "stopped at the wall: {position:?}"
    );
    assert!(
        (position.y - 9.5).abs() < 1e-3,
        "slid up to the map edge: {position:?}"
    );
    assert_eq!(character.velocity().x, 0.0);
}

#[test]
fn debug_drawing_submits_outlines() {
    let mut scene = crate::RenderScene::default();
    square(0.0, 0.0, 4.0)
        .draw_debug(&mut scene, [1.0; 4], DrawOptions::default())
        .unwrap();
    let mut world = ObjectWorld::new();
    object(&mut world, v(0.0, 0.0), |_| {});
    let mut collisions = CollisionWorld::new(2.0).unwrap();
    collisions.update(&world).unwrap();
    collisions
        .draw_debug(&mut scene, DrawOptions::default())
        .unwrap();
}
