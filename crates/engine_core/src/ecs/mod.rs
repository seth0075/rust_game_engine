/// Marker for types that can be attached to entities.
///
/// Implement it with an empty block: `impl Component for Health {}`.
/// `'static` means the type does not borrow temporary data, which lets the
/// world store it with its type erased.
pub trait Component: 'static {}

/// A handle to an entity: an index plus a generation.
///
/// When an entity is destroyed its index can be reused, but the generation
/// counter for that index goes up. A handle kept from before the destruction
/// has the old generation, so it is recognised as stale instead of silently
/// pointing at the new entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
    index: u32,
    generation: u32,
}

impl Entity {
    /// Position of the entity's slot. Reused after destruction.
    pub fn index(self) -> u32 {
        self.index
    }

    /// How many times the slot was reused before this entity.
    pub fn generation(self) -> u32 {
        self.generation
    }
}

/// Errors from entity and component operations.
#[derive(Debug, thiserror::Error)]
pub enum EcsError {
    /// The entity was destroyed or never existed in this world.
    #[error("entity {0:?} does not exist (it was destroyed or belongs to another world)")]
    InvalidEntity(Entity),
    /// A query names a component twice and at least one use is mutable.
    #[error("query accesses component {0} more than once with mutable access")]
    QueryConflict(&'static str),
    /// Every entity index is in use.
    #[error("entity space is exhausted")]
    EntitySpaceExhausted,
}

#[derive(Debug, Clone, Copy)]
struct EntitySlot {
    generation: u32,
    alive: bool,
}

/// Allocates entity handles and recycles their slots.
#[derive(Debug, Default)]
pub struct Entities {
    slots: Vec<EntitySlot>,
    free: Vec<u32>,
    alive: usize,
}

impl Entities {
    /// Creates an empty allocator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Hands out a new entity, reusing a freed slot when one is available.
    pub fn allocate(&mut self) -> Result<Entity, EcsError> {
        let index = if let Some(index) = self.free.pop() {
            index
        } else {
            // u32::MAX is kept unused so it can mark empty slots elsewhere.
            let index = u32::try_from(self.slots.len())
                .ok()
                .filter(|index| *index != u32::MAX)
                .ok_or(EcsError::EntitySpaceExhausted)?;
            self.slots.push(EntitySlot {
                generation: 0,
                alive: false,
            });
            index
        };
        let slot = &mut self.slots[index as usize];
        slot.alive = true;
        self.alive += 1;
        Ok(Entity {
            index,
            generation: slot.generation,
        })
    }

    /// Frees an entity so every handle to it becomes invalid.
    /// Returns false if it was already invalid.
    pub fn free(&mut self, entity: Entity) -> bool {
        if !self.is_alive(entity) {
            return false;
        }
        let slot = &mut self.slots[entity.index as usize];
        slot.alive = false;
        self.alive -= 1;
        // A slot whose generation cannot grow any further is retired rather
        // than reused, so old handles can never become valid again.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(entity.index);
        }
        true
    }

    /// Whether the handle refers to a living entity.
    pub fn is_alive(&self, entity: Entity) -> bool {
        self.slots
            .get(entity.index as usize)
            .is_some_and(|slot| slot.alive && slot.generation == entity.generation)
    }

    /// Number of living entities.
    pub fn len(&self) -> usize {
        self.alive
    }

    /// Whether no entity is alive.
    pub fn is_empty(&self) -> bool {
        self.alive == 0
    }

    /// Iterates over living entities in index order.
    pub fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            slot.alive.then_some(Entity {
                index: index as u32,
                generation: slot.generation,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_with_an_exhausted_generation_is_retired() {
        let mut entities = Entities::new();
        let mut entity = entities.allocate().unwrap();
        entities.slots[0].generation = u32::MAX;
        entity.generation = u32::MAX;
        assert!(entities.free(entity));
        assert!(!entities.is_alive(entity));
        assert_eq!(entities.allocate().unwrap().index(), 1);
    }
}
