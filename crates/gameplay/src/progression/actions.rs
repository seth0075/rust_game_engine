use std::time::Duration;

use super::{GameplayProgress, ProgressError, QuestState, StatModifier, valid_id};
use crate::GameState;

/// A prerequisite checked against the acting character and story state.
#[derive(Debug, Clone, PartialEq)]
pub enum ProgressRequirement {
    /// Effective statistic must be at least this value.
    StatAtLeast { stat: String, value: f64 },
    /// Skill level must be at least this value.
    SkillLevel { skill: String, level: usize },
    /// A story flag must match.
    Flag { name: String, value: bool },
    /// Content must already be unlocked.
    Unlock { id: String },
    /// A quest must be completed.
    QuestCompleted { id: String },
    /// Relationship with the named character must meet a threshold.
    RelationshipAtLeast { character: String, value: i64 },
}

impl ProgressRequirement {
    /// Checks the prerequisite. Missing registered data is reported explicitly.
    pub fn satisfied(
        &self,
        actor: &GameplayProgress,
        state: &GameState,
    ) -> Result<bool, ProgressError> {
        Ok(match self {
            Self::StatAtLeast { stat, value } => {
                if !value.is_finite() {
                    return Err(ProgressError::Invalid("requirement value".into()));
                }
                actor
                    .statistics
                    .get(stat)
                    .ok_or_else(|| ProgressError::Unknown {
                        kind: "statistic",
                        id: stat.clone(),
                    })?
                    .value()
                    >= *value
            }
            Self::SkillLevel { skill, level } => {
                if *level == 0 {
                    return Err(ProgressError::Invalid("skill level".into()));
                }
                actor
                    .skills
                    .get(skill)
                    .ok_or_else(|| ProgressError::Unknown {
                        kind: "skill",
                        id: skill.clone(),
                    })?
                    .level()
                    >= *level
            }
            Self::Flag { name, value } => {
                valid_id(name)?;
                state.flag(name) == *value
            }
            Self::Unlock { id } => {
                valid_id(id)?;
                actor.unlocks.contains(id)
            }
            Self::QuestCompleted { id } => actor.quests.state(id)? == QuestState::Completed,
            Self::RelationshipAtLeast { character, value } => actor
                .collections
                .relationship(character)
                .ok_or_else(|| ProgressError::Unknown {
                    kind: "relationship",
                    id: character.clone(),
                })?
                .meets(*value),
        })
    }
}

/// Content and the prerequisites required to unlock it.
#[derive(Debug, Clone)]
pub struct UnlockDefinition {
    /// Stable content identifier.
    pub id: String,
    /// All requirements must be satisfied.
    pub requirements: Vec<ProgressRequirement>,
}

impl UnlockDefinition {
    /// Checks prerequisites and records the unlock. Returns false if already unlocked.
    pub fn unlock(
        &self,
        actor: &mut GameplayProgress,
        state: &GameState,
    ) -> Result<bool, ProgressError> {
        valid_id(&self.id)?;
        if actor.unlocks.contains(&self.id) {
            return Ok(false);
        }
        for requirement in &self.requirements {
            if !requirement.satisfied(actor, state)? {
                return Err(ProgressError::Requirement);
            }
        }
        Ok(actor.unlocks.insert(self.id.clone()))
    }
}

/// Whether an action acts on its user or another character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTarget {
    /// Target is the acting character.
    SelfOnly,
    /// A distinct target must be supplied.
    Other,
}

/// Which participant receives an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRecipient {
    /// The acting character.
    Actor,
    /// The chosen target (the actor for self-targeted actions).
    Target,
}

/// Cost paid from an unmodified current statistic.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionCost {
    /// Statistic identifier.
    pub stat: String,
    /// Amount to spend.
    pub amount: f64,
}

/// Effects applied to a statistic.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionEffect {
    /// Decrease a statistic.
    Damage {
        recipient: ActionRecipient,
        stat: String,
        amount: f64,
    },
    /// Increase a health-like statistic.
    Heal {
        recipient: ActionRecipient,
        stat: String,
        amount: f64,
    },
    /// Increase a resource statistic.
    Restore {
        recipient: ActionRecipient,
        stat: String,
        amount: f64,
    },
    /// Add a modifier, optionally expiring over time.
    Status {
        recipient: ActionRecipient,
        stat: String,
        modifier: StatModifier,
    },
}

/// A reusable action, its rules, costs, and effects.
#[derive(Debug, Clone)]
pub struct ActionDefinition {
    /// Stable action identifier.
    pub id: String,
    /// Accepted target.
    pub target: ActionTarget,
    /// Prerequisites on the acting character.
    pub requirements: Vec<ProgressRequirement>,
    /// Costs deducted before effects.
    pub costs: Vec<ActionCost>,
    /// Ordered effects.
    pub effects: Vec<ActionEffect>,
    /// Time until the action can be used again.
    pub cooldown: Duration,
}

/// Validates and executes an action atomically. Both participants remain
/// unchanged if any cost, requirement, or effect fails.
pub fn execute_action(
    actor: &mut GameplayProgress,
    target: Option<&mut GameplayProgress>,
    action: &ActionDefinition,
    state: &GameState,
) -> Result<(), ProgressError> {
    valid_id(&action.id)?;
    match (action.target, target.is_some()) {
        (ActionTarget::SelfOnly, false) | (ActionTarget::Other, true) => {}
        _ => return Err(ProgressError::Target),
    }
    if !actor.cooldown(&action.id).is_zero() {
        return Err(ProgressError::Cooldown);
    }
    for requirement in &action.requirements {
        if !requirement.satisfied(actor, state)? {
            return Err(ProgressError::Requirement);
        }
    }
    // Work on copies so an invalid later effect cannot consume resources.
    let mut staged_actor = actor.clone();
    let mut staged_target = target.as_deref().cloned();
    for cost in &action.costs {
        if !cost.amount.is_finite() || cost.amount < 0.0 {
            return Err(ProgressError::Invalid("action cost".into()));
        }
        let stat =
            staged_actor
                .statistics
                .get(&cost.stat)
                .ok_or_else(|| ProgressError::Unknown {
                    kind: "statistic",
                    id: cost.stat.clone(),
                })?;
        if stat.current() - stat.bounds().0 < cost.amount {
            return Err(ProgressError::Insufficient(cost.stat.clone()));
        }
        staged_actor
            .statistics
            .set_current(&cost.stat, stat.current() - cost.amount)?;
    }
    for effect in &action.effects {
        let recipient = match effect {
            ActionEffect::Damage { recipient, .. }
            | ActionEffect::Heal { recipient, .. }
            | ActionEffect::Restore { recipient, .. }
            | ActionEffect::Status { recipient, .. } => recipient,
        };
        let affected =
            if *recipient == ActionRecipient::Target && action.target == ActionTarget::Other {
                staged_target.as_mut().expect("target was checked")
            } else {
                &mut staged_actor
            };
        match effect {
            ActionEffect::Damage { stat, amount, .. } => adjust(affected, stat, *amount, false)?,
            ActionEffect::Heal { stat, amount, .. }
            | ActionEffect::Restore { stat, amount, .. } => adjust(affected, stat, *amount, true)?,
            ActionEffect::Status { stat, modifier, .. } => {
                affected.statistics.add_modifier(stat, modifier.clone())?
            }
        }
    }
    if !action.cooldown.is_zero() {
        staged_actor
            .cooldowns
            .insert(action.id.clone(), action.cooldown);
    }
    *actor = staged_actor;
    if let Some(target) = target {
        *target = staged_target.expect("target was checked");
    }
    Ok(())
}

fn adjust(
    actor: &mut GameplayProgress,
    id: &str,
    amount: f64,
    increase: bool,
) -> Result<(), ProgressError> {
    if !amount.is_finite() || amount < 0.0 {
        return Err(ProgressError::Invalid("effect amount".into()));
    }
    let stat = actor
        .statistics
        .get(id)
        .ok_or_else(|| ProgressError::Unknown {
            kind: "statistic",
            id: id.into(),
        })?;
    let next = if increase {
        stat.current() + amount
    } else {
        stat.current() - amount
    };
    if !next.is_finite() {
        return Err(ProgressError::Overflow);
    }
    actor.statistics.set_current(id, next)
}
