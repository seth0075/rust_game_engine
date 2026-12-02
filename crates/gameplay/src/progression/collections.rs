use std::collections::{BTreeMap, BTreeSet};

use super::{GameplayProgress, ProgressError, ProgressRequirement, Reward, valid_id};
use crate::{GameState, Inventory, ItemRegistry};

/// One character's bounded relationship with another character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    value: i64,
    min: i64,
    max: i64,
}

impl Relationship {
    /// Creates a relationship with an initial value and inclusive bounds.
    pub fn new(value: i64, min: i64, max: i64) -> Result<Self, ProgressError> {
        if min > max || value < min || value > max {
            return Err(ProgressError::Invalid("relationship bounds".into()));
        }
        Ok(Self { value, min, max })
    }
    /// Current relationship value.
    pub fn value(&self) -> i64 {
        self.value
    }
    /// Whether a relationship threshold has been reached.
    pub fn meets(&self, threshold: i64) -> bool {
        self.value >= threshold
    }
    /// Changes the value, clamping it to its bounds.
    pub fn adjust(&mut self, amount: i64) {
        self.value = (i128::from(self.value) + i128::from(amount))
            .clamp(i128::from(self.min), i128::from(self.max)) as i64;
    }
}

/// A category of discoverable items, characters, or other game-defined entries.
#[derive(Debug, Clone)]
pub struct CollectionDefinition {
    /// Stable category identifier.
    pub id: String,
    /// Display name.
    pub title: String,
    /// All identifiers required for completion.
    pub entries: BTreeSet<String>,
    /// Rewards claimed once all entries have been discovered.
    pub rewards: Vec<Reward>,
}

#[derive(Debug, Clone)]
struct Collection {
    definition: CollectionDefinition,
    discovered: BTreeSet<String>,
    claimed: bool,
}

/// Discoveries and relationships belonging to a character.
#[derive(Debug, Clone, Default)]
pub struct CollectionBook {
    collections: BTreeMap<String, Collection>,
    relationships: BTreeMap<String, Relationship>,
}

impl CollectionBook {
    /// Registers a relationship with another character.
    pub fn define_relationship(
        &mut self,
        character: &str,
        relationship: Relationship,
    ) -> Result<(), ProgressError> {
        valid_id(character)?;
        if self.relationships.contains_key(character) {
            return Err(ProgressError::Duplicate {
                kind: "relationship",
                id: character.into(),
            });
        }
        self.relationships.insert(character.into(), relationship);
        Ok(())
    }
    /// Looks up a relationship.
    pub fn relationship(&self, character: &str) -> Option<&Relationship> {
        self.relationships.get(character)
    }
    /// Adjusts a registered relationship.
    pub fn adjust_relationship(
        &mut self,
        character: &str,
        amount: i64,
    ) -> Result<(), ProgressError> {
        self.relationships
            .get_mut(character)
            .ok_or_else(|| ProgressError::Unknown {
                kind: "relationship",
                id: character.into(),
            })?
            .adjust(amount);
        Ok(())
    }
    /// Registers a category.
    pub fn register(&mut self, definition: CollectionDefinition) -> Result<(), ProgressError> {
        valid_id(&definition.id)?;
        valid_id(&definition.title)?;
        if definition.entries.is_empty() {
            return Err(ProgressError::Invalid("empty collection".into()));
        }
        for id in &definition.entries {
            valid_id(id)?;
        }
        for reward in &definition.rewards {
            reward.validate()?;
        }
        if self.collections.contains_key(&definition.id) {
            return Err(ProgressError::Duplicate {
                kind: "collection",
                id: definition.id,
            });
        }
        self.collections.insert(
            definition.id.clone(),
            Collection {
                definition,
                discovered: BTreeSet::new(),
                claimed: false,
            },
        );
        Ok(())
    }
    fn get(&self, id: &str) -> Result<&Collection, ProgressError> {
        self.collections
            .get(id)
            .ok_or_else(|| ProgressError::Unknown {
                kind: "collection",
                id: id.into(),
            })
    }
    /// Records a discovery. Returns false if already discovered.
    pub fn discover(&mut self, category: &str, entry: &str) -> Result<bool, ProgressError> {
        let collection =
            self.collections
                .get_mut(category)
                .ok_or_else(|| ProgressError::Unknown {
                    kind: "collection",
                    id: category.into(),
                })?;
        if !collection.definition.entries.contains(entry) {
            return Err(ProgressError::Unknown {
                kind: "collection entry",
                id: entry.into(),
            });
        }
        Ok(collection.discovered.insert(entry.into()))
    }
    /// Whether every entry is discovered.
    pub fn complete(&self, id: &str) -> Result<bool, ProgressError> {
        let collection = self.get(id)?;
        Ok(collection.discovered.len() == collection.definition.entries.len())
    }
    /// Whether completion rewards have already been claimed.
    pub fn claimed(&self, id: &str) -> Result<bool, ProgressError> {
        Ok(self.get(id)?.claimed)
    }
    /// Definitions, discovered entries, and reward status in identifier order.
    pub fn iter(&self) -> impl Iterator<Item = (&CollectionDefinition, &BTreeSet<String>, bool)> {
        self.collections.values().map(|collection| {
            (
                &collection.definition,
                &collection.discovered,
                collection.claimed,
            )
        })
    }
}

impl GameplayProgress {
    /// Checks prerequisites for a character interaction.
    pub fn can_interact(
        &self,
        requirements: &[ProgressRequirement],
        state: &GameState,
    ) -> Result<bool, ProgressError> {
        for requirement in requirements {
            if !requirement.satisfied(self, state)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Claims completion rewards once, committing all changes together.
    pub fn claim_collection(
        &mut self,
        id: &str,
        state: &mut GameState,
        inventory: &mut Inventory,
        items: &ItemRegistry,
    ) -> Result<(), ProgressError> {
        let collection = self.collections.get(id)?;
        if collection.claimed || collection.discovered.len() != collection.definition.entries.len()
        {
            return Err(ProgressError::NotReady);
        }
        let rewards = collection.definition.rewards.clone();
        let mut actor = self.clone();
        let mut flags = state.clone();
        let mut bag = inventory.clone();
        super::quest::apply_rewards(&mut actor, &mut flags, &mut bag, items, &rewards)?;
        actor
            .collections
            .collections
            .get_mut(id)
            .expect("collection was checked")
            .claimed = true;
        *self = actor;
        *state = flags;
        *inventory = bag;
        Ok(())
    }
}
