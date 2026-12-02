use super::*;
use crate::{Vec2, sprite::TextureData};
use std::sync::Arc;

fn definition() -> TileDefinition {
    TileDefinition {
        texture: Texture {
            data: Arc::new(TextureData {
                size: [2, 1],
                pixels: vec![255; 8],
            }),
        },
        region: TextureRegion {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        filter: TextureFilter::Nearest,
        properties: TileProperties::default(),
    }
}

#[test]
fn tileset_validates_ids_regions_and_preserves_properties() {
    let mut tileset = Tileset::default();
    let mut tile = definition();
    tile.properties.collision = TileCollision::Solid;
    tile.properties
        .metadata
        .insert("damage".into(), 5_i64.into());
    tile.properties
        .metadata
        .insert("description".into(), "flower".into());
    tileset.register(TileId(7), tile.clone()).unwrap();
    assert_eq!(tileset.get(TileId(7)), Some(&tile));
    assert!(matches!(
        tileset.register(TileId(7), definition()),
        Err(TilemapError::DuplicateTile(TileId(7)))
    ));
    let mut invalid = definition();
    invalid.region.x = 2;
    assert!(matches!(
        tileset.register(TileId(8), invalid),
        Err(TilemapError::Sprite(SpriteError::InvalidRegion { .. }))
    ));
    assert!(tileset.get(TileId(8)).is_none());
}

#[test]
fn placement_retrieval_removal_and_layers_validate_inputs() {
    let mut tileset = Tileset::default();
    tileset.register(TileId(1), definition()).unwrap();
    let grid = Grid::new(GridCoord::new(-1, -1), 2, 2, Vec2::ONE).unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let ground = map.add_layer(-1).unwrap();
    let detail = map.add_layer(2).unwrap();
    let coord = GridCoord::new(-1, 0);
    assert_eq!(map.tile(ground, coord).unwrap(), None);
    assert_eq!(map.set_tile(ground, coord, TileId(1)).unwrap(), None);
    assert_eq!(map.tile(ground, coord).unwrap(), Some(TileId(1)));
    assert_eq!(map.tile(detail, coord).unwrap(), None);
    assert!(matches!(
        map.set_tile(ground, coord, TileId(2)),
        Err(TilemapError::UnknownTile(TileId(2)))
    ));
    assert_eq!(map.tile(ground, coord).unwrap(), Some(TileId(1)));
    assert!(matches!(
        map.tile(5, coord),
        Err(TilemapError::InvalidLayer(5))
    ));
    assert!(matches!(
        map.set_tile(ground, GridCoord::new(-2, 0), TileId(1)),
        Err(TilemapError::OutOfBounds(_))
    ));
    assert_eq!(map.remove_tile(ground, coord).unwrap(), Some(TileId(1)));
    assert_eq!(map.remove_tile(ground, coord).unwrap(), None);
    assert!(map.layer_visible(detail).unwrap());
    map.set_layer_visible(detail, false).unwrap();
    assert!(!map.layer_visible(detail).unwrap());
}

#[test]
fn rendering_respects_camera_bounds_layers_and_visibility() {
    let mut tileset = Tileset::default();
    let tile = definition();
    tileset.register(TileId(1), tile.clone()).unwrap();
    let grid = Grid::new(GridCoord::new(-3, -2), 6, 4, Vec2::ONE).unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let ground = map.add_layer(-2).unwrap();
    let detail = map.add_layer(3).unwrap();
    for x in [-3, -2, 0, 1, 2] {
        map.set_tile(ground, GridCoord::new(x, 0), TileId(1))
            .unwrap();
    }
    map.set_tile(detail, GridCoord::new(0, 0), TileId(1))
        .unwrap();
    let mut camera = Camera2d::new([2, 2]).unwrap();
    let mut all = RenderScene::default();
    all.set_camera(camera.clone());
    assert_eq!(map.draw_all(&mut all).unwrap(), 6);
    let mut visible = RenderScene::default();
    visible.set_camera(camera.clone());
    assert_eq!(map.draw_visible(&mut visible).unwrap(), 4);
    let mut expected = RenderScene::default();
    expected.set_camera(camera.clone());
    for (x, layer) in [(-2, -2), (0, -2), (1, -2), (0, 3)] {
        let mut sprite = Sprite::new(tile.texture.clone());
        sprite.region = tile.region;
        sprite.position = [x as f32, 0.0];
        sprite.size = [1.0, 1.0];
        sprite.origin = [0.0, 0.0];
        expected
            .submit_sprite(SpriteDrawCommand {
                sprite,
                options: DrawOptions {
                    layer,
                    ..DrawOptions::default()
                },
            })
            .unwrap();
    }
    assert_eq!(visible, expected);
    map.set_layer_visible(detail, false).unwrap();
    assert_eq!(map.draw_visible(&mut RenderScene::default()).unwrap(), 5);
    camera.set_position(Vec2::new(2.0, 0.0)).unwrap();
    camera.set_zoom(2.0).unwrap();
    let mut shifted = RenderScene::default();
    shifted.set_camera(camera);
    assert_eq!(map.draw_visible(&mut shifted).unwrap(), 2);
}

#[test]
fn failed_render_does_not_submit_partial_commands() {
    let mut tileset = Tileset::default();
    tileset.register(TileId(1), definition()).unwrap();
    let grid = Grid::new(GridCoord::new(16_777_216, 0), 2, 1, Vec2::ONE).unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let layer = map.add_layer(0).unwrap();
    map.set_tile(layer, GridCoord::new(16_777_216, 0), TileId(1))
        .unwrap();
    map.set_tile(layer, GridCoord::new(16_777_217, 0), TileId(1))
        .unwrap();
    let mut scene = RenderScene::default();
    scene.draw_triangle();
    let original = scene.clone();
    assert!(matches!(
        map.draw_all(&mut scene),
        Err(TilemapError::Grid(GridError::UnrepresentableWorldPosition))
    ));
    assert_eq!(scene, original);
}

#[test]
fn visible_range_matches_exhaustive_sprite_culling_for_fractional_tiles() {
    let mut tileset = Tileset::default();
    let tile = definition();
    tileset.register(TileId(1), tile.clone()).unwrap();
    let grid = Grid::new(GridCoord::new(-15, -10), 30, 20, Vec2::new(0.1, 0.3)).unwrap();
    let mut map = Tilemap::new(grid, tileset);
    let layer = map.add_layer(0).unwrap();
    for y in -10..10 {
        for x in -15..15 {
            map.set_tile(layer, GridCoord::new(x, y), TileId(1))
                .unwrap();
        }
    }
    for position in [
        Vec2::ZERO,
        Vec2::new(-1.0, 0.75),
        Vec2::new(2.0, -2.0),
        Vec2::splat(100.0),
    ] {
        let mut camera = Camera2d::new([2, 3]).unwrap();
        camera.set_zoom(3.0).unwrap();
        camera.set_position(position).unwrap();
        let mut expected = RenderScene::default();
        expected.set_camera(camera.clone());
        let mut count = 0;
        for y in -10..10 {
            for x in -15..15 {
                let mut sprite = Sprite::new(tile.texture.clone());
                sprite.region = tile.region;
                sprite.position = map
                    .grid()
                    .grid_to_world(GridCoord::new(x, y))
                    .unwrap()
                    .to_array();
                sprite.size = map.grid().tile_size().to_array();
                sprite.origin = [0.0, 0.0];
                if crate::graphics::sprite_visible(&sprite, &camera) {
                    expected.draw_sprite(sprite).unwrap();
                    count += 1;
                }
            }
        }
        let mut actual = RenderScene::default();
        actual.set_camera(camera);
        assert_eq!(map.draw_visible(&mut actual).unwrap(), count);
        assert_eq!(actual, expected);
    }
}
