use std::collections::BTreeMap;

mod chunks;
use crate::{
    Camera2d, DrawOptions, Grid, GridCoord, GridError, RenderScene, Sprite, SpriteDrawCommand,
    SpriteError, Texture, TextureFilter, TextureRegion,
};
pub use chunks::{CHUNK_SIZE, ChunkCoord, ChunkMapError, ChunkTile, ChunkedTilemap, TileFrame};

/// A tile's stable identifier, unique within a tileset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileId(pub u32);

/// Collision information for game logic. This does not perform physics.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TileCollision {
    /// The tile does not block movement.
    #[default]
    None,
    /// The entire tile blocks movement.
    Solid,
}

/// Collision and application-defined data shared by all uses of a tile.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TileProperties {
    /// Collision behavior to be interpreted by game logic.
    pub collision: TileCollision,
    /// Named TOML values, including strings, numbers, arrays, and tables.
    pub metadata: BTreeMap<String, toml::Value>,
}

/// Visual and gameplay information associated with a tile identifier.
#[derive(Debug, Clone, PartialEq)]
pub struct TileDefinition {
    /// Image containing this tile.
    pub texture: Texture,
    /// Rectangle within the image, in top-left-based image pixels.
    pub region: TextureRegion,
    /// Texture sampling mode.
    pub filter: TextureFilter,
    /// Collision and custom metadata.
    pub properties: TileProperties,
}

/// Errors while registering, editing, or submitting tiles.
#[derive(Debug, thiserror::Error)]
pub enum TilemapError {
    /// A tileset cannot contain the same identifier twice.
    #[error("tile ID {0:?} is already registered")]
    DuplicateTile(TileId),
    /// A placed tile must exist in the map's tileset.
    #[error("tile ID {0:?} is not registered")]
    UnknownTile(TileId),
    /// The requested layer does not exist.
    #[error("tilemap layer {0} does not exist")]
    InvalidLayer(usize),
    /// The requested cell is outside the grid.
    #[error("tile coordinate {0:?} is outside the map")]
    OutOfBounds(GridCoord),
    /// A layer could not allocate its cells.
    #[error("cannot allocate tilemap layer: {0}")]
    LayerAllocation(#[from] std::collections::TryReserveError),
    /// A world coordinate cannot be represented.
    #[error("tile grid error: {0}")]
    Grid(#[from] GridError),
    /// A tile region or generated sprite is invalid.
    #[error("tile sprite error: {0}")]
    Sprite(#[from] SpriteError),
}

/// Definitions keyed by identifiers. Registration never replaces existing IDs.
#[derive(Debug, Default, Clone)]
pub struct Tileset {
    tiles: BTreeMap<TileId, TileDefinition>,
}

impl Tileset {
    /// Registers a definition after validating its texture region.
    pub fn register(&mut self, id: TileId, definition: TileDefinition) -> Result<(), TilemapError> {
        if self.tiles.contains_key(&id) {
            return Err(TilemapError::DuplicateTile(id));
        }
        let mut sprite = Sprite::new(definition.texture.clone());
        sprite.region = definition.region;
        sprite.validate()?;
        self.tiles.insert(id, definition);
        Ok(())
    }

    /// Looks up a registered definition.
    pub fn get(&self, id: TileId) -> Option<&TileDefinition> {
        self.tiles.get(&id)
    }
}

#[derive(Debug, Clone)]
struct TileLayer {
    cells: Vec<Option<TileId>>,
    visible: bool,
    render_layer: i32,
}

/// A bounded grid of optional tiles with independently visible layers.
#[derive(Debug, Clone)]
pub struct Tilemap {
    grid: Grid,
    tileset: Tileset,
    layers: Vec<TileLayer>,
}

impl Tilemap {
    /// Creates an empty map. Add one or more layers before placing tiles.
    pub fn new(grid: Grid, tileset: Tileset) -> Self {
        Self {
            grid,
            tileset,
            layers: Vec::new(),
        }
    }

    /// Grid shared by all layers.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Definitions used by this map.
    pub fn tileset(&self) -> &Tileset {
        &self.tileset
    }

    /// Registers another ID without changing existing definitions.
    pub fn register_tile(
        &mut self,
        id: TileId,
        definition: TileDefinition,
    ) -> Result<(), TilemapError> {
        self.tileset.register(id, definition)
    }

    /// Adds an initially visible, empty layer and returns its index.
    /// Lower render layers draw first; equal render layers retain submission order.
    pub fn add_layer(&mut self, render_layer: i32) -> Result<usize, TilemapError> {
        self.layers.try_reserve(1)?;
        let mut cells = Vec::new();
        cells.try_reserve_exact(self.grid.len())?;
        cells.resize(self.grid.len(), None);
        let index = self.layers.len();
        self.layers.push(TileLayer {
            cells,
            visible: true,
            render_layer,
        });
        Ok(index)
    }

    /// Changes whether a layer contributes draw commands.
    pub fn set_layer_visible(&mut self, layer: usize, visible: bool) -> Result<(), TilemapError> {
        self.layers
            .get_mut(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?
            .visible = visible;
        Ok(())
    }

    /// Returns whether a layer is visible.
    pub fn layer_visible(&self, layer: usize) -> Result<bool, TilemapError> {
        Ok(self
            .layers
            .get(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?
            .visible)
    }

    /// Returns whether any layer has a solid tile at `coord`.
    /// Coordinates outside the map are not solid; collision queries treat the map edge as a wall.
    pub fn is_solid(&self, coord: GridCoord) -> bool {
        let Some(index) = self.grid.index_of(coord) else {
            return false;
        };
        self.layers.iter().any(|layer| {
            layer.cells[index]
                .and_then(|id| self.tileset.get(id))
                .is_some_and(|tile| tile.properties.collision == TileCollision::Solid)
        })
    }

    /// Gets a tile, or `None` for an empty cell.
    pub fn tile(&self, layer: usize, coord: GridCoord) -> Result<Option<TileId>, TilemapError> {
        let layer = self
            .layers
            .get(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?;
        let index = self
            .grid
            .index_of(coord)
            .ok_or(TilemapError::OutOfBounds(coord))?;
        Ok(layer.cells[index])
    }

    /// Places a registered tile and returns the previous tile, if any.
    pub fn set_tile(
        &mut self,
        layer: usize,
        coord: GridCoord,
        id: TileId,
    ) -> Result<Option<TileId>, TilemapError> {
        let layer = self
            .layers
            .get_mut(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?;
        let index = self
            .grid
            .index_of(coord)
            .ok_or(TilemapError::OutOfBounds(coord))?;
        if self.tileset.get(id).is_none() {
            return Err(TilemapError::UnknownTile(id));
        }
        Ok(layer.cells[index].replace(id))
    }

    /// Removes and returns a tile, or `None` if the cell was empty.
    pub fn remove_tile(
        &mut self,
        layer: usize,
        coord: GridCoord,
    ) -> Result<Option<TileId>, TilemapError> {
        let layer = self
            .layers
            .get_mut(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?;
        let index = self
            .grid
            .index_of(coord)
            .ok_or(TilemapError::OutOfBounds(coord))?;
        Ok(layer.cells[index].take())
    }

    /// Submits every occupied cell in visible layers and returns the count.
    /// The renderer may still cull offscreen sprites when a camera is set.
    pub fn draw_all(&self, scene: &mut RenderScene) -> Result<usize, TilemapError> {
        self.draw(scene, false)
    }

    /// Submits only camera-visible cells in visible layers and returns the count.
    /// Without a scene camera, this submits the whole map.
    pub fn draw_visible(&self, scene: &mut RenderScene) -> Result<usize, TilemapError> {
        self.draw(scene, true)
    }

    fn draw(&self, scene: &mut RenderScene, visible_only: bool) -> Result<usize, TilemapError> {
        let camera = if visible_only { scene.camera() } else { None };
        let Some((min, max)) = self.draw_bounds(camera) else {
            return Ok(0);
        };
        let mut commands = Vec::new();
        for layer in self.layers.iter().filter(|layer| layer.visible) {
            for y in min.y..=max.y {
                for x in min.x..=max.x {
                    let coord = GridCoord::new(x, y);
                    let index = self
                        .grid
                        .index_of(coord)
                        .expect("draw bounds are within the grid");
                    if let Some(id) = layer.cells[index] {
                        // Placement guarantees that the ID is present in the tileset.
                        let tile = self.tileset.get(id).expect("placed tiles are registered");
                        let mut sprite = Sprite::new(tile.texture.clone());
                        sprite.region = tile.region;
                        sprite.filter = tile.filter;
                        sprite.position = self.grid.grid_to_world(coord)?.to_array();
                        sprite.size = self.grid.tile_size().to_array();
                        sprite.origin = [0.0, 0.0];
                        if let Some(camera) = camera
                            && !crate::graphics::sprite_visible(&sprite, camera)
                        {
                            continue;
                        }
                        commands.push(SpriteDrawCommand {
                            sprite,
                            options: DrawOptions {
                                layer: layer.render_layer,
                                ..DrawOptions::default()
                            },
                        });
                    }
                }
            }
        }
        let count = commands.len();
        scene.submit_sprites(commands)?;
        Ok(count)
    }

    fn draw_bounds(&self, camera: Option<&Camera2d>) -> Option<(GridCoord, GridCoord)> {
        let grid_min = self.grid.min();
        let [width, height] = self.grid.dimensions();
        let grid_max = GridCoord::new(
            (i64::from(grid_min.x) + i64::from(width) - 1) as i32,
            (i64::from(grid_min.y) + i64::from(height) - 1) as i32,
        );
        let Some(camera) = camera else {
            return Some((grid_min, grid_max));
        };
        let (view_min, view_max) = camera.visibility_bounds();
        let size = self.grid.tile_size();
        // Include neighboring cells conservatively, then test their actual
        // sprite bounds. This avoids missing tiles on floating-point edges.
        let start = |value: f32, size: f32, min: i32| {
            ((f64::from(value) / f64::from(size)).floor() as i64)
                .saturating_sub(2)
                .max(i64::from(min))
        };
        let end = |value: f32, size: f32, max: i32| {
            ((f64::from(value) / f64::from(size)).floor() as i64)
                .saturating_add(2)
                .min(i64::from(max))
        };
        let min_x = start(view_min.x, size.x, grid_min.x);
        let min_y = start(view_min.y, size.y, grid_min.y);
        let max_x = end(view_max.x, size.x, grid_max.x);
        let max_y = end(view_max.y, size.y, grid_max.y);
        if min_x > max_x || min_y > max_y {
            None
        } else {
            Some((
                GridCoord::new(min_x as i32, min_y as i32),
                GridCoord::new(max_x as i32, max_y as i32),
            ))
        }
    }
}

#[cfg(test)]
mod tests;
