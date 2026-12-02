//! Reusable statistics, actions, skills, quests, relationships and collections.

mod actions;
mod collections;
mod quest;
mod skills;
mod stats;
#[cfg(test)]
mod tests;
mod view;

use rust_game_engine::Component;

pub use actions::{
    ActionCost, ActionDefinition, ActionEffect, ActionRecipient, ActionTarget, ProgressRequirement,
    UnlockDefinition, execute_action,
};
pub use collections::{CollectionBook, CollectionDefinition, Relationship};
pub use quest::{Objective, ObjectiveEvent, QuestDefinition, QuestJournal, QuestState, Reward};
pub use skills::{LevelUp, Skill, SkillBook};
pub use stats::{Stat, StatChange, StatModifier, Statistics};
pub use view::{build_collection_view, build_quest_view};

/// All optional progression data belonging to one character.
#[derive(Debug, Clone, Default)]
pub struct GameplayProgress {
    /// Statistics and their pending change events.
    pub statistics: Statistics,
    /// Skills and experience.
    pub skills: SkillBook,
    /// Quest definitions and progress.
    pub quests: QuestJournal,
    /// Collections and character relationships.
    pub collections: CollectionBook,
    /// Content already unlocked.
    pub unlocks: std::collections::BTreeSet<String>,
    pub(super) cooldowns: std::collections::BTreeMap<String, std::time::Duration>,
}

impl Component for GameplayProgress {}

impl GameplayProgress {
    /// Remaining cooldown for an action.
    pub fn cooldown(&self, id: &str) -> std::time::Duration {
        self.cooldowns.get(id).copied().unwrap_or_default()
    }

    /// Advances temporary modifiers and cooldowns. The caller chooses whether
    /// `delta` represents real or game time and calls this consistently.
    pub fn advance(&mut self, delta: std::time::Duration) -> Result<(), ProgressError> {
        self.statistics.advance(delta)?;
        self.cooldowns.retain(|_, remaining| {
            *remaining = remaining.saturating_sub(delta);
            !remaining.is_zero()
        });
        Ok(())
    }
}

/// Errors validating or applying progression rules.
#[derive(Debug, thiserror::Error)]
pub enum ProgressError {
    /// A definition or value is invalid.
    #[error("invalid progression data: {0}")]
    Invalid(String),
    /// A stable identifier was not registered.
    #[error("unknown {kind} {id:?}")]
    Unknown { kind: &'static str, id: String },
    /// An identifier was registered twice.
    #[error("duplicate {kind} {id:?}")]
    Duplicate { kind: &'static str, id: String },
    /// An action or unlock requirement is not satisfied.
    #[error("progression requirement is not satisfied")]
    Requirement,
    /// A character lacks enough of a statistic to pay a cost.
    #[error("insufficient {0:?}")]
    Insufficient(String),
    /// The action has not cooled down.
    #[error("action is on cooldown")]
    Cooldown,
    /// A required action target was not provided.
    #[error("action target is missing or invalid")]
    Target,
    /// A quest or collection cannot be completed in its current state.
    #[error("progression entry is not ready to complete")]
    NotReady,
    /// Arithmetic could not be represented.
    #[error("progression arithmetic overflow")]
    Overflow,
    /// An inventory operation failed.
    #[error(transparent)]
    Inventory(#[from] crate::InventoryError),
    /// Creating an item failed.
    #[error(transparent)]
    Item(#[from] crate::ItemError),
    /// Updating game flags failed.
    #[error(transparent)]
    Dialogue(#[from] crate::DialogueError),
    /// Building an interface failed.
    #[error(transparent)]
    Ui(#[from] rust_game_engine::UiError),
}

pub(super) fn valid_id(id: &str) -> Result<(), ProgressError> {
    if id.trim().is_empty() {
        Err(ProgressError::Invalid(
            "identifier must not be empty".into(),
        ))
    } else {
        Ok(())
    }
}
