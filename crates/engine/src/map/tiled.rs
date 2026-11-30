use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;

use super::{
    LoadedMap, MapLayer, MapLayerKind, MapLoadError, MapObject, MapObjectShape, MapProperties,
    MapProperty, finite_vec, invalid, parent, read_json, unsupported, value_to_toml,
};
use crate::assets::SourceFiles;
use crate::{
    ChunkTile, ChunkedTilemap, Grid, GridCoord, Texture, TextureFilter, TextureRegion,
    TileCollision, TileDefinition, TileFrame, TileId, TileProperties, Tileset, Vec2,
};

const FLAGS: u32 = 0xf000_0000;

#[derive(Deserialize)]
struct Map {
    orientation: String,
    #[serde(default = "default_render_order")]
    renderorder: String,
    #[serde(default)]
    infinite: bool,
    width: u32,
    height: u32,
    tilewidth: u32,
    tileheight: u32,
    tilesets: Vec<TilesetRef>,
    layers: Vec<Layer>,
    #[serde(default)]
    properties: Vec<Property>,
    #[serde(default)]
    staggeraxis: Option<String>,
}

#[derive(Deserialize)]
struct TilesetRef {
    firstgid: u32,
    source: Option<PathBuf>,
    #[serde(flatten)]
    data: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct TilesetFile {
    tilewidth: u32,
    tileheight: u32,
    #[serde(default)]
    tilecount: u32,
    #[serde(default)]
    columns: u32,
    #[serde(default)]
    margin: u32,
    #[serde(default)]
    spacing: u32,
    image: Option<PathBuf>,
    #[serde(default)]
    tiles: Vec<Tile>,
    #[serde(default)]
    tileoffset: Offset,
    #[serde(default)]
    transparentcolor: Option<String>,
    tilerendersize: Option<String>,
    fillmode: Option<String>,
}

#[derive(Default, Deserialize)]
struct Offset {
    x: i32,
    y: i32,
}

#[derive(Deserialize)]
struct Tile {
    id: u32,
    image: Option<PathBuf>,
    #[serde(default)]
    properties: Vec<Property>,
    #[serde(default)]
    animation: Vec<Frame>,
    objectgroup: Option<Value>,
}

#[derive(Deserialize)]
struct Frame {
    tileid: u32,
    duration: u64,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    value: Value,
    #[serde(default, rename = "propertytype")]
    property_type: Option<String>,
}

#[derive(Deserialize)]
struct Layer {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default = "one")]
    opacity: f32,
    #[serde(default)]
    offsetx: f64,
    #[serde(default)]
    offsety: f64,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    data: Option<Value>,
    encoding: Option<String>,
    compression: Option<String>,
    #[serde(default)]
    chunks: Vec<Chunk>,
    #[serde(default)]
    layers: Vec<Layer>,
    #[serde(default)]
    objects: Vec<Object>,
    #[serde(default)]
    properties: Vec<Property>,
    tintcolor: Option<String>,
    parallaxx: Option<f32>,
    parallaxy: Option<f32>,
    blendmode: Option<String>,
}

#[derive(Deserialize)]
struct Chunk {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    data: Value,
}

#[derive(Deserialize)]
struct Object {
    id: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    class: String,
    #[serde(default, rename = "type")]
    old_type: String,
    x: f64,
    y: f64,
    #[serde(default)]
    width: f64,
    #[serde(default)]
    height: f64,
    #[serde(default)]
    rotation: f64,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default)]
    ellipse: bool,
    #[serde(default)]
    point: bool,
    polygon: Option<Vec<Point>>,
    polyline: Option<Vec<Point>>,
    gid: Option<u32>,
    text: Option<Value>,
    template: Option<PathBuf>,
    #[serde(default)]
    properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}
fn default_render_order() -> String {
    "right-down".into()
}

fn properties(items: Vec<Property>, path: &Path) -> Result<MapProperties, MapLoadError> {
    let mut result = BTreeMap::new();
    for property in items {
        if result
            .insert(
                property.name.clone(),
                MapProperty {
                    kind: property.kind,
                    property_type: property.property_type,
                    value: property.value,
                },
            )
            .is_some()
        {
            return Err(invalid(
                path,
                format!("duplicate property {:?}", property.name),
            ));
        }
    }
    Ok(result)
}

fn texture(
    path: PathBuf,
    cache: &mut BTreeMap<PathBuf, Texture>,
    sources: &mut dyn SourceFiles,
) -> Result<Texture, MapLoadError> {
    if let Some(texture) = cache.get(&path) {
        return Ok(texture.clone());
    }
    let texture = sources.texture(&path)?;
    cache.insert(path, texture.clone());
    Ok(texture)
}

fn gid(first: u32, local: u32, path: &Path) -> Result<TileId, MapLoadError> {
    let id = first
        .checked_add(local)
        .filter(|id| *id != 0 && *id & FLAGS == 0)
        .ok_or_else(|| invalid(path, "tileset GID is out of range"))?;
    Ok(TileId(id))
}

pub(super) fn load(path: &Path, sources: &mut dyn SourceFiles) -> Result<LoadedMap, MapLoadError> {
    let map: Map = read_json(path)?;
    if map.orientation != "orthogonal" || map.staggeraxis.is_some() {
        return Err(unsupported(
            path,
            "only orthogonal Tiled maps are supported",
        ));
    }
    if map.renderorder != "right-down" {
        return Err(unsupported(
            path,
            format!("render order {}", map.renderorder),
        ));
    }
    let tile_size = Vec2::new(map.tilewidth as f32, map.tileheight as f32);
    let bounds = if map.infinite {
        None
    } else {
        Some(Grid::new(
            GridCoord::new(0, 0),
            map.width,
            map.height,
            tile_size,
        )?)
    };
    let mut registry = Tileset::default();
    let mut cache = BTreeMap::new();
    let mut visuals = Vec::new();
    let mut animations = Vec::new();
    let mut references = map.tilesets.into_iter().peekable();
    if references
        .peek()
        .is_some_and(|reference| reference.firstgid != 1)
    {
        return Err(invalid(path, "first tileset must start at GID 1"));
    }
    while let Some(reference) = references.next() {
        let next_gid = references.peek().map(|next| next.firstgid);
        if next_gid.is_some_and(|next| next <= reference.firstgid) {
            return Err(invalid(
                path,
                "tileset firstgid values must be strictly increasing",
            ));
        }
        let (file, source): (TilesetFile, PathBuf) = if let Some(source) = reference.source {
            let source = parent(path).join(source);
            if source
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tsx"))
            {
                return Err(unsupported(
                    &source,
                    "XML tilesets; export the tileset as JSON",
                ));
            }
            sources.note_file(&source);
            (read_json(&source)?, source)
        } else {
            (
                serde_json::from_value(Value::Object(reference.data.into_iter().collect()))
                    .map_err(|source| MapLoadError::Json {
                        path: path.to_owned(),
                        source,
                    })?,
                path.to_owned(),
            )
        };
        if reference.firstgid == 0 || file.tilewidth == 0 || file.tileheight == 0 {
            return Err(invalid(
                &source,
                "tileset firstgid and tile dimensions must be nonzero",
            ));
        }
        if file.transparentcolor.is_some() {
            return Err(unsupported(&source, "tileset transparent color"));
        }
        if file
            .tilerendersize
            .as_deref()
            .is_some_and(|size| size != "tile")
            || file
                .fillmode
                .as_deref()
                .is_some_and(|mode| mode != "stretch")
        {
            return Err(unsupported(
                &source,
                "tileset grid render size or fill mode",
            ));
        }
        let offset = Vec2::new(file.tileoffset.x as f32, -(file.tileoffset.y as f32));
        let mut per_tile = BTreeMap::new();
        for tile in file.tiles {
            if per_tile.insert(tile.id, tile).is_some() {
                return Err(invalid(&source, "duplicate tileset local ID"));
            }
        }
        let ids: Vec<u32> = if file.image.is_some() {
            if file.columns == 0 || file.tilecount == 0 {
                return Err(invalid(
                    &source,
                    "atlas tilecount and columns must be nonzero",
                ));
            }
            if per_tile.keys().any(|id| *id >= file.tilecount) {
                return Err(invalid(&source, "tile ID exceeds tileset tilecount"));
            }
            (0..file.tilecount).collect()
        } else {
            per_tile.keys().copied().collect()
        };
        let atlas = file
            .image
            .map(|image| texture(parent(&source).join(image), &mut cache, &mut *sources))
            .transpose()?;
        for local in ids {
            let id = gid(reference.firstgid, local, &source)?;
            if next_gid.is_some_and(|next| id.0 >= next) {
                return Err(invalid(&source, "tileset overlaps the next firstgid"));
            }
            let tile = per_tile.get(&local);
            if tile.is_some_and(|tile| tile.objectgroup.is_some()) {
                return Err(unsupported(&source, "tile collision object groups"));
            }
            let (image, region) = if let Some(atlas) = &atlas {
                if tile.is_some_and(|tile| tile.image.is_some()) {
                    return Err(unsupported(&source, "per-tile image in atlas tileset"));
                }
                let x = u64::from(file.margin)
                    + u64::from(local % file.columns)
                        * (u64::from(file.tilewidth) + u64::from(file.spacing));
                let y = u64::from(file.margin)
                    + u64::from(local / file.columns)
                        * (u64::from(file.tileheight) + u64::from(file.spacing));
                (
                    atlas.clone(),
                    TextureRegion {
                        x: u32::try_from(x).map_err(|_| invalid(&source, "atlas X overflow"))?,
                        y: u32::try_from(y).map_err(|_| invalid(&source, "atlas Y overflow"))?,
                        width: file.tilewidth,
                        height: file.tileheight,
                    },
                )
            } else {
                let image = tile.and_then(|tile| tile.image.as_ref()).ok_or_else(|| {
                    invalid(&source, format!("collection tile {local} has no image"))
                })?;
                let texture = texture(parent(&source).join(image), &mut cache, &mut *sources)?;
                let [width, height] = texture.size();
                (
                    texture,
                    TextureRegion {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    },
                )
            };
            let mut metadata = BTreeMap::new();
            let mut collision = TileCollision::None;
            if let Some(tile) = tile {
                let mut names = BTreeSet::new();
                for property in &tile.properties {
                    if !names.insert(&property.name) {
                        return Err(invalid(&source, "duplicate tile property"));
                    }
                    if property.name == "solid" {
                        collision = if property.value.as_bool().ok_or_else(|| {
                            invalid(&source, "solid tile property must be boolean")
                        })? {
                            TileCollision::Solid
                        } else {
                            TileCollision::None
                        };
                    }
                    metadata.insert(
                        property.name.clone(),
                        value_to_toml(&property.value, &source)?,
                    );
                }
                if !tile.animation.is_empty() {
                    let frames = tile
                        .animation
                        .iter()
                        .map(|frame| {
                            Ok(TileFrame {
                                tile: gid(reference.firstgid, frame.tileid, &source)?,
                                duration: Duration::from_millis(frame.duration),
                            })
                        })
                        .collect::<Result<Vec<_>, MapLoadError>>()?;
                    animations.push((id, frames));
                }
            }
            let visual_size = Vec2::new(region.width as f32, region.height as f32);
            registry.register(
                id,
                TileDefinition {
                    texture: image,
                    region,
                    filter: TextureFilter::Nearest,
                    properties: TileProperties {
                        collision,
                        metadata,
                    },
                },
            )?;
            if visual_size != tile_size || offset != Vec2::ZERO {
                visuals.push((id, visual_size, offset));
            }
        }
    }
    let mut tiles = ChunkedTilemap::new(tile_size, bounds, registry)?;
    for (id, size, offset) in visuals {
        tiles.set_tile_visual(id, size, offset)?;
    }
    for (id, frames) in animations {
        tiles.set_animation(id, frames)?;
    }
    let mut order = 0i32;
    let layers = import_layers(
        map.layers,
        &mut tiles,
        path,
        map.infinite,
        map.height,
        Vec2::ZERO,
        1.0,
        true,
        &mut order,
    )?;
    Ok(LoadedMap {
        tiles,
        layers,
        properties: properties(map.properties, path)?,
    })
}

fn decode(
    data: Value,
    encoding: Option<&str>,
    compression: Option<&str>,
    count: usize,
    path: &Path,
) -> Result<Vec<u32>, MapLoadError> {
    let expected = count
        .checked_mul(4)
        .ok_or_else(|| invalid(path, "layer size overflow"))?;
    if let Value::Array(values) = data {
        if encoding.is_some_and(|encoding| encoding != "csv") || compression.is_some() {
            return Err(invalid(
                path,
                "array layer data cannot specify base64 encoding or compression",
            ));
        }
        if values.len() != count {
            return Err(invalid(
                path,
                "tile data length does not match layer dimensions",
            ));
        }
        return values
            .into_iter()
            .map(|value| {
                value
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| invalid(path, "tile GID must be a u32"))
            })
            .collect();
    }
    if encoding != Some("base64") {
        return Err(unsupported(
            path,
            "tile data encoding (expected array or base64)",
        ));
    }
    let encoded = data
        .as_str()
        .ok_or_else(|| invalid(path, "base64 tile data must be a string"))?;
    let encoded: String = encoded
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| invalid(path, format!("invalid base64: {error}")))?;
    let mut decoded = Vec::new();
    let limit = u64::try_from(expected)
        .map_err(|_| invalid(path, "layer size exceeds platform limits"))?
        .checked_add(1)
        .ok_or_else(|| invalid(path, "layer size overflow"))?;
    // Limit decompression to one byte more than expected so malformed files
    // cannot expand indefinitely before the length is checked.
    match compression {
        None | Some("") => decoded = bytes,
        Some("zlib") => {
            flate2::read::ZlibDecoder::new(bytes.as_slice())
                .take(limit)
                .read_to_end(&mut decoded)
                .map_err(|e| invalid(path, format!("invalid zlib data: {e}")))?;
        }
        Some("gzip") => {
            flate2::read::GzDecoder::new(bytes.as_slice())
                .take(limit)
                .read_to_end(&mut decoded)
                .map_err(|e| invalid(path, format!("invalid gzip data: {e}")))?;
        }
        Some("zstd") => {
            zstd::stream::read::Decoder::new(bytes.as_slice())
                .map_err(|e| invalid(path, format!("invalid zstd data: {e}")))?
                .take(limit)
                .read_to_end(&mut decoded)
                .map_err(|e| invalid(path, format!("invalid zstd data: {e}")))?;
        }
        Some(other) => return Err(unsupported(path, format!("tile compression {other}"))),
    }
    if decoded.len() != expected {
        return Err(invalid(
            path,
            "decoded tile data length does not match layer dimensions",
        ));
    }
    Ok(decoded
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect())
}

#[allow(clippy::too_many_arguments)]
fn place_data(
    tiles: &mut ChunkedTilemap,
    layer: usize,
    path: &Path,
    data: Value,
    encoding: Option<&str>,
    compression: Option<&str>,
    x: i64,
    y: i64,
    width: u32,
    height: u32,
    infinite: bool,
    map_height: u32,
) -> Result<(), MapLoadError> {
    if width == 0 || height == 0 {
        return Err(invalid(path, "tile layer dimensions must be nonzero"));
    }
    if let Some(bounds) = tiles.bounds() {
        let min_y = i64::from(map_height) - y - i64::from(height);
        let max_x = x + i64::from(width) - 1;
        let max_y = i64::from(map_height) - y - 1;
        let [map_width, map_height] = bounds.dimensions();
        if x < 0 || min_y < 0 || max_x >= i64::from(map_width) || max_y >= i64::from(map_height) {
            return Err(invalid(path, "tile layer extends outside map bounds"));
        }
    }
    let count = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| invalid(path, "tile layer is too large"))?;
    let values = decode(data, encoding, compression, count, path)?;
    for (index, raw) in values.into_iter().enumerate() {
        let id = raw & !FLAGS;
        if id == 0 {
            continue;
        }
        let tx = x + (index as i64 % i64::from(width));
        let ty = y + (index as i64 / i64::from(width));
        let world_y = if infinite {
            -ty - 1
        } else {
            i64::from(map_height) - ty - 1
        };
        let coord = GridCoord::new(
            i32::try_from(tx).map_err(|_| invalid(path, "tile X coordinate overflow"))?,
            i32::try_from(world_y).map_err(|_| invalid(path, "tile Y coordinate overflow"))?,
        );
        if tiles.tile(layer, coord)?.is_some() {
            return Err(invalid(path, "overlapping tile chunks"));
        }
        let mut tile = ChunkTile::new(TileId(id));
        tile.flip_x = raw & 0x8000_0000 != 0;
        tile.flip_y = raw & 0x4000_0000 != 0;
        tile.flip_diagonal = raw & 0x2000_0000 != 0;
        tiles.set_tile(layer, coord, Some(tile))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn import_layers(
    layers: Vec<Layer>,
    tiles: &mut ChunkedTilemap,
    path: &Path,
    infinite: bool,
    map_height: u32,
    parent_offset: Vec2,
    parent_opacity: f32,
    parent_visible: bool,
    order: &mut i32,
) -> Result<Vec<MapLayer>, MapLoadError> {
    let mut result = Vec::new();
    for layer in layers {
        if layer.tintcolor.is_some()
            || layer.parallaxx.is_some_and(|x| x != 1.0)
            || layer.parallaxy.is_some_and(|y| y != 1.0)
            || layer
                .blendmode
                .as_deref()
                .is_some_and(|mode| mode != "normal")
        {
            return Err(unsupported(
                path,
                format!("tint, parallax, or blend mode in layer {:?}", layer.name),
            ));
        }
        if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) {
            return Err(invalid(path, "layer opacity must be between zero and one"));
        }
        let visible = parent_visible && layer.visible;
        let opacity = parent_opacity * layer.opacity;
        let mut offset = parent_offset + finite_vec(layer.offsetx, -layer.offsety, path)?;
        if layer.kind != "tilelayer" {
            offset += Vec2::new(
                layer.x as f32 * tiles.tile_size().x,
                -(layer.y as f32) * tiles.tile_size().y,
            );
        }
        if !offset.is_finite() {
            return Err(invalid(path, "layer offset exceeds finite f32 range"));
        }
        let props = properties(layer.properties, path)?;
        let kind = match layer.kind.as_str() {
            "group" => MapLayerKind::Group(import_layers(
                layer.layers,
                tiles,
                path,
                infinite,
                map_height,
                offset,
                opacity,
                visible,
                order,
            )?),
            "tilelayer" => {
                let index = tiles.add_layer(*order);
                *order = order
                    .checked_add(1)
                    .ok_or_else(|| invalid(path, "too many layers"))?;
                tiles.set_layer_visible(index, visible)?;
                tiles.set_layer_style(index, offset, opacity)?;
                if let Some(data) = layer.data {
                    if !layer.chunks.is_empty() {
                        return Err(invalid(path, "tile layer contains both data and chunks"));
                    }
                    place_data(
                        tiles,
                        index,
                        path,
                        data,
                        layer.encoding.as_deref(),
                        layer.compression.as_deref(),
                        i64::from(layer.x),
                        i64::from(layer.y),
                        layer.width,
                        layer.height,
                        infinite,
                        map_height,
                    )?;
                } else {
                    if !infinite && layer.chunks.is_empty() {
                        return Err(invalid(path, "finite tile layer has no data"));
                    }
                    for chunk in layer.chunks {
                        let left = i64::from(layer.x) + i64::from(chunk.x);
                        let top = i64::from(layer.y) + i64::from(chunk.y);
                        place_data(
                            tiles,
                            index,
                            path,
                            chunk.data,
                            layer.encoding.as_deref(),
                            layer.compression.as_deref(),
                            left,
                            top,
                            chunk.width,
                            chunk.height,
                            infinite,
                            map_height,
                        )?;
                    }
                }
                MapLayerKind::Tiles(index)
            }
            "objectgroup" => {
                let mut objects = Vec::new();
                for object in layer.objects {
                    if object.gid.is_some() || object.text.is_some() || object.template.is_some() {
                        return Err(unsupported(
                            path,
                            format!("tile, text, or template object {}", object.id),
                        ));
                    }
                    let anchor_y = if infinite {
                        -object.y
                    } else {
                        f64::from(map_height) * f64::from(tiles.tile_size().y) - object.y
                    };
                    let position = finite_vec(object.x, anchor_y, path)? + offset;
                    let size = finite_vec(object.width, object.height, path)?;
                    let rotation = -(object.rotation.to_radians() as f32);
                    if size.min_element() < 0.0 || !position.is_finite() || !rotation.is_finite() {
                        return Err(invalid(path, "invalid object geometry"));
                    }
                    let convert = |points: Vec<Point>| {
                        points
                            .into_iter()
                            .map(|p| finite_vec(p.x, -p.y, path))
                            .collect::<Result<Vec<_>, _>>()
                    };
                    let shape = if let Some(points) = object.polygon {
                        MapObjectShape::Polygon(convert(points)?)
                    } else if let Some(points) = object.polyline {
                        MapObjectShape::Polyline(convert(points)?)
                    } else if object.ellipse {
                        MapObjectShape::Ellipse
                    } else if object.point {
                        MapObjectShape::Point
                    } else {
                        MapObjectShape::Rectangle
                    };
                    objects.push(MapObject {
                        id: object.id,
                        name: object.name,
                        class: if object.class.is_empty() {
                            object.old_type
                        } else {
                            object.class
                        },
                        position,
                        size,
                        rotation,
                        visible: visible && object.visible,
                        shape,
                        properties: properties(object.properties, path)?,
                    });
                }
                MapLayerKind::Objects(objects)
            }
            other => return Err(unsupported(path, format!("layer type {other}"))),
        };
        result.push(MapLayer {
            name: layer.name,
            visible,
            offset,
            opacity,
            properties: props,
            kind,
        });
    }
    Ok(result)
}
