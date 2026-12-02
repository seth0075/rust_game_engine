use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use rust_game_engine::{Grid, GridCoord, Tilemap, World};

use super::NavError;
use crate::{ObjectCollision, ObjectRegistry, WorldObject};

/// Search strategy. Breadth-first search minimizes steps, not traversal cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavAlgorithm {
    /// Fewest steps, ignoring traversal costs.
    BreadthFirst,
    /// Lowest total traversal cost.
    Dijkstra,
    /// Lowest cost using an admissible distance heuristic.
    AStar,
}

/// A route including both its start and destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavPath {
    /// Tiles in travel order.
    pub tiles: Vec<GridCoord>,
    /// Sum of the costs of entered tiles.
    pub cost: u64,
}

/// A bounded navigation grid. Tile collision and object blockers are tracked
/// separately so refreshing objects never erases terrain or custom costs.
#[derive(Debug, Clone)]
pub struct NavGrid {
    grid: Grid,
    terrain_blocked: Vec<bool>,
    object_blocked: Vec<bool>,
    costs: Vec<u32>,
}

impl NavGrid {
    /// Starts with every tile walkable and a cost of one.
    pub fn new(grid: Grid) -> Self {
        let len = grid.len();
        Self {
            grid,
            terrain_blocked: vec![false; len],
            object_blocked: vec![false; len],
            costs: vec![1; len],
        }
    }

    /// Builds a navigation grid from all solid layers of a tilemap.
    pub fn from_tilemap(map: &Tilemap) -> Self {
        let mut nav = Self::new(map.grid().clone());
        nav.refresh_tiles(map).expect("same grid");
        nav
    }

    /// Re-reads collision after tile changes. The map must use the same grid.
    pub fn refresh_tiles(&mut self, map: &Tilemap) -> Result<(), NavError> {
        if self.grid != *map.grid() {
            return Err(NavError::GridMismatch);
        }
        for (index, blocked) in self.terrain_blocked.iter_mut().enumerate() {
            *blocked = map.is_solid(self.grid.coord_at(index).expect("valid index"));
        }
        Ok(())
    }

    /// Rebuilds solid object footprints from the live world. Call after
    /// placement, removal, relocation, destruction, or a scene change.
    pub fn refresh_objects(&mut self, world: &World) -> Result<(), NavError> {
        let registry = world.resource::<ObjectRegistry>()?;
        let mut blocked = vec![false; self.grid.len()];
        for entity in world.entities() {
            let Some(object) = world.get::<WorldObject>(entity) else {
                continue;
            };
            let definition = registry
                .get(object.id.as_str())
                .ok_or_else(|| NavError::UnknownObject(object.id.to_string()))?;
            if definition.collision == ObjectCollision::Solid {
                for tile in &object.cells {
                    if let Some(index) = self.grid.index_of(*tile) {
                        blocked[index] = true;
                    }
                }
            }
        }
        self.object_blocked = blocked;
        Ok(())
    }

    /// Coordinate conversion and bounds.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Sets terrain walkability independently of solid objects.
    pub fn set_walkable(&mut self, tile: GridCoord, walkable: bool) -> Result<(), NavError> {
        let index = self.index(tile)?;
        self.terrain_blocked[index] = !walkable;
        Ok(())
    }

    /// Sets the positive cost of entering a tile.
    pub fn set_cost(&mut self, tile: GridCoord, cost: u32) -> Result<(), NavError> {
        let index = self.index(tile)?;
        if cost == 0 {
            return Err(NavError::InvalidCost);
        }
        self.costs[index] = cost;
        Ok(())
    }

    /// Out-of-bounds tiles are not walkable.
    pub fn is_walkable(&self, tile: GridCoord) -> bool {
        self.grid
            .index_of(tile)
            .is_some_and(|i| !self.terrain_blocked[i] && !self.object_blocked[i])
    }

    fn index(&self, tile: GridCoord) -> Result<usize, NavError> {
        self.grid.index_of(tile).ok_or(NavError::OutOfBounds(tile))
    }

    fn neighbors(&self, tile: GridCoord, diagonal: bool) -> Vec<GridCoord> {
        let candidates = if diagonal {
            self.grid.neighbors8(tile)
        } else {
            self.grid.neighbors4(tile)
        };
        candidates
            .into_iter()
            .filter(|next| {
                self.is_walkable(*next)
                    && (next.x == tile.x
                        || next.y == tile.y
                        || (self.is_walkable(GridCoord::new(next.x, tile.y))
                            && self.is_walkable(GridCoord::new(tile.x, next.y))))
            })
            .collect()
    }

    /// Finds a path, or `None` when blocked or unreachable. Both endpoints
    /// must lie inside the grid. Diagonals cost the entered tile's cost.
    pub fn find_path(
        &self,
        start: GridCoord,
        goal: GridCoord,
        algorithm: NavAlgorithm,
        diagonal: bool,
    ) -> Result<Option<NavPath>, NavError> {
        let start_index = self.index(start)?;
        let goal_index = self.index(goal)?;
        if !self.is_walkable(start) || !self.is_walkable(goal) {
            return Ok(None);
        }
        let mut distances = vec![u64::MAX; self.grid.len()];
        let mut previous = vec![None; self.grid.len()];
        distances[start_index] = 0;
        if algorithm == NavAlgorithm::BreadthFirst {
            let mut queue = VecDeque::from([start_index]);
            while let Some(index) = queue.pop_front() {
                if index == goal_index {
                    break;
                }
                let tile = self.grid.coord_at(index).expect("valid index");
                for next in self.neighbors(tile, diagonal) {
                    let next_index = self.index(next)?;
                    if distances[next_index] == u64::MAX {
                        distances[next_index] = distances[index] + 1;
                        previous[next_index] = Some(index);
                        queue.push_back(next_index);
                    }
                }
            }
        } else {
            // Reverse makes the standard max-heap pop the smallest score first.
            let mut queue = BinaryHeap::from([Reverse((0_u64, 0_u64, start_index))]);
            let minimum_cost = u64::from(*self.costs.iter().min().expect("nonempty grid"));
            while let Some(Reverse((_, distance, index))) = queue.pop() {
                if distance != distances[index] {
                    continue;
                }
                if index == goal_index {
                    break;
                }
                let tile = self.grid.coord_at(index).expect("valid index");
                for next in self.neighbors(tile, diagonal) {
                    let next_index = self.index(next)?;
                    let Some(candidate) = distance.checked_add(u64::from(self.costs[next_index]))
                    else {
                        continue;
                    };
                    if candidate < distances[next_index] {
                        distances[next_index] = candidate;
                        previous[next_index] = Some(index);
                        let heuristic = if algorithm == NavAlgorithm::AStar {
                            let dx = u64::from(next.x.abs_diff(goal.x));
                            let dy = u64::from(next.y.abs_diff(goal.y));
                            // With equal diagonal and cardinal costs, Chebyshev
                            // distance is admissible; Manhattan would overestimate.
                            (if diagonal { dx.max(dy) } else { dx + dy })
                                .saturating_mul(minimum_cost)
                        } else {
                            0
                        };
                        queue.push(Reverse((
                            candidate.saturating_add(heuristic),
                            candidate,
                            next_index,
                        )));
                    }
                }
            }
        }
        if distances[goal_index] == u64::MAX {
            return Ok(None);
        }
        let mut indices = vec![goal_index];
        while *indices.last().expect("nonempty") != start_index {
            indices.push(previous[*indices.last().expect("nonempty")].expect("reachable path"));
        }
        indices.reverse();
        let cost = indices.iter().skip(1).try_fold(0_u64, |total, &i| {
            total
                .checked_add(u64::from(self.costs[i]))
                .ok_or(NavError::CostOverflow)
        })?;
        Ok(Some(NavPath {
            tiles: indices
                .into_iter()
                .map(|i| self.grid.coord_at(i).expect("valid index"))
                .collect(),
            cost,
        }))
    }
}

/// Manhattan distance without overflow at extreme i32 coordinates.
pub fn manhattan_distance(a: GridCoord, b: GridCoord) -> u64 {
    u64::from(a.x.abs_diff(b.x)) + u64::from(a.y.abs_diff(b.y))
}
