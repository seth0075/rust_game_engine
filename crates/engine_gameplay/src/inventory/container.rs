//! The inventory data structure and its operations.
//!
//! Every operation that depends on item rules (stack sizes, slot
//! restrictions) takes the [`ItemRegistry`]. Operations check everything
//! first and only then change slots, so a failed call leaves the inventory
//! exactly as it was.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};

use rust_game_engine::Component;
use serde::{Deserialize, Serialize};

use super::InventoryError;
use super::slot::{MoveOutcome, Slot, SlotRestriction, move_slots};
use crate::items::{ItemDefinition, ItemRegistry, ItemStack};

/// A fixed number of slots holding item stacks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Inventory {
    slots: Vec<Slot>,
    // Slots changed since `drain_changes`. Not saved.
    #[serde(skip)]
    changes: BTreeSet<usize>,
}

// Two inventories are equal when they hold the same things; which slots are
// waiting to be reported is bookkeeping.
impl PartialEq for Inventory {
    fn eq(&self, other: &Self) -> bool {
        self.slots == other.slots
    }
}

impl Component for Inventory {}

// The definition of a stack's item, or an error if the registry lacks it.
fn definition_of<'a>(
    registry: &'a ItemRegistry,
    stack: &ItemStack,
) -> Result<&'a ItemDefinition, InventoryError> {
    registry
        .get(stack.item().as_str())
        .ok_or_else(|| InventoryError::UnknownItem(stack.item().clone()))
}

impl Inventory {
    /// An inventory of `capacity` empty, unrestricted slots.
    pub fn new(capacity: usize) -> Self {
        Self::with_restrictions(vec![SlotRestriction::Any; capacity])
    }

    /// An inventory with one empty slot per restriction.
    pub fn with_restrictions(restrictions: impl IntoIterator<Item = SlotRestriction>) -> Self {
        Self {
            slots: restrictions.into_iter().map(Slot::restricted).collect(),
            changes: BTreeSet::new(),
        }
    }

    // ----- Lookup ----------------------------------------------------------

    /// How many slots there are.
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Every slot, in order.
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// One slot.
    pub fn slot(&self, index: usize) -> Result<&Slot, InventoryError> {
        self.slots.get(index).ok_or(InventoryError::SlotOutOfRange {
            slot: index,
            capacity: self.slots.len(),
        })
    }

    /// The stack in a slot, or `None` if the slot is empty or does not exist.
    pub fn get(&self, index: usize) -> Option<&ItemStack> {
        self.slots.get(index)?.stack()
    }

    /// The occupied slots as `(index, stack)`.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &ItemStack)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| Some((index, slot.stack()?)))
    }

    /// How many slots hold a stack.
    pub fn occupied_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_occupied()).count()
    }

    /// How many slots are empty.
    pub fn empty_count(&self) -> usize {
        self.slots.len() - self.occupied_count()
    }

    /// The first empty slot, whatever its restriction.
    pub fn first_empty(&self) -> Option<usize> {
        self.slots.iter().position(Slot::is_empty)
    }

    /// The first slot holding this item.
    pub fn find(&self, item: &str) -> Option<usize> {
        self.iter()
            .find(|(_, stack)| stack.item().as_str() == item)
            .map(|(index, _)| index)
    }

    /// The total quantity of an item across all slots.
    pub fn count(&self, item: &str) -> u32 {
        self.iter()
            .filter(|(_, stack)| stack.item().as_str() == item)
            .map(|(_, stack)| stack.quantity())
            .sum()
    }

    /// Whether at least `quantity` of the item is held.
    pub fn contains(&self, item: &str, quantity: u32) -> bool {
        self.count(item) >= quantity
    }

    /// How many more items like `stack` (same item and metadata) would fit:
    /// room in matching stacks plus room in empty slots that accept it.
    pub fn available_capacity(&self, registry: &ItemRegistry, stack: &ItemStack) -> u32 {
        let Ok(definition) = definition_of(registry, stack) else {
            return 0;
        };
        let mut room = 0_u32;
        for slot in &self.slots {
            match slot.stack() {
                Some(existing) if existing.can_stack_with(stack, registry) => {
                    room = room.saturating_add(existing.space_left(registry));
                }
                None if slot.accepts(definition) => {
                    room = room.saturating_add(definition.max_stack);
                }
                _ => {}
            }
        }
        room
    }

    /// Whether the whole stack would fit.
    pub fn can_fit(&self, registry: &ItemRegistry, stack: &ItemStack) -> bool {
        self.available_capacity(registry, stack) >= stack.quantity()
    }

    // ----- Change tracking -------------------------------------------------

    fn check(&self, index: usize) -> Result<(), InventoryError> {
        self.slot(index).map(|_| ())
    }

    fn touch(&mut self, index: usize) {
        self.changes.insert(index);
    }

    /// Whether any slot changed since the last [`drain_changes`](Self::drain_changes).
    pub fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }

    /// The slots changed since the last call, in order, and forgets them.
    pub fn drain_changes(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.changes).into_iter().collect()
    }

    // Replaces a slot's contents (used after a stack was used elsewhere).
    pub(super) fn set_stack(
        &mut self,
        index: usize,
        stack: Option<ItemStack>,
    ) -> Result<(), InventoryError> {
        self.check(index)?;
        if self.slots[index].stack != stack {
            self.slots[index].stack = stack;
            self.touch(index);
        }
        Ok(())
    }

    // ----- Adding ----------------------------------------------------------

    /// Adds a stack: tops up matching stacks first, then fills empty slots
    /// that accept the item. Returns what did not fit.
    pub fn add(
        &mut self,
        registry: &ItemRegistry,
        stack: ItemStack,
    ) -> Result<Option<ItemStack>, InventoryError> {
        if stack.is_empty() {
            return Err(InventoryError::EmptyStack);
        }
        let definition = definition_of(registry, &stack)?;
        let max = definition.max_stack;
        let mut remaining = Some(stack);

        for index in 0..self.slots.len() {
            let Some(incoming) = remaining.take() else {
                break;
            };
            match self.slots[index].stack.as_mut() {
                Some(existing)
                    if existing.can_stack_with(&incoming, registry)
                        && existing.space_left(registry) > 0 =>
                {
                    remaining = existing.merge(incoming, registry)?;
                    self.touch(index);
                }
                _ => remaining = Some(incoming),
            }
        }

        for index in 0..self.slots.len() {
            let Some(mut incoming) = remaining.take() else {
                break;
            };
            if self.slots[index].is_occupied() || !self.slots[index].accepts(definition) {
                remaining = Some(incoming);
                continue;
            }
            if incoming.quantity() > max {
                self.slots[index].stack = Some(incoming.split(max)?);
                remaining = Some(incoming);
            } else {
                self.slots[index].stack = Some(incoming);
            }
            self.touch(index);
        }
        Ok(remaining)
    }

    /// Like [`add`](Self::add) but all or nothing: if the whole stack does
    /// not fit, nothing is added and [`InventoryError::NoSpace`] is returned.
    pub fn try_add(
        &mut self,
        registry: &ItemRegistry,
        stack: ItemStack,
    ) -> Result<(), InventoryError> {
        if !self.can_fit(registry, &stack) {
            return Err(InventoryError::NoSpace {
                item: stack.item().clone(),
            });
        }
        self.add(registry, stack).map(|_| ())
    }

    /// Adds to one specific slot: into it if empty, or merged into the
    /// stack there. Returns what did not fit.
    pub fn add_to_slot(
        &mut self,
        registry: &ItemRegistry,
        index: usize,
        mut stack: ItemStack,
    ) -> Result<Option<ItemStack>, InventoryError> {
        self.check(index)?;
        if stack.is_empty() {
            return Err(InventoryError::EmptyStack);
        }
        let definition = definition_of(registry, &stack)?;
        if !self.slots[index].accepts(definition) {
            return Err(InventoryError::Restricted {
                item: stack.item().clone(),
            });
        }
        let leftover = match self.slots[index].stack.as_mut() {
            Some(existing) => existing.merge(stack, registry)?,
            None if stack.quantity() > definition.max_stack => {
                self.slots[index].stack = Some(stack.split(definition.max_stack)?);
                Some(stack)
            }
            None => {
                self.slots[index].stack = Some(stack);
                None
            }
        };
        self.touch(index);
        Ok(leftover)
    }

    // ----- Removing --------------------------------------------------------

    /// Removes `count` items from a slot, or the whole stack for `None`.
    pub fn take(&mut self, index: usize, count: Option<u32>) -> Result<ItemStack, InventoryError> {
        self.check(index)?;
        let Some(stack) = self.slots[index].stack.as_mut() else {
            return Err(InventoryError::EmptySlot(index));
        };
        let taken = match count {
            Some(count) if count < stack.quantity() => stack.split(count)?,
            // Taking everything must not go through `split`, which refuses
            // unique items.
            Some(count) if count > stack.quantity() => {
                return Err(InventoryError::NotEnough {
                    item: stack.item().to_string(),
                    wanted: count,
                    have: stack.quantity(),
                });
            }
            _ => self.slots[index].stack.take().expect("checked above"),
        };
        self.touch(index);
        Ok(taken)
    }

    /// Removes `quantity` of an item, taking from the first slots that hold
    /// it. All or nothing: if there is not enough, nothing is removed.
    pub fn remove_item(
        &mut self,
        item: &str,
        quantity: u32,
    ) -> Result<Vec<ItemStack>, InventoryError> {
        let have = self.count(item);
        if have < quantity {
            return Err(InventoryError::NotEnough {
                item: item.to_owned(),
                wanted: quantity,
                have,
            });
        }
        let mut left = quantity;
        let mut removed = Vec::new();
        for index in 0..self.slots.len() {
            if left == 0 {
                break;
            }
            let Some(stack) = self.slots[index].stack.as_ref() else {
                continue;
            };
            if stack.item().as_str() != item {
                continue;
            }
            let amount = left.min(stack.quantity());
            removed.push(self.take(index, Some(amount))?);
            left -= amount;
        }
        Ok(removed)
    }

    // ----- Rearranging -----------------------------------------------------

    /// Trades the contents of two slots. Both slots' restrictions must accept
    /// what they would receive.
    pub fn swap(
        &mut self,
        registry: &ItemRegistry,
        a: usize,
        b: usize,
    ) -> Result<(), InventoryError> {
        self.check(a)?;
        self.check(b)?;
        if a == b {
            return Ok(());
        }
        for (from, to) in [(a, b), (b, a)] {
            if let Some(stack) = self.slots[from].stack()
                && !self.slots[to].accepts_stack(stack, registry)
            {
                return Err(InventoryError::Restricted {
                    item: stack.item().clone(),
                });
            }
        }
        let first = self.slots[a].stack.take();
        self.slots[a].stack = self.slots[b].stack.take();
        self.slots[b].stack = first;
        self.touch(a);
        self.touch(b);
        Ok(())
    }

    /// Moves the stack in `from` to `to`: into an empty slot, merged into a
    /// matching stack (leftovers stay in `from`), or swapped with a
    /// different one.
    pub fn move_stack(
        &mut self,
        registry: &ItemRegistry,
        from: usize,
        to: usize,
    ) -> Result<MoveOutcome, InventoryError> {
        self.check(from)?;
        self.check(to)?;
        if from == to {
            return Ok(MoveOutcome::Nothing);
        }
        // `split_at_mut` hands out two non-overlapping `&mut` halves, which
        // is how Rust lets us borrow two slots of one Vec at once.
        let (low, high) = (from.min(to), from.max(to));
        let (left, right) = self.slots.split_at_mut(high);
        let (low_slot, high_slot) = (&mut left[low], &mut right[0]);
        let outcome = if from < to {
            move_slots(low_slot, high_slot, registry)?
        } else {
            move_slots(high_slot, low_slot, registry)?
        };
        if outcome != MoveOutcome::Nothing {
            self.touch(from);
            self.touch(to);
        }
        Ok(outcome)
    }

    /// Like [`move_stack`](Self::move_stack), but the destination is a slot of
    /// another inventory.
    pub fn move_to(
        &mut self,
        registry: &ItemRegistry,
        from: usize,
        other: &mut Inventory,
        to: usize,
    ) -> Result<MoveOutcome, InventoryError> {
        self.check(from)?;
        other.check(to)?;
        let outcome = move_slots(&mut self.slots[from], &mut other.slots[to], registry)?;
        if outcome != MoveOutcome::Nothing {
            self.touch(from);
            other.touch(to);
        }
        Ok(outcome)
    }

    /// Merges the stack in `from` into the matching stack in `to`. Returns
    /// how many items moved; leftovers stay in `from`.
    pub fn merge_slots(
        &mut self,
        registry: &ItemRegistry,
        from: usize,
        to: usize,
    ) -> Result<u32, InventoryError> {
        self.check(from)?;
        self.check(to)?;
        let (Some(source), Some(target)) = (self.slots[from].stack(), self.slots[to].stack())
        else {
            let empty = if self.slots[from].is_empty() {
                from
            } else {
                to
            };
            return Err(InventoryError::EmptySlot(empty));
        };
        if from == to || !target.can_stack_with(source, registry) {
            return Err(crate::items::ItemError::CannotStack(source.item().clone()).into());
        }
        match self.move_stack(registry, from, to)? {
            MoveOutcome::Merged(moved) => Ok(moved),
            _ => Ok(0),
        }
    }

    /// Splits `count` items off the stack in `index` into the first empty slot
    /// that accepts them. Returns that slot.
    pub fn split(
        &mut self,
        registry: &ItemRegistry,
        index: usize,
        count: u32,
    ) -> Result<usize, InventoryError> {
        self.check(index)?;
        let Some(stack) = self.slots[index].stack() else {
            return Err(InventoryError::EmptySlot(index));
        };
        if count == 0 || count >= stack.quantity() {
            return Err(crate::items::ItemError::InvalidQuantity {
                item: stack.item().clone(),
                quantity: count,
                max: stack.quantity().saturating_sub(1),
            }
            .into());
        }
        let definition = definition_of(registry, stack)?;
        let target = (0..self.slots.len())
            .find(|&i| self.slots[i].is_empty() && self.slots[i].accepts(definition))
            .ok_or_else(|| InventoryError::NoSpace {
                item: stack.item().clone(),
            })?;
        let part = self.take(index, Some(count))?;
        self.slots[target].stack = Some(part);
        self.touch(target);
        Ok(target)
    }

    /// Consolidates matching stacks and orders unrestricted slots by
    /// category, then name. Restricted slots stay where they are.
    pub fn sort(&mut self, registry: &ItemRegistry) -> Result<(), InventoryError> {
        let free: Vec<usize> = (0..self.slots.len())
            .filter(|&i| self.slots[i].restriction == SlotRestriction::Any)
            .collect();

        let mut merged: Vec<ItemStack> = Vec::new();
        for &index in &free {
            let Some(stack) = self.slots[index].stack.clone() else {
                continue;
            };
            let mut pending = Some(stack);
            for existing in &mut merged {
                let Some(incoming) = pending.take() else {
                    break;
                };
                if existing.can_stack_with(&incoming, registry) && existing.space_left(registry) > 0
                {
                    pending = existing.merge(incoming, registry)?;
                } else {
                    pending = Some(incoming);
                }
            }
            merged.extend(pending);
        }
        merged.sort_by_cached_key(|stack| {
            let definition = registry.get(stack.item().as_str());
            (
                definition.map(|d| d.category).unwrap_or_default(),
                definition
                    .map(|d| d.name.to_lowercase())
                    .unwrap_or_default(),
                stack.item().clone(),
                Reverse(stack.quantity()),
                stack.unique_id(),
            )
        });

        let mut sorted = merged.into_iter();
        for &index in &free {
            let new = sorted.next();
            if self.slots[index].stack != new {
                self.slots[index].stack = new;
                self.touch(index);
            }
        }
        Ok(())
    }

    /// Adds `extra` empty, unrestricted slots.
    pub fn expand(&mut self, extra: usize) {
        for _ in 0..extra {
            self.slots.push(Slot::new());
            self.touch(self.slots.len() - 1);
        }
    }

    /// Runs `f` as one atomic step: if it returns an error, every change it
    /// made is undone.
    pub fn transaction<R, E>(
        &mut self,
        f: impl FnOnce(&mut Inventory) -> Result<R, E>,
    ) -> Result<R, E> {
        let snapshot = self.clone();
        let result = f(self);
        if result.is_err() {
            *self = snapshot;
        }
        result
    }

    // Puts one item into the equipment slot named `name`, returning whatever
    // was there.
    pub(crate) fn equip_named(
        &mut self,
        name: &str,
        stack: ItemStack,
        definition: &ItemDefinition,
    ) -> Result<Option<ItemStack>, InventoryError> {
        let index = self
            .slots
            .iter()
            .position(|slot| {
                matches!(&slot.restriction, SlotRestriction::EquipSlot(n) if n == name)
                    && slot.accepts(definition)
            })
            .ok_or_else(|| InventoryError::NoEquipSlot(name.to_owned()))?;
        let previous = self.slots[index].stack.replace(stack);
        self.touch(index);
        Ok(previous)
    }
}

/// Runs `f` on two inventories as one atomic step: if it fails, both are
/// restored.
pub fn transaction_pair<R, E>(
    a: &mut Inventory,
    b: &mut Inventory,
    f: impl FnOnce(&mut Inventory, &mut Inventory) -> Result<R, E>,
) -> Result<R, E> {
    let (snapshot_a, snapshot_b) = (a.clone(), b.clone());
    let result = f(a, b);
    if result.is_err() {
        *a = snapshot_a;
        *b = snapshot_b;
    }
    result
}

/// An entity's equipment slots (head, hands, charm, ...), as an inventory
/// whose slots only accept items made for them.
///
/// This is separate from the entity's main [`Inventory`], so one entity can
/// have both.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EquipmentInventory(Inventory);

impl Component for EquipmentInventory {}

// `Deref` lets an `EquipmentInventory` be used wherever an `&Inventory` is
// expected, so every inventory method works on it directly.
impl Deref for EquipmentInventory {
    type Target = Inventory;

    fn deref(&self) -> &Inventory {
        &self.0
    }
}

impl DerefMut for EquipmentInventory {
    fn deref_mut(&mut self) -> &mut Inventory {
        &mut self.0
    }
}

impl EquipmentInventory {
    pub(super) fn from_inner(inventory: Inventory) -> Self {
        Self(inventory)
    }

    pub(super) fn into_inner(self) -> Inventory {
        self.0
    }

    /// One slot per name, each accepting only items whose `equip` action
    /// names it.
    pub fn new(slot_names: &[&str]) -> Self {
        Self(Inventory::with_restrictions(
            slot_names
                .iter()
                .map(|name| SlotRestriction::EquipSlot((*name).to_owned())),
        ))
    }

    /// The item worn in the slot called `name`.
    pub fn equipped(&self, name: &str) -> Option<&ItemStack> {
        self.slots()
            .iter()
            .find(|slot| matches!(slot.restriction(), SlotRestriction::EquipSlot(n) if n == name))?
            .stack()
    }
}

/// Marks an entity as a storage container (a chest, a cupboard, ...). Give
/// the same entity an [`Inventory`] to hold things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    /// A display name such as "Wooden Chest".
    pub name: String,
}

impl Component for Container {}
