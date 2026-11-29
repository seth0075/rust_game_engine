use super::*;
use crate::{
    Texture, TextureFilter, TextureRegion, TileDefinition, TileProperties, sprite::TextureData,
};
use std::sync::Arc;

fn map() -> ChunkedTilemap {
    let texture = Texture {
        data: Arc::new(TextureData {
            size: [3, 1],
            pixels: vec![255; 12],
        }),
    };
    let mut tileset = Tileset::default();
    for id in 1..=3 {
        tileset
            .register(
                TileId(id),
                TileDefinition {
                    texture: texture.clone(),
                    region: TextureRegion {
                        x: id - 1,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    filter: TextureFilter::Nearest,
                    properties: TileProperties::default(),
                },
            )
            .unwrap();
    }
    let mut map = ChunkedTilemap::new(Vec2::ONE, None, tileset).unwrap();
    map.add_layer(0);
    map
}

#[test]
fn sparse_edits_track_negative_and_cross_chunk_changes() {
    let mut map = map();
    let mut variants = [TileId(1); 256];
    variants[1] = TileId(2);
    variants[16] = TileId(3);
    map.set_autotile_rule(TileId(1), variants).unwrap();
    map.paint_autotile(0, GridCoord::new(15, -1), TileId(1))
        .unwrap();
    map.take_modified_chunks();
    map.paint_autotile(0, GridCoord::new(16, -1), TileId(1))
        .unwrap();
    let dirty = map.take_modified_chunks();
    assert!(dirty.contains(&(0, ChunkCoord { x: 0, y: -1 })));
    assert!(dirty.contains(&(0, ChunkCoord { x: 1, y: -1 })));
    assert_eq!(
        map.displayed_id(
            0,
            GridCoord::new(15, -1),
            map.tile(0, GridCoord::new(15, -1)).unwrap().unwrap()
        ),
        TileId(2)
    );
    assert_eq!(
        map.displayed_id(
            0,
            GridCoord::new(16, -1),
            map.tile(0, GridCoord::new(16, -1)).unwrap().unwrap()
        ),
        TileId(3)
    );
    let mut scene = RenderScene::default();
    assert_eq!(map.draw_visible(&mut scene, Duration::ZERO).unwrap(), 2);
    let ptr = map.layers[0].chunks[&ChunkCoord { x: 0, y: -1 }]
        .cached
        .as_ptr();
    map.draw_visible(&mut RenderScene::default(), Duration::ZERO)
        .unwrap();
    assert_eq!(
        ptr,
        map.layers[0].chunks[&ChunkCoord { x: 0, y: -1 }]
            .cached
            .as_ptr()
    );
    map.set_tile(0, GridCoord::new(16, -1), None).unwrap();
    assert_eq!(
        map.displayed_id(
            0,
            GridCoord::new(15, -1),
            map.tile(0, GridCoord::new(15, -1)).unwrap().unwrap()
        ),
        TileId(1)
    );
    assert_eq!(map.tile(0, GridCoord::new(16, -1)).unwrap(), None);
}

#[test]
fn animations_loop_on_supplied_simulation_time() {
    let mut map = map();
    map.set_tile(0, GridCoord::new(0, 0), Some(ChunkTile::new(TileId(1))))
        .unwrap();
    map.set_animation(
        TileId(1),
        vec![
            TileFrame {
                tile: TileId(1),
                duration: Duration::from_millis(100),
            },
            TileFrame {
                tile: TileId(2),
                duration: Duration::from_millis(200),
            },
        ],
    )
    .unwrap();
    let mut first = RenderScene::default();
    map.draw_visible(&mut first, Duration::from_millis(99))
        .unwrap();
    let mut second = RenderScene::default();
    map.draw_visible(&mut second, Duration::from_millis(100))
        .unwrap();
    let mut looped = RenderScene::default();
    map.draw_visible(&mut looped, Duration::from_millis(300))
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(first, looped);
    assert!(matches!(
        map.set_animation(TileId(1), vec![]),
        Err(ChunkMapError::InvalidAnimation)
    ));
}

#[test]
fn autotiling_uses_each_of_the_eight_neighbor_bits() {
    let directions = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];
    for (bit, (x, y)) in directions.into_iter().enumerate() {
        let mut map = map();
        let mut variants = [TileId(1); 256];
        variants[1 << bit] = TileId(2);
        map.set_autotile_rule(TileId(1), variants).unwrap();
        map.paint_autotile(0, GridCoord::new(0, 0), TileId(1))
            .unwrap();
        map.paint_autotile(0, GridCoord::new(x, y), TileId(1))
            .unwrap();
        let cell = map.tile(0, GridCoord::new(0, 0)).unwrap().unwrap();
        assert_eq!(map.displayed_id(0, GridCoord::new(0, 0), cell), TileId(2));
    }
}

#[test]
fn bounded_maps_validate_rules_and_hide_layers() {
    let mut map = map();
    map.bounds = Some(Grid::new(GridCoord::new(-1, -1), 2, 2, Vec2::ONE).unwrap());
    assert!(
        map.set_tile(0, GridCoord::new(1, 0), Some(ChunkTile::new(TileId(1))))
            .is_err()
    );
    assert!(
        map.paint_autotile(0, GridCoord::new(0, 0), TileId(1))
            .is_err()
    );
    let mut invalid = [TileId(1); 256];
    invalid[3] = TileId(99);
    assert!(map.set_autotile_rule(TileId(1), invalid).is_err());
    map.set_tile(0, GridCoord::new(0, 0), Some(ChunkTile::new(TileId(1))))
        .unwrap();
    map.set_layer_visible(0, false).unwrap();
    assert_eq!(
        map.draw_visible(&mut RenderScene::default(), Duration::ZERO)
            .unwrap(),
        0
    );
    map.set_layer_visible(0, true).unwrap();
    assert_eq!(
        map.draw_visible(&mut RenderScene::default(), Duration::ZERO)
            .unwrap(),
        1
    );
}

#[test]
fn culling_accounts_for_animated_frame_visual_overhang() {
    let mut map = map();
    map.set_tile(0, GridCoord::new(100, 0), Some(ChunkTile::new(TileId(1))))
        .unwrap();
    map.set_tile(0, GridCoord::new(1000, 0), Some(ChunkTile::new(TileId(1))))
        .unwrap();
    map.set_tile_visual(TileId(2), Vec2::ONE, Vec2::new(-100.0, 0.0))
        .unwrap();
    map.set_animation(
        TileId(1),
        vec![
            TileFrame {
                tile: TileId(1),
                duration: Duration::from_millis(100),
            },
            TileFrame {
                tile: TileId(2),
                duration: Duration::from_millis(100),
            },
        ],
    )
    .unwrap();
    let mut scene = RenderScene::default();
    scene.set_camera(crate::Camera2d::new([2, 2]).unwrap());
    assert_eq!(map.draw_visible(&mut scene, Duration::ZERO).unwrap(), 0);
    assert_eq!(
        map.draw_visible(&mut scene, Duration::from_millis(100))
            .unwrap(),
        1
    );
    assert!(map.layers[0].chunks[&ChunkCoord { x: 62, y: 0 }].rebuild);
}
