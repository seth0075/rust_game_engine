//! Collision queries against a [`Tilemap`]'s solid tiles.
//!
//! These are extra methods on `Tilemap`. A tile is solid when a tile in any
//! layer has [`TileCollision::Solid`](crate::TileCollision::Solid).

use super::{Aabb, Axis, CollisionError, EPSILON, grid_ray_cells};
use crate::{GridCoord, Tilemap, Vec2};

/// The result of sliding a box along one axis until it meets a wall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisSweep {
    /// Signed distance the box can safely travel, no farther than requested.
    pub travel: f32,
    /// Whether a wall or the map edge stopped the box before the full distance.
    pub blocked: bool,
    /// The solid tile that stopped the box, or `None` if the map edge (or nothing) did.
    pub tile: Option<GridCoord>,
}

/// The result of moving a box on both axes with collisions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileMove {
    /// The box after moving.
    pub aabb: Aabb,
    /// The distance actually moved, which may be less than requested.
    pub moved: Vec2,
    /// Whether horizontal movement was stopped.
    pub blocked_x: bool,
    /// Whether vertical movement was stopped.
    pub blocked_y: bool,
}

/// The first solid tile struck by a ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileRayHit {
    /// Struck tile.
    pub coord: GridCoord,
    /// Distance from the ray origin to the tile's edge (0 if the ray starts inside it).
    pub distance: f32,
    /// World position where the ray enters the tile.
    pub point: Vec2,
}

impl Tilemap {
    fn tile_edges(&self, coord: GridCoord) -> (Vec2, Vec2) {
        let size = self.grid().tile_size();
        let low = Vec2::new(
            (f64::from(coord.x) * f64::from(size.x)) as f32,
            (f64::from(coord.y) * f64::from(size.y)) as f32,
        );
        let high = Vec2::new(
            ((f64::from(coord.x) + 1.0) * f64::from(size.x)) as f32,
            ((f64::from(coord.y) + 1.0) * f64::from(size.y)) as f32,
        );
        (low, high)
    }

    /// Returns the world box covered by a tile. The tile need not be inside the map.
    pub fn tile_bounds(&self, coord: GridCoord) -> Result<Aabb, CollisionError> {
        let (low, high) = self.tile_edges(coord);
        Aabb::new(low, high)
    }

    /// Returns the world box covered by the whole map. Movement is kept inside it.
    pub fn world_bounds(&self) -> Result<Aabb, CollisionError> {
        let grid = self.grid();
        let [width, height] = grid.dimensions();
        let (low, _) = self.tile_edges(grid.min());
        let size = grid.tile_size();
        Aabb::new(low, low + Vec2::new(width as f32, height as f32) * size)
    }

    /// Lists the map's tiles that share interior area with a box.
    /// Tiles outside the map are never listed.
    pub fn tiles_overlapping(&self, aabb: &Aabb) -> Vec<GridCoord> {
        let grid = self.grid();
        let size = grid.tile_size();
        let [width, height] = grid.dimensions();
        let min = grid.min();
        // `as i64` saturates, so extreme boxes clamp instead of overflowing.
        let x0 = ((aabb.min().x / size.x).floor() as i64).max(i64::from(min.x));
        let y0 = ((aabb.min().y / size.y).floor() as i64).max(i64::from(min.y));
        let x1 = (((aabb.max().x / size.x).ceil() as i64) - 1)
            .min(i64::from(min.x) + i64::from(width) - 1);
        let y1 = (((aabb.max().y / size.y).ceil() as i64) - 1)
            .min(i64::from(min.y) + i64::from(height) - 1);
        let mut tiles = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                tiles.push(GridCoord::new(x as i32, y as i32));
            }
        }
        tiles
    }

    /// Lists the solid tiles a box overlaps.
    pub fn solid_tiles_overlapping(&self, aabb: &Aabb) -> Vec<GridCoord> {
        let mut tiles = self.tiles_overlapping(aabb);
        tiles.retain(|&coord| self.is_solid(coord));
        tiles
    }

    /// Finds how far a box can move along one axis before hitting a solid tile
    /// or the edge of the map.
    ///
    /// Every tile in the whole path is examined, so a fast box cannot skip over
    /// a thin wall ("tunneling"). Only walls ahead of the box count, and a box
    /// that merely touches a wall alongside it can slide freely.
    pub fn sweep_axis(
        &self,
        aabb: &Aabb,
        axis: Axis,
        distance: f32,
    ) -> Result<AxisSweep, CollisionError> {
        if !distance.is_finite() {
            return Err(CollisionError::InvalidMovement);
        }
        if distance == 0.0 {
            return Ok(AxisSweep {
                travel: 0.0,
                blocked: false,
                tile: None,
            });
        }
        let (a, c) = (axis.index(), axis.other());
        let forward = distance > 0.0;
        let mut allowed = distance.abs();
        let mut tile = None;
        let mut blocked = false;

        // The map edge acts as a wall; a box already outside it cannot move farther out.
        let bounds = self.world_bounds()?;
        let room = if forward {
            bounds.max()[a] - aabb.max()[a]
        } else {
            aabb.min()[a] - bounds.min()[a]
        }
        .max(0.0);
        if room < allowed {
            allowed = room;
            blocked = true;
        }

        let mut delta = Vec2::ZERO;
        delta[a] = distance;
        for coord in self.solid_tiles_overlapping(&aabb.swept(delta)?) {
            let (low, high) = self.tile_edges(coord);
            // Tiles must overlap the box's width on the other axis...
            if low[c] >= aabb.max()[c] - EPSILON || high[c] <= aabb.min()[c] + EPSILON {
                continue;
            }
            // ...and lie ahead of it, not behind or beside it.
            let gap = if forward {
                low[a] - aabb.max()[a]
            } else {
                aabb.min()[a] - high[a]
            };
            if gap < -EPSILON {
                continue;
            }
            let gap = gap.max(0.0);
            if gap < allowed {
                allowed = gap;
                tile = Some(coord);
                blocked = true;
            }
        }
        Ok(AxisSweep {
            travel: if forward { allowed } else { -allowed },
            blocked,
            tile,
        })
    }

    /// Moves a box horizontally, then vertically, stopping at solid tiles and
    /// the map edge. Resolving one axis at a time lets a box slide along walls.
    pub fn move_and_collide(&self, aabb: &Aabb, delta: Vec2) -> Result<TileMove, CollisionError> {
        if !delta.is_finite() {
            return Err(CollisionError::InvalidMovement);
        }
        let horizontal = self.sweep_axis(aabb, Axis::Horizontal, delta.x)?;
        let shifted = aabb.translated(Vec2::new(horizontal.travel, 0.0))?;
        let vertical = self.sweep_axis(&shifted, Axis::Vertical, delta.y)?;
        let moved = Vec2::new(horizontal.travel, vertical.travel);
        Ok(TileMove {
            aabb: aabb.translated(moved)?,
            moved,
            blocked_x: horizontal.blocked,
            blocked_y: vertical.blocked,
        })
    }

    /// Casts a ray through the map and returns the first solid tile it enters.
    pub fn raycast(
        &self,
        origin: Vec2,
        direction: Vec2,
        max_distance: f32,
    ) -> Result<Option<TileRayHit>, CollisionError> {
        let cells = grid_ray_cells(origin, direction, max_distance, self.grid().tile_size())?;
        let direction = direction.normalize();
        Ok(cells
            .into_iter()
            .find(|cell| self.is_solid(cell.coord))
            .map(|cell| TileRayHit {
                coord: cell.coord,
                distance: cell.distance,
                point: origin + direction * cell.distance,
            }))
    }
}
