use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::assets::{DirectSources, SourceFiles};
use crate::{ChunkMapError, ChunkedTilemap, GridError, SpriteError, TilemapError, Vec2};

mod native;
mod tiled;

/// A custom map property and its source-format type.
#[derive(Debug, Clone, PartialEq)]
pub struct MapProperty {
    /// Property type, such as `string`, `int`, `float`, `bool`, or a Tiled type.
    pub kind: String,
    /// Optional Tiled enum or class type name.
    pub property_type: Option<String>,
    /// Property value, including nested arrays or objects.
    pub value: Value,
}

/// Named custom map, layer, or object properties.
pub type MapProperties = BTreeMap<String, MapProperty>;

/// Imported object geometry, in world coordinates relative to the object anchor.
#[derive(Debug, Clone, PartialEq)]
pub enum MapObjectShape {
    /// A rectangle extends right and down from the anchor before rotation.
    Rectangle,
    /// An ellipse inside the rectangle described by the object's size.
    Ellipse,
    /// A single point.
    Point,
    /// A closed polygon with local points.
    Polygon(Vec<Vec2>),
    /// An open polyline with local points.
    Polyline(Vec<Vec2>),
}

/// Non-tile object imported from a map.
#[derive(Debug, Clone, PartialEq)]
pub struct MapObject {
    /// Editor-provided object ID.
    pub id: u32,
    /// Object name.
    pub name: String,
    /// Object class or type.
    pub class: String,
    /// Anchor in world units; X increases right and Y increases up.
    pub position: Vec2,
    /// Width and height in world units.
    pub size: Vec2,
    /// Counterclockwise rotation in radians about the anchor.
    pub rotation: f32,
    /// Whether the object is visible in the editor.
    pub visible: bool,
    /// Shape and local geometry.
    pub shape: MapObjectShape,
    /// Custom object properties.
    pub properties: MapProperties,
}

/// Imported layer contents.
#[derive(Debug, Clone, PartialEq)]
pub enum MapLayerKind {
    /// Index into [`LoadedMap::tiles`].
    Tiles(usize),
    /// Objects, which are data and are not rendered automatically.
    Objects(Vec<MapObject>),
    /// Nested Tiled group layers.
    Group(Vec<MapLayer>),
}

/// An imported layer, preserving names and properties.
#[derive(Debug, Clone, PartialEq)]
pub struct MapLayer {
    /// Layer name.
    pub name: String,
    /// Initial visibility, including parent groups.
    pub visible: bool,
    /// Effective world offset, including parent groups.
    pub offset: Vec2,
    /// Effective opacity, including parent groups.
    pub opacity: f32,
    /// Custom layer properties.
    pub properties: MapProperties,
    /// Layer contents.
    pub kind: MapLayerKind,
}

/// A loaded map with tile layers, object layers, and custom properties.
#[derive(Debug, Clone)]
pub struct LoadedMap {
    /// Sparse tilemap used for rendering and runtime changes.
    pub tiles: ChunkedTilemap,
    /// Ordered layer hierarchy.
    pub layers: Vec<MapLayer>,
    /// Custom map properties.
    pub properties: MapProperties,
}

/// Errors reading or validating map files.
#[derive(Debug, thiserror::Error)]
pub enum MapLoadError {
    /// A map or tileset file could not be read.
    #[error("failed to read {path:?}: {source}")]
    Read {
        /// Source path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A JSON map or tileset could not be parsed.
    #[error("failed to parse JSON {path:?}: {source}")]
    Json {
        /// Source path.
        path: PathBuf,
        /// JSON parsing error.
        #[source]
        source: serde_json::Error,
    },
    /// File contents are inconsistent or invalid.
    #[error("invalid map {path:?}: {message}")]
    Invalid {
        /// Source path.
        path: PathBuf,
        /// Description of the invalid data.
        message: String,
    },
    /// An editor feature is not supported.
    #[error("unsupported feature in {path:?}: {feature}")]
    Unsupported {
        /// Source path.
        path: PathBuf,
        /// Unsupported feature.
        feature: String,
    },
    /// A texture or atlas region could not be loaded.
    #[error("map image error: {0}")]
    Sprite(#[from] SpriteError),
    /// Grid settings are invalid.
    #[error("map grid error: {0}")]
    Grid(#[from] GridError),
    /// Tile definition or placement failed.
    #[error("map tile error: {0}")]
    Tilemap(#[from] TilemapError),
    /// Chunk or animation setup failed.
    #[error("map chunk error: {0}")]
    Chunk(#[from] ChunkMapError),
}

impl LoadedMap {
    /// Loads the engine's native JSON map format.
    pub fn load_native(path: impl AsRef<Path>) -> Result<Self, MapLoadError> {
        native::load(path.as_ref(), &mut DirectSources)
    }

    /// Loads a Tiled JSON map.
    pub fn load_tiled(path: impl AsRef<Path>) -> Result<Self, MapLoadError> {
        tiled::load(path.as_ref(), &mut DirectSources)
    }

    // The `_with` versions let the asset manager supply shared textures and
    // record which files the map was built from.
    pub(crate) fn load_native_with(
        path: &Path,
        sources: &mut dyn SourceFiles,
    ) -> Result<Self, MapLoadError> {
        native::load(path, sources)
    }

    pub(crate) fn load_tiled_with(
        path: &Path,
        sources: &mut dyn SourceFiles,
    ) -> Result<Self, MapLoadError> {
        tiled::load(path, sources)
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, MapLoadError> {
    let bytes = std::fs::read(path).map_err(|source| MapLoadError::Read {
        path: path.to_owned(),
        source,
    })?;
    serde_json::from_slice(&bytes).map_err(|source| MapLoadError::Json {
        path: path.to_owned(),
        source,
    })
}

fn invalid(path: &Path, message: impl Into<String>) -> MapLoadError {
    MapLoadError::Invalid {
        path: path.to_owned(),
        message: message.into(),
    }
}

fn unsupported(path: &Path, feature: impl Into<String>) -> MapLoadError {
    MapLoadError::Unsupported {
        path: path.to_owned(),
        feature: feature.into(),
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

fn value_to_toml(value: &Value, path: &Path) -> Result<toml::Value, MapLoadError> {
    toml::Value::try_from(value)
        .map_err(|error| invalid(path, format!("invalid tile metadata: {error}")))
}

fn native_properties(values: BTreeMap<String, Value>) -> MapProperties {
    values
        .into_iter()
        .map(|(name, value)| {
            let kind = match &value {
                Value::Null => "null",
                Value::Bool(_) => "bool",
                Value::Number(number) if number.is_i64() || number.is_u64() => "int",
                Value::Number(_) => "float",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => "object",
            };
            (
                name,
                MapProperty {
                    kind: kind.into(),
                    property_type: None,
                    value,
                },
            )
        })
        .collect()
}

fn finite_vec(x: f64, y: f64, path: &Path) -> Result<Vec2, MapLoadError> {
    let result = Vec2::new(x as f32, y as f32);
    if !x.is_finite() || !y.is_finite() || !result.is_finite() {
        return Err(invalid(path, "object coordinates exceed finite f32 range"));
    }

    Ok(result)
}

#[cfg(test)]
mod tests;
