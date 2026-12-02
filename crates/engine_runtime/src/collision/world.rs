use std::collections::{BTreeMap, BTreeSet};

use super::spatial::ray_aabb;
use super::{Aabb, BodyKind, Collider, CollisionError, SpatialHash, grid_ray_cells};
use crate::{DrawOptions, Entity, ObjectError, RenderScene, Vec2, World};

/// Whether two colliders started or stopped overlapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionEventKind {
    /// The pair overlapped this update but not the previous one.
    Enter,
    /// The pair overlapped the previous update but not this one (or an object was destroyed).
    Exit,
}

/// A change in whether two objects overlap. `a` is always the smaller ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollisionEvent {
    /// Enter or exit.
    pub kind: CollisionEventKind,
    /// First object of the pair.
    pub a: Entity,
    /// Second object of the pair.
    pub b: Entity,
    /// Whether either collider is a trigger.
    pub trigger: bool,
}

/// The nearest object struck by a ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// Struck object.
    pub object: Entity,
    /// Distance from the ray origin.
    pub distance: f32,
    /// World position where the ray meets the object.
    pub point: Vec2,
    /// Surface normal, or zero if the ray started inside the box.
    pub normal: Vec2,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    collider: Collider,
    aabb: Aabb,
}

/// Tracks the colliders of a [`World`], detects overlaps between them,
/// and answers spatial queries.
///
/// Call [`update`](Self::update) after objects move. Queries and debug drawing
/// reflect the state at the last update. Hidden objects still collide, since
/// visibility only affects drawing.
#[derive(Debug)]
pub struct CollisionWorld {
    hash: SpatialHash,
    entries: BTreeMap<Entity, Entry>,
    // The value records whether the pair involved a trigger, so exit events
    // can still report it after an object has been destroyed.
    contacts: BTreeMap<(Entity, Entity), bool>,
}

impl CollisionWorld {
    /// Creates an empty world. `cell_size` tunes the broad phase; pick roughly
    /// the size of a typical collider.
    pub fn new(cell_size: f32) -> Result<Self, CollisionError> {
        Ok(Self {
            hash: SpatialHash::new(cell_size)?,
            entries: BTreeMap::new(),
            contacts: BTreeMap::new(),
        })
    }

    /// Re-reads every object's collider and position, then reports which pairs
    /// began or stopped overlapping since the previous update.
    ///
    /// Pairs are only tested when the spatial hash says they share a cell
    /// (the broad phase), when at least one is dynamic, and when each
    /// collider's mask includes the other's layers.
    pub fn update(&mut self, objects: &World) -> Result<Vec<CollisionEvent>, CollisionError> {
        let mut entries = BTreeMap::new();
        let mut hash = std::mem::replace(&mut self.hash, SpatialHash::new(1.0)?);
        hash.clear();
        let result = (|| {
            let mut colliders = Vec::new();
            objects
                .query::<&Collider>(|id, collider| colliders.push((id, *collider)))
                .map_err(ObjectError::from)?;
            for (id, collider) in colliders {
                let position = objects
                    .world_transform(id)?
                    .transform_point3(glam::Vec3::ZERO)
                    .truncate();
                let aabb = collider.aabb_at(position)?;
                hash.insert(id, &aabb)?;
                entries.insert(id, Entry { collider, aabb });
            }
            Ok::<_, CollisionError>(())
        })();
        self.hash = hash;
        if let Err(error) = result {
            // Never leave a half-built hash that disagrees with the entries.
            self.hash.clear();
            self.entries.clear();
            return Err(error);
        }

        let mut contacts = BTreeMap::new();
        for (&id, entry) in &entries {
            for other_id in self.hash.query(&entry.aabb)? {
                if other_id <= id {
                    continue;
                }
                let other = &entries[&other_id];
                let both_static = entry.collider.body == BodyKind::Static
                    && other.collider.body == BodyKind::Static;
                if !both_static
                    && entry.collider.accepts(&other.collider)
                    && entry.aabb.intersects(&other.aabb)
                {
                    contacts.insert(
                        (id, other_id),
                        entry.collider.trigger || other.collider.trigger,
                    );
                }
            }
        }

        let mut events = Vec::new();
        for (&(a, b), &trigger) in &self.contacts {
            if !contacts.contains_key(&(a, b)) {
                events.push(CollisionEvent {
                    kind: CollisionEventKind::Exit,
                    a,
                    b,
                    trigger,
                });
            }
        }
        for (&(a, b), &trigger) in &contacts {
            if !self.contacts.contains_key(&(a, b)) {
                events.push(CollisionEvent {
                    kind: CollisionEventKind::Enter,
                    a,
                    b,
                    trigger,
                });
            }
        }
        self.entries = entries;
        self.contacts = contacts;
        Ok(events)
    }

    /// Returns an object's box as of the last update.
    pub fn aabb(&self, id: Entity) -> Option<Aabb> {
        self.entries.get(&id).map(|entry| entry.aabb)
    }

    /// Returns whether two objects overlapped at the last update.
    pub fn is_touching(&self, a: Entity, b: Entity) -> bool {
        self.contacts.contains_key(&(a.min(b), a.max(b)))
    }

    /// Lists the objects overlapping `id` at the last update, in ID order.
    pub fn touching(&self, id: Entity) -> Vec<Entity> {
        self.contacts
            .keys()
            .filter_map(|&(a, b)| match (a == id, b == id) {
                (true, _) => Some(b),
                (_, true) => Some(a),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Lists objects whose boxes overlap `rect` and whose layers match `mask`.
    pub fn query_rect(&self, rect: &Aabb, mask: u32) -> Result<Vec<Entity>, CollisionError> {
        Ok(self
            .hash
            .query(rect)?
            .into_iter()
            .filter(|id| {
                let entry = &self.entries[id];
                entry.collider.layers & mask != 0 && entry.aabb.intersects(rect)
            })
            .collect())
    }

    /// Lists objects whose boxes come within `radius` of `center` and whose
    /// layers match `mask`.
    pub fn query_radius(
        &self,
        center: Vec2,
        radius: f32,
        mask: u32,
    ) -> Result<Vec<Entity>, CollisionError> {
        if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return Err(CollisionError::InvalidSize);
        }
        // The circle's bounding square finds candidates; exact distance decides.
        let square = Aabb::from_center_size(center, Vec2::splat(radius * 2.0))?;
        Ok(self
            .hash
            .query(&square)?
            .into_iter()
            .filter(|id| {
                let entry = &self.entries[id];
                entry.collider.layers & mask != 0
                    && entry.aabb.closest_point(center).distance_squared(center) <= radius * radius
            })
            .collect())
    }

    /// Casts a ray and returns the nearest object whose layers match `mask`.
    ///
    /// The ray walks the spatial hash cell by cell (grid ray traversal), so
    /// only objects near the ray are tested, and it stops as soon as no
    /// closer hit is possible.
    pub fn raycast(
        &self,
        origin: Vec2,
        direction: Vec2,
        max_distance: f32,
        mask: u32,
    ) -> Result<Option<RayHit>, CollisionError> {
        let cells = grid_ray_cells(
            origin,
            direction,
            max_distance,
            Vec2::splat(self.hash.cell_size()),
        )?;
        let direction = direction.normalize();
        let mut best: Option<RayHit> = None;
        for cell in cells {
            if best.is_some_and(|hit| cell.distance > hit.distance) {
                break;
            }
            for &id in self.hash.cell(cell.coord) {
                let entry = &self.entries[&id];
                if entry.collider.layers & mask == 0 {
                    continue;
                }
                let Some((distance, normal)) =
                    ray_aabb(origin, direction, &entry.aabb, max_distance)
                else {
                    continue;
                };
                // Equal distances prefer the lower ID so results are deterministic.
                if best.is_none_or(|hit| (distance, id) < (hit.distance, hit.object)) {
                    best = Some(RayHit {
                        object: id,
                        distance,
                        point: origin + direction * distance,
                        normal,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Queues every collider's outline: blue for static, green for dynamic,
    /// and yellow for triggers.
    pub fn draw_debug(
        &self,
        scene: &mut RenderScene,
        options: DrawOptions,
    ) -> Result<(), CollisionError> {
        for entry in self.entries.values() {
            let color = if entry.collider.trigger {
                [1.0, 0.9, 0.2, 1.0]
            } else if entry.collider.body == BodyKind::Static {
                [0.3, 0.5, 1.0, 1.0]
            } else {
                [0.2, 1.0, 0.3, 1.0]
            };
            entry.aabb.draw_debug(scene, color, options)?;
        }
        Ok(())
    }
}
