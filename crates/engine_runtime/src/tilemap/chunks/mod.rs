use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use crate::{
    DrawOptions, Grid, GridCoord, GridError, Mat4, RenderScene, Sprite, SpriteDrawCommand, TileId,
    TilemapError, Tileset, Vec2,
};

/// Number of cells along each side of a chunk.
pub const CHUNK_SIZE: i32 = 16;

/// Position of a chunk; negative coordinates use Euclidean division.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChunkCoord {
    /// Horizontal chunk coordinate.
    pub x: i32,
    /// Vertical chunk coordinate.
    pub y: i32,
}

/// A placed tile and its texture transformations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkTile {
    /// Registered tile identifier.
    pub id: TileId,
    /// Mirror horizontally.
    pub flip_x: bool,
    /// Mirror vertically.
    pub flip_y: bool,
    /// Swap texture axes before horizontal and vertical mirroring.
    pub flip_diagonal: bool,
    /// Autotile group, if this cell was painted using an autotile rule.
    pub autotile: Option<TileId>,
}

impl ChunkTile {
    /// Creates an untransformed tile.
    pub fn new(id: TileId) -> Self {
        Self {
            id,
            flip_x: false,
            flip_y: false,
            flip_diagonal: false,
            autotile: None,
        }
    }
}

/// One frame of a looping animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileFrame {
    /// Registered tile to display.
    pub tile: TileId,
    /// Time spent on this frame.
    pub duration: Duration,
}

/// Failures while configuring or editing a chunked map.
#[derive(Debug, thiserror::Error)]
pub enum ChunkMapError {
    /// Grid settings or coordinates are invalid.
    #[error("grid error: {0}")]
    Grid(#[from] GridError),
    /// Tile or layer operations failed.
    #[error("tilemap error: {0}")]
    Tilemap(#[from] TilemapError),
    /// The finite bounds use a different tile size.
    #[error("finite grid tile size differs from chunked map tile size")]
    MismatchedTileSize,
    /// Animation frames must be nonempty and have positive, representable total duration.
    #[error("tile animation must contain nonzero frames with a representable total duration")]
    InvalidAnimation,
    /// An autotile group must be registered before painting it.
    #[error("autotile rule for {0:?} is not registered")]
    UnknownAutotile(TileId),
    /// Layer offsets and opacity must be finite and opacity must be in range.
    #[error("layer offset must be finite and opacity must be between zero and one")]
    InvalidLayerStyle,
    /// An autotile cell must use the group as its base tile.
    #[error("autotile cell ID must match its group")]
    InvalidAutotileCell,
    /// A tile visual size or offset is invalid.
    #[error("tile visual size must be positive and finite and its offset must be finite")]
    InvalidTileVisual,
}

#[derive(Debug, Clone)]
struct Animation {
    frames: Vec<TileFrame>,
    total_nanos: u128,
}

#[derive(Debug, Clone)]
struct CachedTile {
    sprite: Sprite,
    model: Mat4,
    tile: TileId,
    coord: GridCoord,
}

#[derive(Debug, Clone, Default)]
struct Chunk {
    cells: BTreeMap<usize, ChunkTile>,
    cached: Vec<CachedTile>,
    rebuild: bool,
}

#[derive(Debug, Clone)]
struct Layer {
    chunks: BTreeMap<ChunkCoord, Chunk>,
    visible: bool,
    render_layer: i32,
    offset: Vec2,
    opacity: f32,
}

/// Sparse, growable tile layers with cached CPU-side sprite geometry.
#[derive(Debug, Clone)]
pub struct ChunkedTilemap {
    grid: Grid,
    bounds: Option<Grid>,
    tileset: Tileset,
    layers: Vec<Layer>,
    animations: BTreeMap<TileId, Animation>,
    autotiles: BTreeMap<TileId, Box<[TileId; 256]>>,
    visuals: BTreeMap<TileId, (Vec2, Vec2)>,
    modified: BTreeSet<(usize, ChunkCoord)>,
}

impl ChunkedTilemap {
    /// Creates a sparse map. `bounds = None` allows any i32 tile coordinate.
    pub fn new(size: Vec2, bounds: Option<Grid>, tileset: Tileset) -> Result<Self, ChunkMapError> {
        let grid = Grid::new(GridCoord::new(0, 0), 1, 1, size)?;
        if bounds
            .as_ref()
            .is_some_and(|bounds| bounds.tile_size() != size)
        {
            return Err(ChunkMapError::MismatchedTileSize);
        }

        Ok(Self {
            grid,
            bounds,
            tileset,
            layers: Vec::new(),
            animations: BTreeMap::new(),
            autotiles: BTreeMap::new(),
            visuals: BTreeMap::new(),
            modified: BTreeSet::new(),
        })
    }

    /// Returns the map's tile definitions.
    pub fn tileset(&self) -> &Tileset {
        &self.tileset
    }

    /// Returns the finite bounds, or `None` for a growable map.
    pub fn bounds(&self) -> Option<&Grid> {
        self.bounds.as_ref()
    }

    /// Returns tile dimensions in world units.
    pub fn tile_size(&self) -> Vec2 {
        self.grid.tile_size()
    }

    /// Sets a tile's rendered size and lower-left offset relative to its cell.
    pub fn set_tile_visual(
        &mut self,
        id: TileId,
        size: Vec2,
        offset: Vec2,
    ) -> Result<(), ChunkMapError> {
        if self.tileset.get(id).is_none() {
            return Err(TilemapError::UnknownTile(id).into());
        }
        if !size.is_finite() || size.min_element() <= 0.0 || !offset.is_finite() {
            return Err(ChunkMapError::InvalidTileVisual);
        }
        self.visuals.insert(id, (size, offset));
        for (index, layer) in self.layers.iter_mut().enumerate() {
            for (&key, chunk) in &mut layer.chunks {
                chunk.rebuild = true;
                self.modified.insert((index, key));
            }
        }
        Ok(())
    }

    fn visual(&self, id: TileId) -> (Vec2, Vec2) {
        self.visuals
            .get(&id)
            .copied()
            .unwrap_or((self.grid.tile_size(), Vec2::ZERO))
    }

    /// Adds an initially visible layer, returning its index.
    pub fn add_layer(&mut self, render_layer: i32) -> usize {
        let index = self.layers.len();
        self.layers.push(Layer {
            chunks: BTreeMap::new(),
            visible: true,
            render_layer,
            offset: Vec2::ZERO,
            opacity: 1.0,
        });
        index
    }

    /// Changes a layer's visibility.
    pub fn set_layer_visible(&mut self, layer: usize, visible: bool) -> Result<(), ChunkMapError> {
        self.layers
            .get_mut(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?
            .visible = visible;
        Ok(())
    }

    /// Returns a layer's visibility.
    pub fn layer_visible(&self, layer: usize) -> Result<bool, ChunkMapError> {
        Ok(self
            .layers
            .get(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?
            .visible)
    }

    /// Sets a world-space layer offset and opacity.
    pub fn set_layer_style(
        &mut self,
        layer: usize,
        offset: Vec2,
        opacity: f32,
    ) -> Result<(), ChunkMapError> {
        if !offset.is_finite() || !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(ChunkMapError::InvalidLayerStyle);
        }
        let current = self
            .layers
            .get_mut(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?;
        if current.offset != offset || current.opacity != opacity {
            current.offset = offset;
            current.opacity = opacity;
            for (&key, chunk) in &mut current.chunks {
                chunk.rebuild = true;
                self.modified.insert((layer, key));
            }
        }
        Ok(())
    }

    fn check_coord(&self, coord: GridCoord) -> Result<(), ChunkMapError> {
        if self
            .bounds
            .as_ref()
            .is_some_and(|bounds| !bounds.contains(coord))
        {
            return Err(TilemapError::OutOfBounds(coord).into());
        }
        Ok(())
    }

    fn chunk_index(coord: GridCoord) -> (ChunkCoord, usize) {
        let chunk = ChunkCoord {
            x: coord.x.div_euclid(CHUNK_SIZE),
            y: coord.y.div_euclid(CHUNK_SIZE),
        };
        let x = coord.x.rem_euclid(CHUNK_SIZE) as usize;
        let y = coord.y.rem_euclid(CHUNK_SIZE) as usize;
        (chunk, y * CHUNK_SIZE as usize + x)
    }

    /// Retrieves a cell; unallocated chunks are empty.
    pub fn tile(&self, layer: usize, coord: GridCoord) -> Result<Option<ChunkTile>, ChunkMapError> {
        let layer = self
            .layers
            .get(layer)
            .ok_or(TilemapError::InvalidLayer(layer))?;
        self.check_coord(coord)?;
        let (chunk, index) = Self::chunk_index(coord);
        Ok(layer
            .chunks
            .get(&chunk)
            .and_then(|chunk| chunk.cells.get(&index))
            .copied())
    }

    /// Places or removes a tile and returns the previous value.
    pub fn set_tile(
        &mut self,
        layer: usize,
        coord: GridCoord,
        tile: Option<ChunkTile>,
    ) -> Result<Option<ChunkTile>, ChunkMapError> {
        if layer >= self.layers.len() {
            return Err(TilemapError::InvalidLayer(layer).into());
        }
        self.check_coord(coord)?;
        if let Some(tile) = tile {
            if self.tileset.get(tile.id).is_none() {
                return Err(TilemapError::UnknownTile(tile.id).into());
            }
            if let Some(group) = tile.autotile
                && !self.autotiles.contains_key(&group)
            {
                return Err(ChunkMapError::UnknownAutotile(group));
            }
            if tile.autotile.is_some_and(|group| group != tile.id) {
                return Err(ChunkMapError::InvalidAutotileCell);
            }
        }
        let (key, index) = Self::chunk_index(coord);
        let previous = self.layers[layer]
            .chunks
            .get(&key)
            .and_then(|chunk| chunk.cells.get(&index))
            .copied();
        if previous == tile {
            return Ok(previous);
        }
        match tile {
            Some(tile) => {
                self.layers[layer]
                    .chunks
                    .entry(key)
                    .or_default()
                    .cells
                    .insert(index, tile);
            }
            None => {
                if let Some(chunk) = self.layers[layer].chunks.get_mut(&key) {
                    chunk.cells.remove(&index);
                }
            }
        }
        // Neighbors may use autotiling, including across chunk boundaries.
        let mut affected = BTreeSet::new();
        affected.insert(key);
        for dy in -1_i32..=1 {
            for dx in -1_i32..=1 {
                if let (Some(x), Some(y)) = (coord.x.checked_add(dx), coord.y.checked_add(dy)) {
                    affected.insert(Self::chunk_index(GridCoord::new(x, y)).0);
                }
            }
        }
        for affected_key in affected {
            if affected_key == key || self.layers[layer].chunks.contains_key(&affected_key) {
                self.modified.insert((layer, affected_key));
                if let Some(chunk) = self.layers[layer].chunks.get_mut(&affected_key) {
                    chunk.rebuild = true;
                }
            }
        }
        if self.layers[layer]
            .chunks
            .get(&key)
            .is_some_and(|chunk| chunk.cells.is_empty())
        {
            self.layers[layer].chunks.remove(&key);
        }
        Ok(previous)
    }

    /// Returns and clears the set of chunks modified since the previous call.
    pub fn take_modified_chunks(&mut self) -> BTreeSet<(usize, ChunkCoord)> {
        std::mem::take(&mut self.modified)
    }

    /// Defines a looping animation using simulation-time frame durations.
    pub fn set_animation(
        &mut self,
        id: TileId,
        frames: Vec<TileFrame>,
    ) -> Result<(), ChunkMapError> {
        if self.tileset.get(id).is_none() {
            return Err(TilemapError::UnknownTile(id).into());
        }
        if frames.is_empty() || frames.iter().any(|frame| frame.duration.is_zero()) {
            return Err(ChunkMapError::InvalidAnimation);
        }
        let mut total_nanos = 0_u128;
        for frame in &frames {
            if self.tileset.get(frame.tile).is_none() {
                return Err(TilemapError::UnknownTile(frame.tile).into());
            }
            total_nanos = total_nanos
                .checked_add(frame.duration.as_nanos())
                .ok_or(ChunkMapError::InvalidAnimation)?;
        }
        self.animations.insert(
            id,
            Animation {
                frames,
                total_nanos,
            },
        );
        Ok(())
    }

    /// Registers all 256 variants for an eight-neighbor autotile group.
    ///
    /// Bits are east, northeast, north, northwest, west, southwest, south,
    /// southeast, from least to most significant. Neighbors connect only when
    /// they were painted with the same group.
    pub fn set_autotile_rule(
        &mut self,
        group: TileId,
        variants: [TileId; 256],
    ) -> Result<(), ChunkMapError> {
        if self.tileset.get(group).is_none() {
            return Err(TilemapError::UnknownTile(group).into());
        }
        for id in variants {
            if self.tileset.get(id).is_none() {
                return Err(TilemapError::UnknownTile(id).into());
            }
        }
        self.autotiles.insert(group, Box::new(variants));
        for (index, layer) in self.layers.iter_mut().enumerate() {
            for (&key, chunk) in &mut layer.chunks {
                if chunk
                    .cells
                    .values()
                    .any(|cell| cell.autotile == Some(group))
                {
                    chunk.rebuild = true;
                    self.modified.insert((index, key));
                }
            }
        }
        Ok(())
    }

    /// Paints an autotile belonging to a registered group.
    pub fn paint_autotile(
        &mut self,
        layer: usize,
        coord: GridCoord,
        group: TileId,
    ) -> Result<Option<ChunkTile>, ChunkMapError> {
        let mut tile = ChunkTile::new(group);
        tile.autotile = Some(group);
        self.set_tile(layer, coord, Some(tile))
    }

    fn displayed_id(&self, layer: usize, coord: GridCoord, tile: ChunkTile) -> TileId {
        let Some(group) = tile.autotile else {
            return tile.id;
        };
        let offsets = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ];
        let mut mask = 0_usize;
        for (bit, (dx, dy)) in offsets.into_iter().enumerate() {
            if let (Some(x), Some(y)) = (coord.x.checked_add(dx), coord.y.checked_add(dy)) {
                let (key, index) = Self::chunk_index(GridCoord::new(x, y));
                if self.layers[layer]
                    .chunks
                    .get(&key)
                    .and_then(|chunk| chunk.cells.get(&index))
                    .is_some_and(|neighbor| neighbor.autotile == Some(group))
                {
                    mask |= 1 << bit;
                }
            }
        }
        self.autotiles[&group][mask]
    }

    fn rebuild_chunk(
        &self,
        layer: usize,
        key: ChunkCoord,
    ) -> Result<Vec<CachedTile>, ChunkMapError> {
        let mut cached = Vec::new();
        for (&index, &cell) in &self.layers[layer].chunks[&key].cells {
            let x = i64::from(key.x) * i64::from(CHUNK_SIZE) + (index % CHUNK_SIZE as usize) as i64;
            let y = i64::from(key.y) * i64::from(CHUNK_SIZE) + (index / CHUNK_SIZE as usize) as i64;
            let coord = GridCoord::new(x as i32, y as i32);
            let id = self.displayed_id(layer, coord, cell);
            let definition = self
                .tileset
                .get(id)
                .expect("autotile variants are registered");
            let mut sprite = Sprite::new(definition.texture.clone());
            sprite.region = definition.region;
            sprite.filter = definition.filter;
            let (size, offset) = self.visual(id);
            sprite.position =
                (self.grid.grid_to_world(coord)? + self.layers[layer].offset + offset).to_array();
            sprite.size = size.to_array();
            sprite.origin = [0.0, 0.0];
            sprite.opacity = self.layers[layer].opacity;
            sprite.flip_x = cell.flip_x;
            sprite.flip_y = cell.flip_y;
            sprite.flip_diagonal = cell.flip_diagonal;
            let model = Mat4::from_cols_array_2d(&sprite.matrix());
            cached.push(CachedTile {
                sprite,
                model,
                tile: id,
                coord,
            });
        }
        Ok(cached)
    }

    fn animated_id(&self, id: TileId, elapsed: Duration) -> TileId {
        let Some(animation) = self.animations.get(&id) else {
            return id;
        };
        let mut remaining = elapsed.as_nanos() % animation.total_nanos;
        for frame in &animation.frames {
            if remaining < frame.duration.as_nanos() {
                return frame.tile;
            }
            remaining -= frame.duration.as_nanos();
        }
        unreachable!("animation durations sum to the total")
    }

    /// Submits camera-visible chunks using simulation elapsed time.
    /// Cached geometry is reused until a cell or autotile rule changes.
    pub fn draw_visible(
        &mut self,
        scene: &mut RenderScene,
        simulation_elapsed: Duration,
    ) -> Result<usize, ChunkMapError> {
        let mut commands = Vec::new();
        let tile_size = self.grid.tile_size();
        let mut visual_min = [0.0_f64; 2];
        let mut visual_max = [f64::from(tile_size.x), f64::from(tile_size.y)];
        for (size, offset) in self.visuals.values() {
            for axis in 0..2 {
                visual_min[axis] = visual_min[axis].min(f64::from(offset[axis]));
                visual_max[axis] =
                    visual_max[axis].max(f64::from(offset[axis]) + f64::from(size[axis]));
            }
        }
        for layer in 0..self.layers.len() {
            if !self.layers[layer].visible {
                continue;
            }
            let keys: Vec<_> = self.layers[layer].chunks.keys().copied().collect();
            let mut layer_commands = Vec::new();
            for key in keys {
                if let Some(camera) = scene.camera() {
                    let (view_min, view_max) = camera.visibility_bounds();
                    let size = self.grid.tile_size();
                    let offset = self.layers[layer].offset;
                    let overlaps = |chunk: i32,
                                    tile_size: f32,
                                    offset: f32,
                                    min: f32,
                                    max: f32,
                                    axis: usize| {
                        let start = f64::from(chunk) * f64::from(CHUNK_SIZE) * f64::from(tile_size)
                            + f64::from(offset);
                        let margin = 2.0 * f64::from(tile_size);
                        start + visual_min[axis] - margin <= f64::from(max)
                            && start
                                + f64::from(CHUNK_SIZE - 1) * f64::from(tile_size)
                                + visual_max[axis]
                                + margin
                                >= f64::from(min)
                    };
                    if !overlaps(key.x, size.x, offset.x, view_min.x, view_max.x, 0)
                        || !overlaps(key.y, size.y, offset.y, view_min.y, view_max.y, 1)
                    {
                        continue;
                    }
                }
                if self.layers[layer].chunks[&key].rebuild {
                    let cached = self.rebuild_chunk(layer, key)?;
                    let chunk = self.layers[layer]
                        .chunks
                        .get_mut(&key)
                        .expect("chunk exists");
                    chunk.cached = cached;
                    chunk.rebuild = false;
                }
                for cached in &self.layers[layer].chunks[&key].cached {
                    let id = self.animated_id(cached.tile, simulation_elapsed);
                    let definition = self
                        .tileset
                        .get(id)
                        .expect("animation frames are registered");
                    let mut sprite = cached.sprite.clone();
                    let mut model = cached.model;
                    if id != cached.tile {
                        let (_, old_offset) = self.visual(cached.tile);
                        let (size, offset) = self.visual(id);
                        sprite.position =
                            (Vec2::from_array(sprite.position) - old_offset + offset).to_array();
                        sprite.size = size.to_array();
                        model = Mat4::from_cols_array_2d(&sprite.matrix());
                    }
                    sprite.texture = definition.texture.clone();
                    sprite.region = definition.region;
                    sprite.filter = definition.filter;
                    if let Some(camera) = scene.camera()
                        && !crate::graphics::model_visible(model, camera)
                    {
                        continue;
                    }
                    layer_commands.push((
                        cached.coord,
                        (
                            SpriteDrawCommand {
                                sprite,
                                options: DrawOptions {
                                    layer: self.layers[layer].render_layer,
                                    ..DrawOptions::default()
                                },
                            },
                            model,
                        ),
                    ));
                }
            }
            if !self.visuals.is_empty() {
                // Oversized tiles can overlap; Tiled's default draws top rows first.
                layer_commands.sort_by_key(|(coord, _)| (std::cmp::Reverse(coord.y), coord.x));
            }
            commands.extend(layer_commands.into_iter().map(|(_, command)| command));
        }
        let count = commands.len();
        scene
            .submit_cached_sprites(commands)
            .map_err(TilemapError::from)?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
