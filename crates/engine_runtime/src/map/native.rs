use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::{
    LoadedMap, MapLayer, MapLayerKind, MapLoadError, MapObject, MapObjectShape, invalid,
    native_properties, parent, read_json, value_to_toml,
};
use crate::assets::SourceFiles;
use crate::{
    ChunkTile, ChunkedTilemap, Grid, GridCoord, Texture, TextureFilter, TextureRegion,
    TileCollision, TileDefinition, TileId, TileProperties, Tileset, Vec2,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    tile_size: [f32; 2],
    bounds: Option<Bounds>,
    tiles: Vec<Tile>,
    layers: Vec<Layer>,
    #[serde(default)]
    properties: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    min: [i32; 2],
    size: [u32; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tile {
    id: u32,
    image: PathBuf,
    region: TextureRegion,
    #[serde(default)]
    solid: bool,
    #[serde(default)]
    properties: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Layer {
    Tiles {
        name: String,
        #[serde(default = "yes")]
        visible: bool,
        #[serde(default)]
        properties: BTreeMap<String, Value>,
        cells: Vec<Cell>,
    },
    Objects {
        name: String,
        #[serde(default = "yes")]
        visible: bool,
        #[serde(default)]
        properties: BTreeMap<String, Value>,
        objects: Vec<Object>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    x: i32,
    y: i32,
    tile: u32,
    #[serde(default)]
    flip_x: bool,
    #[serde(default)]
    flip_y: bool,
    #[serde(default)]
    flip_diagonal: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    id: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    class: String,
    position: [f32; 2],
    #[serde(default)]
    size: [f32; 2],
    #[serde(default)]
    rotation: f32,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default)]
    shape: Shape,
    #[serde(default)]
    points: Vec<[f32; 2]>,
    #[serde(default)]
    properties: BTreeMap<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    #[default]
    Rectangle,
    Ellipse,
    Point,
    Polygon,
    Polyline,
}

fn yes() -> bool {
    true
}

pub(super) fn load(path: &Path, sources: &mut dyn SourceFiles) -> Result<LoadedMap, MapLoadError> {
    let file: File = read_json(path)?;
    if file.version != 1 {
        return Err(invalid(
            path,
            format!("unsupported native map version {}", file.version),
        ));
    }
    let size = Vec2::from_array(file.tile_size);
    let bounds = file
        .bounds
        .map(|b| {
            Grid::new(
                GridCoord::new(b.min[0], b.min[1]),
                b.size[0],
                b.size[1],
                size,
            )
        })
        .transpose()?;
    let mut textures = BTreeMap::<PathBuf, Texture>::new();
    let mut tileset = Tileset::default();
    for tile in file.tiles {
        let image = parent(path).join(tile.image);
        let texture = if let Some(texture) = textures.get(&image) {
            texture.clone()
        } else {
            let texture = sources.texture(&image)?;
            textures.insert(image, texture.clone());
            texture
        };
        let metadata = tile
            .properties
            .iter()
            .map(|(name, value)| Ok((name.clone(), value_to_toml(value, path)?)))
            .collect::<Result<_, MapLoadError>>()?;
        tileset.register(
            TileId(tile.id),
            TileDefinition {
                texture,
                region: tile.region,
                filter: TextureFilter::Nearest,
                properties: TileProperties {
                    collision: if tile.solid {
                        TileCollision::Solid
                    } else {
                        TileCollision::None
                    },
                    metadata,
                },
            },
        )?;
    }
    let mut tiles = ChunkedTilemap::new(size, bounds, tileset)?;
    let mut layers = Vec::new();
    for layer in file.layers {
        match layer {
            Layer::Tiles {
                name,
                visible,
                properties,
                cells,
            } => {
                let index = tiles.add_layer(
                    i32::try_from(layers.len()).map_err(|_| invalid(path, "too many layers"))?,
                );
                tiles.set_layer_visible(index, visible)?;
                let mut seen = BTreeSet::new();
                for cell in cells {
                    if !seen.insert((cell.x, cell.y)) {
                        return Err(invalid(
                            path,
                            format!("duplicate cell {},{}", cell.x, cell.y),
                        ));
                    }
                    let mut tile = ChunkTile::new(TileId(cell.tile));
                    tile.flip_x = cell.flip_x;
                    tile.flip_y = cell.flip_y;
                    tile.flip_diagonal = cell.flip_diagonal;
                    tiles.set_tile(index, GridCoord::new(cell.x, cell.y), Some(tile))?;
                }
                layers.push(MapLayer {
                    name,
                    visible,
                    offset: Vec2::ZERO,
                    opacity: 1.0,
                    properties: native_properties(properties),
                    kind: MapLayerKind::Tiles(index),
                });
            }
            Layer::Objects {
                name,
                visible,
                properties,
                objects,
            } => {
                let objects = objects
                    .into_iter()
                    .map(|object| {
                        let position = Vec2::from_array(object.position);
                        let size = Vec2::from_array(object.size);
                        let points = object
                            .points
                            .into_iter()
                            .map(Vec2::from_array)
                            .collect::<Vec<_>>();
                        if !position.is_finite()
                            || !size.is_finite()
                            || size.min_element() < 0.0
                            || !object.rotation.is_finite()
                            || points.iter().any(|point| !point.is_finite())
                        {
                            return Err(invalid(path, "invalid object geometry"));
                        }
                        let shape = match object.shape {
                            Shape::Rectangle => MapObjectShape::Rectangle,
                            Shape::Ellipse => MapObjectShape::Ellipse,
                            Shape::Point => MapObjectShape::Point,
                            Shape::Polygon => MapObjectShape::Polygon(points),
                            Shape::Polyline => MapObjectShape::Polyline(points),
                        };
                        Ok(MapObject {
                            id: object.id,
                            name: object.name,
                            class: object.class,
                            position,
                            size,
                            rotation: object.rotation,
                            visible: visible && object.visible,
                            shape,
                            properties: native_properties(object.properties),
                        })
                    })
                    .collect::<Result<Vec<_>, MapLoadError>>()?;
                layers.push(MapLayer {
                    name,
                    visible,
                    offset: Vec2::ZERO,
                    opacity: 1.0,
                    properties: native_properties(properties),
                    kind: MapLayerKind::Objects(objects),
                });
            }
        }
    }
    Ok(LoadedMap {
        tiles,
        layers,
        properties: native_properties(file.properties),
    })
}
