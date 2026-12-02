use std::collections::BTreeMap;

use super::{GameplayProgress, ProgressError, ProgressRequirement, valid_id};
use crate::{GameState, Inventory, ItemRegistry};

/// A reward granted when a quest or collection is claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reward {
    /// Add items to the recipient inventory.
    Item { id: String, quantity: u32 },
    /// Add experience to a registered skill.
    Experience { skill: String, amount: u64 },
    /// Set a persistent story flag.
    Flag { name: String, value: bool },
    /// Unlock named content.
    Unlock { id: String },
}

impl Reward {
    pub(super) fn validate(&self) -> Result<(), ProgressError> {
        match self {
            Self::Item { id, quantity } => {
                valid_id(id)?;
                if *quantity == 0 {
                    return Err(ProgressError::Invalid("reward quantity".into()));
                }
                Ok(())
            }
            Self::Experience { skill, amount } => {
                valid_id(skill)?;
                if *amount == 0 {
                    return Err(ProgressError::Invalid("reward experience".into()));
                }
                Ok(())
            }
            Self::Flag { name, .. } => valid_id(name),
            Self::Unlock { id } => valid_id(id),
        }
    }
}

/// A quest objective.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Objective {
    /// Hold a quantity of an item; update with an inventory-count observation.
    Collect { item: String, quantity: u32 },
    /// Perform an interaction action this many times.
    Interact { action: String, count: u32 },
    /// Visit a named location on a named map.
    Location { map: String, location: String },
    /// Observe a game-defined event this many times.
    Custom { event: String, count: u32 },
}

impl Objective {
    pub(super) fn goal(&self) -> u32 {
        match self {
            Self::Collect { quantity, .. } => *quantity,
            Self::Interact { count, .. } | Self::Custom { count, .. } => *count,
            Self::Location { .. } => 1,
        }
    }
    fn validate(&self) -> Result<(), ProgressError> {
        match self {
            Self::Collect { item, .. } => valid_id(item)?,
            Self::Interact { action, .. } => valid_id(action)?,
            Self::Location { map, location } => {
                valid_id(map)?;
                valid_id(location)?;
            }
            Self::Custom { event, .. } => valid_id(event)?,
        }
        if self.goal() == 0 {
            return Err(ProgressError::Invalid("objective count".into()));
        }
        Ok(())
    }
}

/// A game event used to update active quest objectives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectiveEvent {
    /// Current count held, not a cumulative pickup count.
    InventoryCount { item: String, count: u32 },
    /// An interaction was performed.
    Interaction { action: String },
    /// A named location was reached.
    Location { map: String, location: String },
    /// A custom event occurred `count` times.
    Custom { event: String, count: u32 },
}

/// Quest definition and completion rewards.
#[derive(Debug, Clone)]
pub struct QuestDefinition {
    /// Stable quest identifier.
    pub id: String,
    /// Journal title.
    pub title: String,
    /// Requirements to start the quest.
    pub prerequisites: Vec<ProgressRequirement>,
    /// Objectives that must all be completed.
    pub objectives: Vec<Objective>,
    /// Rewards paid on completion.
    pub rewards: Vec<Reward>,
}

/// Lifecycle of a quest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestState {
    /// Defined but not started.
    Inactive,
    /// Started and still needs objectives.
    Active,
    /// All objectives are satisfied; rewards have not been claimed.
    Ready,
    /// Rewards were successfully claimed.
    Completed,
}

#[derive(Debug, Clone)]
struct QuestEntry {
    definition: QuestDefinition,
    started: bool,
    completed: bool,
    progress: Vec<u32>,
}

impl QuestEntry {
    fn state(&self) -> QuestState {
        if self.completed {
            QuestState::Completed
        } else if !self.started {
            QuestState::Inactive
        } else if self
            .progress
            .iter()
            .zip(&self.definition.objectives)
            .all(|(value, objective)| *value >= objective.goal())
        {
            QuestState::Ready
        } else {
            QuestState::Active
        }
    }
}

/// Quest definitions and per-objective progress.
#[derive(Debug, Clone, Default)]
pub struct QuestJournal {
    entries: BTreeMap<String, QuestEntry>,
}

impl QuestJournal {
    /// Registers an inactive quest.
    pub fn register(&mut self, definition: QuestDefinition) -> Result<(), ProgressError> {
        valid_id(&definition.id)?;
        valid_id(&definition.title)?;
        if definition.objectives.is_empty() {
            return Err(ProgressError::Invalid("quest needs objectives".into()));
        }
        for objective in &definition.objectives {
            objective.validate()?;
        }
        for reward in &definition.rewards {
            reward.validate()?;
        }
        if self.entries.contains_key(&definition.id) {
            return Err(ProgressError::Duplicate {
                kind: "quest",
                id: definition.id,
            });
        }
        self.entries.insert(
            definition.id.clone(),
            QuestEntry {
                progress: vec![0; definition.objectives.len()],
                definition,
                started: false,
                completed: false,
            },
        );
        Ok(())
    }

    fn get(&self, id: &str) -> Result<&QuestEntry, ProgressError> {
        self.entries.get(id).ok_or_else(|| ProgressError::Unknown {
            kind: "quest",
            id: id.into(),
        })
    }
    /// Current quest state.
    pub fn state(&self, id: &str) -> Result<QuestState, ProgressError> {
        Ok(self.get(id)?.state())
    }
    /// Objective progress in definition order.
    pub fn progress(&self, id: &str) -> Result<&[u32], ProgressError> {
        Ok(&self.get(id)?.progress)
    }
    /// Definitions and states in stable identifier order.
    pub fn iter(&self) -> impl Iterator<Item = (&QuestDefinition, QuestState, &[u32])> {
        self.entries
            .values()
            .map(|entry| (&entry.definition, entry.state(), entry.progress.as_slice()))
    }
    /// Applies an observed game event to every active quest.
    pub fn observe(&mut self, event: &ObjectiveEvent) -> Result<(), ProgressError> {
        match event {
            ObjectiveEvent::InventoryCount { item, .. } => valid_id(item)?,
            ObjectiveEvent::Interaction { action } => valid_id(action)?,
            ObjectiveEvent::Location { map, location } => {
                valid_id(map)?;
                valid_id(location)?;
            }
            ObjectiveEvent::Custom { event, count } => {
                valid_id(event)?;
                if *count == 0 {
                    return Err(ProgressError::Invalid("event count".into()));
                }
            }
        }
        for entry in self
            .entries
            .values_mut()
            .filter(|entry| entry.started && !entry.completed)
        {
            for (objective, progress) in entry.definition.objectives.iter().zip(&mut entry.progress)
            {
                match (objective, event) {
                    (
                        Objective::Collect { item, quantity },
                        ObjectiveEvent::InventoryCount { item: found, count },
                    ) if item == found => *progress = (*count).min(*quantity),
                    (
                        Objective::Interact { action, count },
                        ObjectiveEvent::Interaction { action: found },
                    ) if action == found => *progress = progress.saturating_add(1).min(*count),
                    (
                        Objective::Location { map, location },
                        ObjectiveEvent::Location {
                            map: found_map,
                            location: found,
                        },
                    ) if map == found_map && location == found => *progress = 1,
                    (
                        Objective::Custom { event, count },
                        ObjectiveEvent::Custom {
                            event: found,
                            count: amount,
                        },
                    ) if event == found => *progress = progress.saturating_add(*amount).min(*count),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Refreshes all active collection objectives from the current inventory.
    pub fn sync_inventory(&mut self, inventory: &Inventory) {
        for entry in self
            .entries
            .values_mut()
            .filter(|entry| entry.started && !entry.completed)
        {
            for (objective, progress) in entry.definition.objectives.iter().zip(&mut entry.progress)
            {
                if let Objective::Collect { item, quantity } = objective {
                    *progress = inventory.count(item).min(*quantity);
                }
            }
        }
    }
}

impl GameplayProgress {
    /// Starts a quest after checking its prerequisites.
    pub fn start_quest(&mut self, id: &str, state: &GameState) -> Result<(), ProgressError> {
        let entry = self.quests.get(id)?;
        if entry.state() != QuestState::Inactive {
            return Err(ProgressError::NotReady);
        }
        for requirement in &entry.definition.prerequisites {
            if !requirement.satisfied(self, state)? {
                return Err(ProgressError::Requirement);
            }
        }
        self.quests
            .entries
            .get_mut(id)
            .expect("quest was checked")
            .started = true;
        Ok(())
    }

    /// Claims a ready quest's rewards atomically.
    pub fn complete_quest(
        &mut self,
        id: &str,
        state: &mut GameState,
        inventory: &mut Inventory,
        items: &ItemRegistry,
    ) -> Result<(), ProgressError> {
        let entry = self.quests.get(id)?;
        if entry.state() != QuestState::Ready {
            return Err(ProgressError::NotReady);
        }
        if entry.definition.objectives.iter().any(|objective| {
            matches!(objective, Objective::Collect { item, quantity } if inventory.count(item) < *quantity)
        }) {
            return Err(ProgressError::NotReady);
        }
        let rewards = entry.definition.rewards.clone();
        let mut actor = self.clone();
        let mut flags = state.clone();
        let mut bag = inventory.clone();
        apply_rewards(&mut actor, &mut flags, &mut bag, items, &rewards)?;
        actor
            .quests
            .entries
            .get_mut(id)
            .expect("quest was checked")
            .completed = true;
        *self = actor;
        *state = flags;
        *inventory = bag;
        Ok(())
    }
}

pub(super) fn apply_rewards(
    actor: &mut GameplayProgress,
    state: &mut GameState,
    inventory: &mut Inventory,
    items: &ItemRegistry,
    rewards: &[Reward],
) -> Result<(), ProgressError> {
    for reward in rewards {
        reward.validate()?;
        match reward {
            Reward::Item { id, quantity } => {
                let definition = items.get(id).ok_or_else(|| ProgressError::Unknown {
                    kind: "item",
                    id: id.clone(),
                })?;
                let mut remaining = *quantity;
                while remaining > 0 {
                    let count = remaining.min(definition.max_stack);
                    inventory.try_add(items, items.create_stack(id, count)?)?;
                    remaining -= count;
                }
            }
            Reward::Experience { skill, amount } => actor.skills.add_experience(skill, *amount)?,
            Reward::Flag { name, value } => state.set_flag(name, *value)?,
            Reward::Unlock { id } => {
                actor.unlocks.insert(id.clone());
            }
        }
    }
    Ok(())
}
