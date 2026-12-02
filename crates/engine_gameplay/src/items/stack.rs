//! Item stacks: the instances players actually carry.

use serde::{Deserialize, Serialize};

use super::{ItemError, ItemId, ItemRegistry, Properties, PropertyValue};

/// Identifies one specific instance of a unique item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct UniqueId(pub(super) u64);

impl UniqueId {
    /// The raw number, for display or saving.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// A quantity of one kind of item, with optional per-instance data.
///
/// A stack refers to its [`ItemDefinition`](super::ItemDefinition) by id
/// rather than copying it, so the definition stays the single source of
/// truth. Create stacks with [`ItemRegistry::create_stack`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemStack {
    pub(super) item: ItemId,
    pub(super) quantity: u32,
    pub(super) metadata: Properties,
    pub(super) unique_id: Option<UniqueId>,
}

impl ItemStack {
    /// The item this stack holds.
    pub fn item(&self) -> &ItemId {
        &self.item
    }

    /// How many items are in the stack.
    pub fn quantity(&self) -> u32 {
        self.quantity
    }

    /// Whether the stack holds nothing and should be discarded.
    pub fn is_empty(&self) -> bool {
        self.quantity == 0
    }

    /// Per-instance data (durability, quality, a custom name, ...).
    pub fn metadata(&self) -> &Properties {
        &self.metadata
    }

    /// Sets one metadata value. Stacks with different metadata do not merge.
    pub fn set_metadata(&mut self, key: &str, value: impl Into<PropertyValue>) {
        self.metadata.insert(key.to_owned(), value.into());
    }

    /// The instance id, for unique items.
    pub fn unique_id(&self) -> Option<UniqueId> {
        self.unique_id
    }

    /// How many more items fit, according to the definition.
    pub fn space_left(&self, registry: &ItemRegistry) -> u32 {
        registry.get(self.item.as_str()).map_or(0, |definition| {
            definition.max_stack.saturating_sub(self.quantity)
        })
    }

    /// Whether `other` could be merged into this stack: same item, same
    /// metadata, neither unique, and the item stacks at all.
    pub fn can_stack_with(&self, other: &ItemStack, registry: &ItemRegistry) -> bool {
        self.item == other.item
            && self.unique_id.is_none()
            && other.unique_id.is_none()
            && self.metadata == other.metadata
            && registry
                .get(self.item.as_str())
                .is_some_and(|definition| definition.max_stack > 1)
    }

    /// Moves as much of `other` into this stack as fits.
    ///
    /// Returns what did not fit, or `None` if everything merged.
    pub fn merge(
        &mut self,
        mut other: ItemStack,
        registry: &ItemRegistry,
    ) -> Result<Option<ItemStack>, ItemError> {
        if !self.can_stack_with(&other, registry) {
            return Err(ItemError::CannotStack(self.item.clone()));
        }
        let moved = self.space_left(registry).min(other.quantity);
        self.quantity += moved;
        other.quantity -= moved;
        Ok((!other.is_empty()).then_some(other))
    }

    /// Splits `count` items off into a new stack.
    pub fn split(&mut self, count: u32) -> Result<ItemStack, ItemError> {
        if self.unique_id.is_some() {
            return Err(ItemError::CannotSplit(self.item.clone()));
        }
        if count == 0 || count > self.quantity {
            return Err(ItemError::InvalidQuantity {
                item: self.item.clone(),
                quantity: count,
                max: self.quantity,
            });
        }
        self.quantity -= count;
        let mut part = self.clone();
        part.quantity = count;
        Ok(part)
    }

    // One item of this stack, keeping its unique id and metadata. Used when
    // an item is equipped from a larger stack.
    pub(super) fn single(&self) -> ItemStack {
        let mut one = self.clone();
        one.quantity = 1;
        one
    }

    pub(super) fn take_one(&mut self) {
        self.quantity = self.quantity.saturating_sub(1);
    }
}
