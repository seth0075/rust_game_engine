use std::collections::{BTreeSet, HashMap};

use super::{Aabb, CollisionError};
use crate::{GridCoord, ObjectId, Vec2};

/// The most cells a single ray or shape may touch.
const MAX_CELLS: i64 = 1 << 20;

/// A grid cell visited by a ray and the distance at which the ray entered it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayCell {
    /// Visited cell.
    pub coord: GridCoord,
    /// Distance along the ray at which it enters the cell (0 for the starting cell).
    pub distance: f32,
}

/// Lists the grid cells a ray passes through, in order, up to `max_distance`.
///
/// This is the Amanatides-Woo traversal: at each step the ray crosses whichever
/// cell edge (vertical or horizontal) is nearer, so no cell is skipped.
/// `direction` need not be normalized; distances are in world units.
pub fn grid_ray_cells(
    origin: Vec2,
    direction: Vec2,
    max_distance: f32,
    cell_size: Vec2,
) -> Result<Vec<RayCell>, CollisionError> {
    if !origin.is_finite()
        || !direction.is_finite()
        || direction == Vec2::ZERO
        || !max_distance.is_finite()
        || max_distance < 0.0
    {
        return Err(CollisionError::InvalidRay);
    }
    if !cell_size.is_finite() || cell_size.min_element() <= 0.0 {
        return Err(CollisionError::InvalidSize);
    }
    // f64 keeps cell boundaries accurate far from the origin.
    let dir = direction.normalize();
    let dir = [f64::from(dir.x), f64::from(dir.y)];
    let origin = [f64::from(origin.x), f64::from(origin.y)];
    let size = [f64::from(cell_size.x), f64::from(cell_size.y)];
    let max_distance = f64::from(max_distance);

    let mut cell = [0_i64; 2];
    let mut step = [0_i64; 2];
    let mut next_cross = [f64::INFINITY; 2];
    let mut cross_delta = [f64::INFINITY; 2];
    for axis in 0..2 {
        let index = (origin[axis] / size[axis]).floor();
        if index.abs() > f64::from(i32::MAX) {
            return Err(CollisionError::InvalidRay);
        }
        cell[axis] = index as i64;
        if dir[axis] != 0.0 {
            step[axis] = if dir[axis] > 0.0 { 1 } else { -1 };
            let boundary = (cell[axis] + i64::from(dir[axis] > 0.0)) as f64 * size[axis];
            next_cross[axis] = (boundary - origin[axis]) / dir[axis];
            cross_delta[axis] = size[axis] / dir[axis].abs();
        }
    }

    let to_coord = |cell: [i64; 2]| -> Result<GridCoord, CollisionError> {
        let x = i32::try_from(cell[0]).map_err(|_| CollisionError::InvalidRay)?;
        let y = i32::try_from(cell[1]).map_err(|_| CollisionError::InvalidRay)?;
        Ok(GridCoord::new(x, y))
    };

    let mut cells = vec![RayCell {
        coord: to_coord(cell)?,
        distance: 0.0,
    }];
    loop {
        let axis = if next_cross[0] < next_cross[1] { 0 } else { 1 };
        let entry = next_cross[axis];
        if !entry.is_finite() || entry > max_distance {
            break;
        }
        if cells.len() as i64 >= MAX_CELLS {
            return Err(CollisionError::RayTooLong);
        }
        cell[axis] += step[axis];
        next_cross[axis] += cross_delta[axis];
        cells.push(RayCell {
            coord: to_coord(cell)?,
            distance: entry as f32,
        });
    }
    Ok(cells)
}

/// Intersects a ray with a box. Returns the entry distance and surface normal.
///
/// A ray starting inside the box hits at distance 0 with a zero normal.
pub(super) fn ray_aabb(
    origin: Vec2,
    direction: Vec2,
    aabb: &Aabb,
    max_distance: f32,
) -> Option<(f32, Vec2)> {
    let mut near = f32::NEG_INFINITY;
    let mut far = f32::INFINITY;
    let mut normal = Vec2::ZERO;
    for axis in 0..2 {
        let (o, d) = (origin[axis], direction[axis]);
        let (lo, hi) = (aabb.min()[axis], aabb.max()[axis]);
        if d == 0.0 {
            // Parallel to this slab: the ray either stays inside it or never enters.
            if o < lo || o >= hi {
                return None;
            }
            continue;
        }
        let (t1, t2) = ((lo - o) / d, (hi - o) / d);
        let (enter, exit) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
        if enter > near {
            near = enter;
            normal = Vec2::ZERO;
            normal[axis] = -d.signum();
        }
        far = far.min(exit);
    }
    if far < near || far < 0.0 {
        return None;
    }
    if near < 0.0 {
        return Some((0.0, Vec2::ZERO));
    }
    (near <= max_distance).then_some((near, normal))
}

/// A uniform grid of buckets used as a broad phase: it quickly narrows
/// "which objects might touch this?" to the few sharing a cell.
///
/// Each object is stored in every cell its box covers. Queries return
/// candidates; callers still run an exact test on them.
#[derive(Debug, Clone)]
pub struct SpatialHash {
    cell_size: f32,
    cells: HashMap<(i32, i32), Vec<ObjectId>>,
}

impl SpatialHash {
    /// Creates an empty hash with square cells. A size near the typical object
    /// size works best.
    pub fn new(cell_size: f32) -> Result<Self, CollisionError> {
        if !cell_size.is_finite() || cell_size <= 0.0 {
            return Err(CollisionError::InvalidSize);
        }
        Ok(Self {
            cell_size,
            cells: HashMap::new(),
        })
    }

    /// Side length of each cell.
    pub fn cell_size(&self) -> f32 {
        self.cell_size
    }

    /// Removes all objects but keeps the allocated buckets for the next frame.
    pub fn clear(&mut self) {
        for bucket in self.cells.values_mut() {
            bucket.clear();
        }
    }

    fn cell_range(&self, aabb: &Aabb) -> Result<([i64; 2], [i64; 2]), CollisionError> {
        let to_cell = |value: f32| (f64::from(value) / f64::from(self.cell_size)).floor();
        let low = [to_cell(aabb.min().x), to_cell(aabb.min().y)];
        let high = [to_cell(aabb.max().x), to_cell(aabb.max().y)];
        // Reject boxes too large to enumerate, or beyond the i32 cell range.
        if low
            .iter()
            .chain(&high)
            .any(|cell| cell.abs() > f64::from(i32::MAX))
        {
            return Err(CollisionError::ShapeTooLarge);
        }
        let low = [low[0] as i64, low[1] as i64];
        let high = [high[0] as i64, high[1] as i64];
        if (high[0] - low[0] + 1) * (high[1] - low[1] + 1) > MAX_CELLS {
            return Err(CollisionError::ShapeTooLarge);
        }
        Ok((low, high))
    }

    /// Adds an object to every cell its box touches.
    pub fn insert(&mut self, id: ObjectId, aabb: &Aabb) -> Result<(), CollisionError> {
        let (low, high) = self.cell_range(aabb)?;
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                self.cells.entry((x as i32, y as i32)).or_default().push(id);
            }
        }
        Ok(())
    }

    /// Returns the objects stored in one cell.
    pub fn cell(&self, coord: GridCoord) -> &[ObjectId] {
        self.cells
            .get(&(coord.x, coord.y))
            .map_or(&[], Vec::as_slice)
    }

    /// Returns each object sharing a cell with the box, once, in ID order.
    pub fn query(&self, aabb: &Aabb) -> Result<Vec<ObjectId>, CollisionError> {
        let (low, high) = self.cell_range(aabb)?;
        let mut found = BTreeSet::new();
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                if let Some(bucket) = self.cells.get(&(x as i32, y as i32)) {
                    found.extend(bucket.iter().copied());
                }
            }
        }
        Ok(found.into_iter().collect())
    }
}
