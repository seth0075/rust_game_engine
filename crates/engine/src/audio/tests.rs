use super::*;
use crate::{
    Grid, GridCoord, Texture, TextureFilter, TextureRegion, TileDefinition, TileId, TileProperties,
    Tilemap, Tileset, Vec2, World,
};

#[test]
fn rejects_invalid_audio_data() {
    assert!(Sound::from_bytes(vec![1, 2, 3]).is_err());
}

#[test]
fn footsteps_follow_tile_metadata_and_clear_on_empty_tiles() {
    let grid = Grid::new(GridCoord::new(0, 0), 2, 1, Vec2::ONE).unwrap();
    let mut tiles = Tileset::default();
    let mut properties = TileProperties::default();
    properties
        .metadata
        .insert("footstep".into(), "stone".into());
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
                properties,
            },
        )
        .unwrap();
    let mut map = Tilemap::new(grid, tiles);
    let layer = map.add_layer(0).unwrap();
    map.set_tile(layer, GridCoord::new(0, 0), TileId(1))
        .unwrap();
    assert_eq!(
        terrain_footstep(&map, layer, Vec2::new(0.5, 0.5)).unwrap(),
        Some("stone")
    );
    let mut world = World::new();
    let entity = world.spawn().unwrap();
    update_footstep_surface(&mut world, &map, layer, entity).unwrap();
    assert_eq!(world.get::<FootstepSurface>(entity).unwrap().0, "stone");
    map.set_tile(layer, GridCoord::new(1, 0), TileId(1))
        .unwrap();
    map.remove_tile(layer, GridCoord::new(0, 0)).unwrap();
    update_footstep_surface(&mut world, &map, layer, entity).unwrap();
    assert!(world.get::<FootstepSurface>(entity).is_none());
}
