use crate::Vec2;

/// Integer coordinates of a tile. X increases right and Y increases up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridCoord {
    /// Horizontal tile coordinate.
    pub x: i32,
    /// Vertical tile coordinate.
    pub y: i32,
}

impl GridCoord {
    /// Creates a tile coordinate.
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Invalid grid dimensions or unrepresentable coordinate conversions.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GridError {
    /// The grid must have nonzero dimensions and fit in the coordinate range.
    #[error("grid dimensions must be nonzero and fit within i32 coordinates")]
    InvalidBounds,
    /// The grid's number of cells must fit in an array index.
    #[error("grid cell count exceeds the platform's array index range")]
    TooManyCells,
    /// Tile dimensions must be positive and finite.
    #[error("tile dimensions must be finite and positive")]
    InvalidTileSize,
    /// The world point is nonfinite or lies outside the integer coordinate range.
    #[error("world position cannot be represented as an i32 grid coordinate")]
    InvalidWorldPosition,
    /// Floating-point precision cannot represent a point inside the requested tile.
    #[error("tile has no representable f32 world position")]
    UnrepresentableWorldPosition,
}

/// A bounded grid with rectangular tiles measured in world units.
///
/// Tile (0, 0) begins at world (0, 0), even when the grid's minimum
/// coordinate is elsewhere. Array rows run left-to-right, then bottom-to-top.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    min: GridCoord,
    width: u32,
    height: u32,
    tile_size: Vec2,
    len: usize,
}

impl Grid {
    /// Creates a grid with a lower-left tile, cell dimensions, and tile size.
    pub fn new(
        min: GridCoord,
        width: u32,
        height: u32,
        tile_size: Vec2,
    ) -> Result<Self, GridError> {
        if width == 0
            || height == 0
            || i64::from(min.x) + i64::from(width) - 1 > i64::from(i32::MAX)
            || i64::from(min.y) + i64::from(height) - 1 > i64::from(i32::MAX)
        {
            return Err(GridError::InvalidBounds);
        }
        if !tile_size.is_finite() || tile_size.min_element() <= 0.0 {
            return Err(GridError::InvalidTileSize);
        }
        let len = usize::try_from(u64::from(width) * u64::from(height))
            .map_err(|_| GridError::TooManyCells)?;
        Ok(Self {
            min,
            width,
            height,
            tile_size,
            len,
        })
    }

    /// Lower-left grid coordinate.
    pub fn min(&self) -> GridCoord {
        self.min
    }

    /// Number of columns and rows.
    pub fn dimensions(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    /// Width and height of a tile in world units.
    pub fn tile_size(&self) -> Vec2 {
        self.tile_size
    }

    /// Number of cells in this grid.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether this grid contains no cells. Constructed grids are nonempty.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Returns whether a coordinate lies inside the grid.
    pub fn contains(&self, coord: GridCoord) -> bool {
        let x = i64::from(coord.x) - i64::from(self.min.x);
        let y = i64::from(coord.y) - i64::from(self.min.y);
        x >= 0 && x < i64::from(self.width) && y >= 0 && y < i64::from(self.height)
    }

    /// Converts any grid coordinate to its lower-left world position.
    ///
    /// If a boundary is not exactly representable, the result is rounded into
    /// the tile. Returns an error if f32 precision cannot represent the tile.
    /// The coordinate need not be within this grid's bounds.
    pub fn grid_to_world(&self, coord: GridCoord) -> Result<Vec2, GridError> {
        fn axis(coord: i32, size: f32) -> Result<f32, GridError> {
            let mut world = (f64::from(coord) * f64::from(size)) as f32;
            if !world.is_finite() {
                return Err(GridError::UnrepresentableWorldPosition);
            }
            // A rounded boundary can land just below its tile. Step inward
            // rather than returning a position that maps to the previous tile.
            if world_axis(world, size).map_err(|_| GridError::UnrepresentableWorldPosition)?
                < i64::from(coord)
            {
                world = world.next_up();
            }
            if !world.is_finite()
                || world_axis(world, size).map_err(|_| GridError::UnrepresentableWorldPosition)?
                    != i64::from(coord)
            {
                return Err(GridError::UnrepresentableWorldPosition);
            }
            Ok(world)
        }
        Ok(Vec2::new(
            axis(coord.x, self.tile_size.x)?,
            axis(coord.y, self.tile_size.y)?,
        ))
    }

    /// Converts a world point to its tile coordinate, without checking bounds.
    ///
    /// Tiles include their lower edges and exclude their upper edges.
    pub fn world_to_grid(&self, world: Vec2) -> Result<GridCoord, GridError> {
        fn axis(position: f32, size: f32) -> Result<i32, GridError> {
            i32::try_from(world_axis(position, size)?).map_err(|_| GridError::InvalidWorldPosition)
        }
        // floor, unlike integer truncation, sends negative positions to the
        // tile below zero (for example -0.1 belongs to tile -1).
        Ok(GridCoord::new(
            axis(world.x, self.tile_size.x)?,
            axis(world.y, self.tile_size.y)?,
        ))
    }

    /// Returns the row-major array index for an in-bounds coordinate.
    pub fn index_of(&self, coord: GridCoord) -> Option<usize> {
        if !self.contains(coord) {
            return None;
        }
        let x = (i64::from(coord.x) - i64::from(self.min.x)) as u64;
        let y = (i64::from(coord.y) - i64::from(self.min.y)) as u64;
        // The constructor has already checked that every index fits in usize.
        Some((y * u64::from(self.width) + x) as usize)
    }

    /// Converts an array index back to a coordinate, or `None` if out of bounds.
    pub fn coord_at(&self, index: usize) -> Option<GridCoord> {
        if index >= self.len {
            return None;
        }
        let width = self.width as usize;
        Some(GridCoord::new(
            (i64::from(self.min.x) + (index % width) as i64) as i32,
            (i64::from(self.min.y) + (index / width) as i64) as i32,
        ))
    }

    /// In-bounds cardinal neighbors, in east, north, west, south order.
    /// An out-of-bounds starting coordinate has no neighbors.
    pub fn neighbors4(&self, coord: GridCoord) -> Vec<GridCoord> {
        self.neighbors4_iter(coord).collect()
    }

    /// In-bounds cardinal and diagonal neighbors, counterclockwise from east.
    /// An out-of-bounds starting coordinate has no neighbors.
    pub fn neighbors8(&self, coord: GridCoord) -> Vec<GridCoord> {
        self.neighbors8_iter(coord).collect()
    }

    /// Iterates over cardinal neighbors in the same order as [`Self::neighbors4`]
    /// without allocating a vector.
    pub fn neighbors4_iter(&self, coord: GridCoord) -> impl Iterator<Item = GridCoord> + '_ {
        self.neighbors_iter(coord, &[(1, 0), (0, 1), (-1, 0), (0, -1)])
    }

    /// Iterates over cardinal and diagonal neighbors in the same order as
    /// [`Self::neighbors8`] without allocating a vector.
    pub fn neighbors8_iter(&self, coord: GridCoord) -> impl Iterator<Item = GridCoord> + '_ {
        self.neighbors_iter(
            coord,
            &[
                (1, 0),
                (1, 1),
                (0, 1),
                (-1, 1),
                (-1, 0),
                (-1, -1),
                (0, -1),
                (1, -1),
            ],
        )
    }

    fn neighbors_iter(
        &self,
        coord: GridCoord,
        offsets: &'static [(i32, i32)],
    ) -> impl Iterator<Item = GridCoord> + '_ {
        let valid_start = self.contains(coord);
        offsets.iter().filter_map(move |&(dx, dy)| {
            if !valid_start {
                return None;
            }
            // checked_add keeps coordinates at i32's edges from wrapping.
            let neighbor = GridCoord::new(coord.x.checked_add(dx)?, coord.y.checked_add(dy)?);
            self.contains(neighbor).then_some(neighbor)
        })
    }
}

// Divide the represented f32 values as integers so a quotient just below a
// large integer cannot round up before we apply floor.
fn world_axis(position: f32, size: f32) -> Result<i64, GridError> {
    if !position.is_finite() {
        return Err(GridError::InvalidWorldPosition);
    }
    fn parts(value: f32) -> (u32, i32) {
        let bits = value.to_bits();
        let exponent = (bits >> 23) & 0xff;
        let fraction = bits & 0x7f_ffff;
        if exponent == 0 {
            (fraction, -149)
        } else {
            (fraction | (1 << 23), exponent as i32 - 150)
        }
    }
    let (numerator, numerator_exp) = parts(position);
    if numerator == 0 {
        return Ok(0);
    }
    let (denominator, denominator_exp) = parts(size);
    let shift = numerator_exp - denominator_exp;
    let (quotient, remainder) = if shift >= 0 {
        if shift > 103 {
            return Err(GridError::InvalidWorldPosition);
        }
        let scaled = u128::from(numerator) << shift;
        (
            scaled / u128::from(denominator),
            scaled % u128::from(denominator) != 0,
        )
    } else if shift <= -24 {
        // Even the largest f32 significand is smaller than this divisor.
        (0, true)
    } else {
        let divisor = u128::from(denominator) << (-shift);
        (
            u128::from(numerator) / divisor,
            u128::from(numerator) % divisor != 0,
        )
    };
    if position.is_sign_negative() {
        let magnitude = quotient + u128::from(remainder);
        if magnitude == (1_u128 << 63) {
            Ok(i64::MIN)
        } else {
            i64::try_from(magnitude)
                .map(|value| -value)
                .map_err(|_| GridError::InvalidWorldPosition)
        }
    } else {
        i64::try_from(quotient).map_err(|_| GridError::InvalidWorldPosition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_use_floor_and_round_trip_fractional_tile_boundaries() {
        let grid = Grid::new(GridCoord::new(-3, -2), 5, 4, Vec2::new(0.1, 2.5)).unwrap();
        assert_eq!(
            grid.world_to_grid(Vec2::new(-0.001, -0.001)).unwrap(),
            GridCoord::new(-1, -1)
        );
        assert_eq!(
            grid.world_to_grid(Vec2::new(0.0, 2.5)).unwrap(),
            GridCoord::new(0, 1)
        );
        assert_eq!(
            grid.world_to_grid(Vec2::new(0.1_f32.next_down(), 0.0))
                .unwrap(),
            GridCoord::new(0, 0)
        );
        for x in -20..=20 {
            for y in -4..=4 {
                let coord = GridCoord::new(x, y);
                assert_eq!(
                    grid.world_to_grid(grid.grid_to_world(coord).unwrap())
                        .unwrap(),
                    coord
                );
            }
        }
        assert_eq!(
            grid.grid_to_world(GridCoord::new(-2, 1)).unwrap(),
            Vec2::new(-0.2, 2.5)
        );
    }

    #[test]
    fn large_positions_do_not_round_into_the_next_tile() {
        let grid = Grid::new(GridCoord::new(0, 0), 1, 1, Vec2::new(12_879_485.0, 1.0)).unwrap();
        let x = 9_429_143.0_f32 * 2.0_f32.powi(31);
        assert_eq!(
            grid.world_to_grid(Vec2::new(x, 0.0)).unwrap().x,
            1_572_184_788
        );
        assert_eq!(
            grid.world_to_grid(Vec2::new(-x, 0.0)).unwrap().x,
            -1_572_184_789
        );
        let smallest = f32::from_bits(1);
        let tiny = Grid::new(GridCoord::new(0, 0), 1, 1, Vec2::splat(smallest)).unwrap();
        assert_eq!(
            tiny.world_to_grid(Vec2::splat(smallest * 2.0)).unwrap(),
            GridCoord::new(2, 2)
        );
        let huge = Grid::new(GridCoord::new(0, 0), 1, 1, Vec2::splat(f32::MAX)).unwrap();
        assert_eq!(
            huge.world_to_grid(Vec2::splat(-smallest)).unwrap(),
            GridCoord::new(-1, -1)
        );
    }

    #[test]
    fn indices_are_bounded_and_rows_run_bottom_to_top() {
        let grid = Grid::new(GridCoord::new(-2, -1), 3, 2, Vec2::new(16.0, 8.0)).unwrap();
        let coords = [
            GridCoord::new(-2, -1),
            GridCoord::new(-1, -1),
            GridCoord::new(0, -1),
            GridCoord::new(-2, 0),
            GridCoord::new(-1, 0),
            GridCoord::new(0, 0),
        ];
        assert_eq!(grid.len(), coords.len());
        for (index, coord) in coords.into_iter().enumerate() {
            assert!(grid.contains(coord));
            assert_eq!(grid.index_of(coord), Some(index));
            assert_eq!(grid.coord_at(index), Some(coord));
        }
        assert!(!grid.contains(GridCoord::new(1, 0)));
        assert_eq!(grid.index_of(GridCoord::new(-3, -1)), None);
        assert_eq!(grid.coord_at(6), None);
        assert_eq!(grid.coord_at(usize::MAX), None);
    }

    #[test]
    fn neighbors_respect_bounds_and_integer_edges() {
        let grid = Grid::new(GridCoord::new(-1, -1), 3, 3, Vec2::ONE).unwrap();
        assert_eq!(
            grid.neighbors4(GridCoord::new(0, 0)),
            vec![
                GridCoord::new(1, 0),
                GridCoord::new(0, 1),
                GridCoord::new(-1, 0),
                GridCoord::new(0, -1),
            ]
        );
        assert_eq!(grid.neighbors8(GridCoord::new(0, 0)).len(), 8);
        assert_eq!(
            grid.neighbors8(GridCoord::new(-1, -1)),
            vec![
                GridCoord::new(0, -1),
                GridCoord::new(0, 0),
                GridCoord::new(-1, 0),
            ]
        );
        assert!(grid.neighbors4(GridCoord::new(-2, -1)).is_empty());
        let edge = Grid::new(GridCoord::new(i32::MAX - 1, i32::MIN), 2, 1, Vec2::ONE).unwrap();
        assert_eq!(
            edge.neighbors8(GridCoord::new(i32::MAX, i32::MIN)),
            vec![GridCoord::new(i32::MAX - 1, i32::MIN)]
        );
        assert_eq!(
            edge.neighbors8_iter(GridCoord::new(i32::MAX, i32::MIN))
                .collect::<Vec<_>>(),
            vec![GridCoord::new(i32::MAX - 1, i32::MIN)]
        );
        assert_eq!(
            grid.neighbors4_iter(GridCoord::new(0, 0))
                .collect::<Vec<_>>(),
            vec![
                GridCoord::new(1, 0),
                GridCoord::new(0, 1),
                GridCoord::new(-1, 0),
                GridCoord::new(0, -1)
            ]
        );
        assert_eq!(grid.neighbors8_iter(GridCoord::new(-2, -1)).count(), 0);
    }

    #[test]
    fn rejects_invalid_and_unrepresentable_values() {
        assert!(matches!(
            Grid::new(GridCoord::new(0, 0), 0, 1, Vec2::ONE),
            Err(GridError::InvalidBounds)
        ));
        assert!(matches!(
            Grid::new(GridCoord::new(i32::MAX, 0), 2, 1, Vec2::ONE),
            Err(GridError::InvalidBounds)
        ));
        for size in [
            Vec2::ZERO,
            Vec2::new(-1.0, 1.0),
            Vec2::splat(f32::NAN),
            Vec2::splat(f32::INFINITY),
        ] {
            assert!(matches!(
                Grid::new(GridCoord::new(0, 0), 1, 1, size),
                Err(GridError::InvalidTileSize)
            ));
        }
        let grid = Grid::new(GridCoord::new(0, 0), 1, 1, Vec2::ONE).unwrap();
        assert_eq!(
            grid.world_to_grid(Vec2::splat(f32::NAN)),
            Err(GridError::InvalidWorldPosition)
        );
        assert_eq!(
            grid.world_to_grid(Vec2::splat(f32::MAX)),
            Err(GridError::InvalidWorldPosition)
        );
        assert_eq!(
            grid.grid_to_world(GridCoord::new(16_777_217, 0)),
            Err(GridError::UnrepresentableWorldPosition)
        );
        assert_eq!(
            grid.world_to_grid(grid.grid_to_world(GridCoord::new(i32::MIN, 0)).unwrap()),
            Ok(GridCoord::new(i32::MIN, 0))
        );
    }
}
