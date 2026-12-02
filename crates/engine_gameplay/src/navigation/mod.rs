//! Grid navigation and host-driven travel between maps.

mod follower;
mod grid;
mod maps;
#[cfg(test)]
mod tests;

pub use follower::{PathFollower, PathStatus, follow_path};
pub use grid::{NavAlgorithm, NavGrid, NavPath, manhattan_distance};
pub use maps::{MapConnection, MapGraph, MapRoute, MapTravel, TravelLocation};

/// Errors configuring or using navigation.
#[derive(Debug, thiserror::Error)]
pub enum NavError {
    /// A coordinate is not in the navigation grid.
    #[error("navigation tile ({}, {}) is outside the grid", .0.x, .0.y)]
    OutOfBounds(rust_game_engine::GridCoord),
    /// Costs must be nonzero.
    #[error("navigation cost must be greater than zero")]
    InvalidCost,
    /// The map and navigation grid use different bounds or tile sizes.
    #[error("tilemap does not use this navigation grid")]
    GridMismatch,
    /// The total route cost exceeded the supported range.
    #[error("navigation path cost overflowed")]
    CostOverflow,
    /// A world object refers to a missing definition.
    #[error("unknown world object {0:?}")]
    UnknownObject(String),
    /// Position or movement parameters are invalid.
    #[error("navigation position and movement parameters must be finite and valid")]
    InvalidMovement,
    /// A connection must have named maps and a positive travel duration.
    #[error("map connections need nonempty map names and positive travel time")]
    InvalidConnection,
    /// The route does not begin at the traveler's current map and tile.
    #[error("route does not begin at the traveler's current map and tile")]
    InvalidRoute,
    /// The traveler is missing a required component.
    #[error("navigation entity {entity:?} is missing {component}")]
    MissingComponent {
        /// Entity being updated.
        entity: rust_game_engine::Entity,
        /// Missing component.
        component: &'static str,
    },
    /// Grid coordinate conversion failed.
    #[error(transparent)]
    Grid(#[from] rust_game_engine::GridError),
    /// An ECS resource is absent or borrowed.
    #[error(transparent)]
    Resource(#[from] rust_game_engine::ResourceError),
    /// Character movement input was invalid.
    #[error(transparent)]
    Movement(#[from] rust_game_engine::MovementError),
}
