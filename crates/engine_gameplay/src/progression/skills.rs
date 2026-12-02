use std::collections::BTreeMap;

use super::{ProgressError, valid_id};

/// A skill and its cumulative experience thresholds for levels 2, 3, and up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    thresholds: Vec<u64>,
    experience: u64,
}

impl Skill {
    /// Thresholds must be positive and strictly increasing.
    pub fn new(thresholds: Vec<u64>) -> Result<Self, ProgressError> {
        if thresholds.first().is_some_and(|value| *value == 0)
            || thresholds.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(ProgressError::Invalid("skill thresholds".into()));
        }
        Ok(Self {
            thresholds,
            experience: 0,
        })
    }

    /// Accumulated experience.
    pub fn experience(&self) -> u64 {
        self.experience
    }
    /// Current level; skills start at level one.
    pub fn level(&self) -> usize {
        1 + self
            .thresholds
            .partition_point(|threshold| *threshold <= self.experience)
    }
    /// Total experience required for each successive level.
    pub fn thresholds(&self) -> &[u64] {
        &self.thresholds
    }
}

/// A skill crossed one level threshold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelUp {
    /// Skill identifier.
    pub skill: String,
    /// The new level.
    pub level: usize,
}

/// A character's skills and pending level-up events.
#[derive(Debug, Clone, Default)]
pub struct SkillBook {
    skills: BTreeMap<String, Skill>,
    events: Vec<LevelUp>,
}

impl SkillBook {
    /// Registers a skill.
    pub fn define(&mut self, id: &str, skill: Skill) -> Result<(), ProgressError> {
        valid_id(id)?;
        if self.skills.contains_key(id) {
            return Err(ProgressError::Duplicate {
                kind: "skill",
                id: id.into(),
            });
        }
        self.skills.insert(id.into(), skill);
        Ok(())
    }
    /// Reads a registered skill.
    pub fn get(&self, id: &str) -> Option<&Skill> {
        self.skills.get(id)
    }
    /// Adds experience and records one event per level gained.
    pub fn add_experience(&mut self, id: &str, amount: u64) -> Result<(), ProgressError> {
        let skill = self
            .skills
            .get_mut(id)
            .ok_or_else(|| ProgressError::Unknown {
                kind: "skill",
                id: id.into(),
            })?;
        let old_level = skill.level();
        let experience = skill
            .experience
            .checked_add(amount)
            .ok_or(ProgressError::Overflow)?;
        skill.experience = experience;
        let new_level = skill.level();
        self.events
            .extend((old_level + 1..=new_level).map(|level| LevelUp {
                skill: id.into(),
                level,
            }));
        Ok(())
    }
    /// Takes all pending level-up events.
    pub fn drain_events(&mut self) -> Vec<LevelUp> {
        std::mem::take(&mut self.events)
    }
}
