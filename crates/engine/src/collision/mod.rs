//! Collision geometry, tile collision, object collision, and spatial queries.
//!
//! Everything here uses axis-aligned boxes in world units. X increases right
//! and Y increases up, matching the rest of the engine.

use crate::{
    Component, DrawOptions, GraphicsError, GridError, ObjectError, Rectangle, RenderScene, Vec2,
};

mod spatial;
mod tile;
mod world;

pub use spatial::{RayCell, SpatialHash, grid_ray_cells};
pub use tile::{AxisSweep, TileMove, TileRayHit};
pub use world::{CollisionEvent, CollisionEventKind, CollisionWorld, RayHit};

/// Gaps smaller than this are treated as "touching". It absorbs the tiny
/// rounding errors of f32 arithmetic so a box resting on a wall can slide along it.
pub(crate) const EPSILON: f32 = 1e-4;

/// Errors produced by collision shapes, queries, and worlds.
#[derive(Debug, thiserror::Error)]
pub enum CollisionError {
    /// A box or collider is nonfinite or has a nonpositive size.
    #[error("collision shapes must be finite with positive size")]
    InvalidShape,
    /// A movement distance is nonfinite.
    #[error("movement distances must be finite")]
    InvalidMovement,
    /// A ray origin, direction, or length is invalid (the direction must be nonzero).
    #[error("rays need a finite origin, a nonzero finite direction, and a finite length")]
    InvalidRay,
    /// The ray would visit more cells than the engine is willing to track.
    #[error("ray visits too many grid cells")]
    RayTooLong,
    /// A spatial hash cell size or query radius is not positive and finite.
    #[error("cell sizes and radii must be finite and positive")]
    InvalidSize,
    /// A shape covers too many spatial hash cells.
    #[error("shape covers too many spatial hash cells")]
    ShapeTooLarge,
    /// A grid conversion failed.
    #[error("grid error: {0}")]
    Grid(#[from] GridError),
    /// An object transform could not be resolved.
    #[error("object error: {0}")]
    Object(#[from] ObjectError),
    /// A debug shape could not be submitted for drawing.
    #[error("graphics error: {0}")]
    Graphics(#[from] GraphicsError),
}

/// A coordinate axis, used for axis-separated movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Movement along X.
    Horizontal,
    /// Movement along Y.
    Vertical,
}

impl Axis {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
        }
    }

    pub(crate) fn other(self) -> usize {
        1 - self.index()
    }
}

/// An axis-aligned bounding box (AABB): a rectangle that is never rotated.
///
/// Boxes include their minimum edges and exclude their maximum edges, the same
/// convention tiles use, so boxes that merely touch do not overlap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    min: Vec2,
    max: Vec2,
}

impl Aabb {
    /// Creates a box from two corners. Both dimensions must be positive.
    pub fn new(min: Vec2, max: Vec2) -> Result<Self, CollisionError> {
        if !min.is_finite() || !max.is_finite() || max.x <= min.x || max.y <= min.y {
            return Err(CollisionError::InvalidShape);
        }
        Ok(Self { min, max })
    }

    /// Creates a box from its center and full width and height.
    pub fn from_center_size(center: Vec2, size: Vec2) -> Result<Self, CollisionError> {
        Self::new(center - size * 0.5, center + size * 0.5)
    }

    /// Lower-left corner.
    pub fn min(&self) -> Vec2 {
        self.min
    }

    /// Upper-right corner.
    pub fn max(&self) -> Vec2 {
        self.max
    }

    /// Center point.
    pub fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }

    /// Width and height.
    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    /// Returns whether two boxes share interior area. Touching edges do not count.
    pub fn intersects(&self, other: &Aabb) -> bool {
        self.min.x < other.max.x
            && other.min.x < self.max.x
            && self.min.y < other.max.y
            && other.min.y < self.max.y
    }

    /// Returns whether a point is inside. Minimum edges are inside, maximum edges are not.
    pub fn contains_point(&self, point: Vec2) -> bool {
        point.x >= self.min.x
            && point.x < self.max.x
            && point.y >= self.min.y
            && point.y < self.max.y
    }

    /// Returns the point inside or on this box that is nearest to `point`.
    pub fn closest_point(&self, point: Vec2) -> Vec2 {
        point.clamp(self.min, self.max)
    }

    /// Returns this box moved by `delta`.
    pub fn translated(&self, delta: Vec2) -> Result<Self, CollisionError> {
        if !delta.is_finite() {
            return Err(CollisionError::InvalidMovement);
        }
        Self::new(self.min + delta, self.max + delta)
    }

    /// Returns the smallest box containing this box before and after moving by `delta`.
    pub fn swept(&self, delta: Vec2) -> Result<Self, CollisionError> {
        let moved = self.translated(delta)?;
        Self::new(self.min.min(moved.min), self.max.max(moved.max))
    }

    /// Queues this box's outline for drawing, for debugging.
    pub fn draw_debug(
        &self,
        scene: &mut RenderScene,
        color: [f32; 4],
        options: DrawOptions,
    ) -> Result<(), CollisionError> {
        scene.draw_rectangle_outline(
            Rectangle {
                position: self.center().to_array(),
                size: self.size().to_array(),
                rotation: 0.0,
            },
            1.0,
            color,
            options,
        )?;
        Ok(())
    }
}

/// Whether a collider can move. Two static colliders never collide with each other.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// Walls, scenery, and zones that never move.
    Static,
    /// Anything that may move, such as characters.
    #[default]
    Dynamic,
}

/// A box attached to a game object.
///
/// The box's center sits at the object's world position plus `offset`. It
/// ignores the object's rotation and scale, so it always stays axis-aligned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    /// Center of the box relative to the object's world position.
    pub offset: Vec2,
    /// Full width and height of the box.
    pub size: Vec2,
    /// Static or dynamic.
    pub body: BodyKind,
    /// Bit mask of the layers this collider belongs to (bit 0 is layer 0, and so on).
    pub layers: u32,
    /// Bit mask of the layers this collider is willing to touch.
    pub mask: u32,
    /// Triggers report overlaps as events but are not meant to block movement.
    pub trigger: bool,
}

impl Component for Collider {}

impl Collider {
    /// Creates a dynamic, non-trigger collider on layer 0 that touches every layer.
    pub fn new(offset: Vec2, size: Vec2) -> Result<Self, CollisionError> {
        let collider = Self {
            offset,
            size,
            body: BodyKind::Dynamic,
            layers: 1,
            mask: u32::MAX,
            trigger: false,
        };
        collider.validate()?;
        Ok(collider)
    }

    /// Checks that the offset and size are finite and the size is positive.
    pub fn validate(&self) -> Result<(), CollisionError> {
        if !self.offset.is_finite()
            || !self.size.is_finite()
            || self.size.min_element() <= 0.0
            || !(self.offset + self.size).is_finite()
        {
            return Err(CollisionError::InvalidShape);
        }
        Ok(())
    }

    /// Returns the collider's box for an object at `position`.
    pub fn aabb_at(&self, position: Vec2) -> Result<Aabb, CollisionError> {
        self.validate()?;
        Aabb::from_center_size(position + self.offset, self.size)
    }

    /// Returns whether this collider may touch another, ignoring body kinds.
    /// Each collider's mask must include the other's layers.
    pub fn accepts(&self, other: &Collider) -> bool {
        self.mask & other.layers != 0 && other.mask & self.layers != 0
    }
}

#[cfg(test)]
mod tests;
