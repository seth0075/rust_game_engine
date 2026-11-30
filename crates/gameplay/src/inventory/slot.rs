//! Inventory slots: one place that holds at most one stack.

use serde::{Deserialize, Serialize};

use super::InventoryError;
use crate::items::{ItemAction, ItemCategory, ItemDefinition, ItemId, ItemRegistry, ItemStack};

/// Which items a slot accepts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotRestriction {
    /// Anything.
    #[default]
    Any,
    /// Only items of this category.
    Category(ItemCategory),
    /// Only items with this tag.
    Tag(String),
    /// Only items whose `equip` action names this slot (for example `"head"`).
    EquipSlot(String),
}

/// What [`Inventory::move_stack`](super::Inventory::move_stack) did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    /// The source was empty, or the destination was full of the same item.
    Nothing,
    /// The whole stack moved into an empty slot.
    Moved,
    /// This many items were merged into the destination's stack.
    Merged(u32),
    /// The two stacks traded places.
    Swapped,
}

/// A single inventory position: empty, or holding one [`ItemStack`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    // `pub(super)` lets sibling modules in `inventory` read and write the
    // fields, while code outside the module still has to use the methods.
    #[serde(default)]
    pub(super) stack: Option<ItemStack>,
    #[serde(default)]
    pub(super) restriction: SlotRestriction,
}

impl Slot {
    /// An empty slot that accepts anything.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty slot with a restriction.
    pub fn restricted(restriction: SlotRestriction) -> Self {
        Self {
            stack: None,
            restriction,
        }
    }

    /// The stack in the slot, if occupied.
    pub fn stack(&self) -> Option<&ItemStack> {
        self.stack.as_ref()
    }

    /// Whether nothing is in the slot.
    pub fn is_empty(&self) -> bool {
        self.stack.is_none()
    }

    /// Whether a stack is in the slot.
    pub fn is_occupied(&self) -> bool {
        self.stack.is_some()
    }

    /// The slot's restriction.
    pub fn restriction(&self) -> &SlotRestriction {
        &self.restriction
    }

    /// Whether the slot allows this kind of item (ignoring what it holds).
    pub fn accepts(&self, definition: &ItemDefinition) -> bool {
        match &self.restriction {
            SlotRestriction::Any => true,
            SlotRestriction::Category(category) => definition.category == *category,
            SlotRestriction::Tag(tag) => definition.has_tag(tag),
            SlotRestriction::EquipSlot(name) => {
                matches!(&definition.action, Some(ItemAction::Equip { slot }) if slot == name)
            }
        }
    }

    // Whether the slot allows the stack's item; unknown items are refused.
    pub(super) fn accepts_stack(&self, stack: &ItemStack, registry: &ItemRegistry) -> bool {
        registry
            .get(stack.item().as_str())
            .is_some_and(|definition| self.accepts(definition))
    }
}

fn restricted(item: &ItemId) -> InventoryError {
    InventoryError::Restricted { item: item.clone() }
}

/// Moves the stack in `from` into `to`: into an empty slot, merged into a
/// matching stack, or swapped with a different one. Nothing changes if a
/// restriction forbids it.
pub(super) fn move_slots(
    from: &mut Slot,
    to: &mut Slot,
    registry: &ItemRegistry,
) -> Result<MoveOutcome, InventoryError> {
    let Some(moving) = from.stack.as_ref() else {
        return Ok(MoveOutcome::Nothing);
    };
    if !to.accepts_stack(moving, registry) {
        return Err(restricted(moving.item()));
    }
    let Some(resident) = to.stack.as_ref() else {
        to.stack = from.stack.take();
        return Ok(MoveOutcome::Moved);
    };
    if resident.can_stack_with(moving, registry) {
        if resident.space_left(registry) == 0 {
            return Ok(MoveOutcome::Nothing);
        }
        let incoming = from.stack.take().expect("checked above");
        let before = incoming.quantity();
        // `?` cannot fail here: `can_stack_with` was true.
        let leftover = to
            .stack
            .as_mut()
            .expect("checked above")
            .merge(incoming, registry)?;
        let remaining = leftover.as_ref().map_or(0, ItemStack::quantity);
        from.stack = leftover;
        return Ok(MoveOutcome::Merged(before - remaining));
    }
    if !from.accepts_stack(resident, registry) {
        return Err(restricted(resident.item()));
    }
    std::mem::swap(&mut from.stack, &mut to.stack);
    Ok(MoveOutcome::Swapped)
}
