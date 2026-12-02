//! The hotbar: a short row of shortcuts to inventory slots, one of which is
//! "active" and is what the use-item key acts on.

use rust_game_engine::{Component, Entity, Input, KeyCode, SystemResult, Vec2, World};

use super::container::Inventory;
use super::ecs::{with_inventory, with_registry};
use super::{InventoryError, InventoryRef};
use crate::items::{ItemStack, UseResult, use_item};

/// Points at slots of the entity's [`Inventory`]. The hotbar owns no items:
/// slot `n` of the hotbar *is* inventory slot `slots[n]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotbar {
    slots: Vec<usize>,
    active: usize,
}

impl Component for Hotbar {}

impl Hotbar {
    /// A hotbar over these inventory slots. The first is active.
    pub fn new(slots: Vec<usize>) -> Self {
        Self { slots, active: 0 }
    }

    /// A hotbar over inventory slots `0..count`.
    pub fn first(count: usize) -> Self {
        Self::new((0..count).collect())
    }

    /// How many hotbar positions there are.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether the hotbar has no positions.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The inventory slots the hotbar points at.
    pub fn slots(&self) -> &[usize] {
        &self.slots
    }

    /// The active hotbar position.
    pub fn active(&self) -> usize {
        self.active
    }

    /// Makes a position active. Positions that do not exist are ignored.
    pub fn select(&mut self, position: usize) {
        if position < self.slots.len() {
            self.active = position;
        }
    }

    /// Moves the selection right, wrapping to the start.
    pub fn select_next(&mut self) {
        if !self.slots.is_empty() {
            self.active = (self.active + 1) % self.slots.len();
        }
    }

    /// Moves the selection left, wrapping to the end.
    pub fn select_previous(&mut self) {
        if !self.slots.is_empty() {
            self.active = (self.active + self.slots.len() - 1) % self.slots.len();
        }
    }

    /// The inventory slot behind the active position.
    pub fn active_slot(&self) -> Option<usize> {
        self.slots.get(self.active).copied()
    }

    /// The stack in the active slot, if any.
    pub fn active_stack<'a>(&self, inventory: &'a Inventory) -> Option<&'a ItemStack> {
        inventory.get(self.active_slot()?)
    }
}

// Number keys 1..9 select positions 0..8 and 0 selects position 9.
const NUMBER_KEYS: [KeyCode; 10] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Digit0,
];

/// What the player asked for this frame: a position to select and/or a
/// scroll direction (negative selects left, positive right).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HotbarInput {
    pub(super) select: Option<usize>,
    pub(super) scroll: i32,
}

impl HotbarInput {
    // Input already used by a UI widget (typing, hovering a panel) is ignored.
    pub(super) fn read(input: &Input) -> Self {
        let select = if input.keyboard_blocked() {
            None
        } else {
            NUMBER_KEYS.iter().position(|key| input.key_pressed(*key))
        };
        let scroll = if input.pointer_blocked() {
            0
        } else {
            // Scrolling up (positive) moves left, like most games.
            let (_, lines) = input.scroll_lines();
            -(lines.signum() as i32) * i32::from(lines != 0.0)
        };
        Self { select, scroll }
    }

    pub(super) fn apply(self, hotbar: &mut Hotbar) {
        if let Some(position) = self.select {
            hotbar.select(position);
        }
        match self.scroll {
            0 => {}
            step if step > 0 => hotbar.select_next(),
            _ => hotbar.select_previous(),
        }
    }
}

/// Applies number keys and the scroll wheel to every [`Hotbar`].
pub(super) fn hotbar_input_system(world: &mut World) -> SystemResult {
    let input = match world.resource::<Input>() {
        Ok(input) => HotbarInput::read(&input),
        // No input resource (for example in a headless test): nothing to do.
        Err(_) => return Ok(()),
    };
    if input == HotbarInput::default() {
        return Ok(());
    }
    world.query_mut::<&mut Hotbar>(|_, hotbar| input.apply(hotbar))?;
    Ok(())
}

/// Uses one item from the user's active hotbar slot.
///
/// A used-up stack empties its slot. An item the use pushes out (such as the
/// previously equipped item) goes back into the slot or elsewhere in the
/// inventory; whatever still does not fit is returned in
/// [`UseResult::returned`] for the caller to drop.
pub fn use_active_item(
    world: &mut World,
    user: Entity,
    target: Option<Vec2>,
) -> Result<UseResult, InventoryError> {
    let slot = world
        .get::<Hotbar>(user)
        .ok_or(InventoryError::MissingHotbar)?
        .active_slot()
        .ok_or(InventoryError::MissingHotbar)?;
    let which = InventoryRef::backpack(user);
    let mut stack = world
        .get::<Inventory>(user)
        .ok_or(InventoryError::MissingInventory(which))?
        .get(slot)
        .cloned()
        .ok_or(InventoryError::EmptySlot(slot))?;

    // Work on a copy: if the use fails, the inventory was never touched.
    let mut result = use_item(world, user, &mut stack, target)?;
    let remaining = if stack.is_empty() { None } else { Some(stack) };
    with_inventory(world, which, |inventory| {
        inventory.set_stack(slot, remaining)
    })??;

    if let Some(pushed_out) = result.returned.take() {
        result.returned = with_registry(world, |world, registry| {
            with_inventory(world, which, |inventory| {
                if inventory.get(slot).is_none() {
                    inventory.add_to_slot(registry, slot, pushed_out)
                } else {
                    inventory.add(registry, pushed_out)
                }
            })
            .and_then(|inner| inner)
        })
        .and_then(|inner| inner)?;
    }
    Ok(result)
}
