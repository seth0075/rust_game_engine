use std::collections::BTreeMap;

use rust_game_engine::World;
use serde::{Deserialize, Serialize};

use super::DialogueError;
use crate::{GameClock, Inventory, MapConditions, Npc, Weather, WorldConditions, weather_for};

/// Serializable persistent story flags and integer variables.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameState {
    flags: BTreeMap<String, bool>,
    variables: BTreeMap<String, i64>,
}

impl GameState {
    /// Unset flags are false.
    pub fn flag(&self, name: &str) -> bool {
        self.flags.get(name).copied().unwrap_or(false)
    }
    /// Unset variables are zero.
    pub fn variable(&self, name: &str) -> i64 {
        self.variables.get(name).copied().unwrap_or(0)
    }
    /// Sets a named flag.
    pub fn set_flag(&mut self, name: &str, value: bool) -> Result<(), DialogueError> {
        require_name(name)?;
        self.flags.insert(name.to_owned(), value);
        Ok(())
    }
    /// Sets a named numeric variable.
    pub fn set_variable(&mut self, name: &str, value: i64) -> Result<(), DialogueError> {
        require_name(name)?;
        self.variables.insert(name.to_owned(), value);
        Ok(())
    }
}

pub(super) fn require_name(value: &str) -> Result<(), DialogueError> {
    if value.trim().is_empty() {
        Err(DialogueError::Invalid("name must not be empty".into()))
    } else {
        Ok(())
    }
}

/// Comparison for numeric game variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    /// Equal.
    Equal,
    /// Not equal.
    NotEqual,
    /// Strictly less.
    Less,
    /// Less than or equal.
    AtMost,
    /// Strictly greater.
    Greater,
    /// Greater than or equal.
    AtLeast,
}

/// Serializable condition usable by choices and transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DialogueCondition {
    /// Always true.
    Always,
    /// Compare a story flag.
    Flag { name: String, value: bool },
    /// Compare a story variable.
    Variable {
        name: String,
        comparison: Comparison,
        value: i64,
    },
    /// Require at least this many items in the supplied inventory.
    Inventory { item: String, quantity: u32 },
    /// Game-world minute in an inclusive-start, exclusive-end interval.
    /// Intervals may wrap midnight; equal endpoints cover the whole day.
    Time { start: u16, end: u16 },
    /// Effective map weather: clear, rain, snow, wind, or storm.
    Weather { value: String },
    /// Global or map-specific condition tag.
    WorldTag { name: String },
    /// Compare a persistent NPC data field.
    CharacterData {
        id: String,
        key: String,
        value: String,
    },
    /// All children must pass.
    All { conditions: Vec<DialogueCondition> },
    /// At least one child must pass.
    Any { conditions: Vec<DialogueCondition> },
    /// Negate a condition.
    Not { condition: Box<DialogueCondition> },
}

/// World and inventory data needed while evaluating conditions.
pub struct DialogueContext<'a> {
    /// World containing the clock, conditions, and NPCs.
    pub world: &'a World,
    /// Persistent story flags and variables.
    pub state: &'a GameState,
    /// Inventory used by item conditions.
    pub inventory: Option<&'a Inventory>,
    /// Map whose weather and local tags are used.
    pub map: Option<&'a str>,
}

impl DialogueCondition {
    pub(super) fn validate(&self) -> Result<(), DialogueError> {
        match self {
            Self::Flag { name, .. } | Self::Variable { name, .. } | Self::WorldTag { name } => {
                require_name(name)
            }
            Self::Inventory { item, quantity } => {
                require_name(item)?;
                if *quantity == 0 {
                    return Err(DialogueError::Invalid(
                        "inventory quantity must be positive".into(),
                    ));
                }
                Ok(())
            }
            Self::Time { start, end } if *start >= 1440 || *end >= 1440 => {
                Err(DialogueError::Invalid("time must be within a day".into()))
            }
            Self::Weather { value } => {
                parse_weather(value)?;
                Ok(())
            }
            Self::CharacterData { id, key, .. } => {
                require_name(id)?;
                require_name(key)
            }
            Self::All { conditions } | Self::Any { conditions } => {
                for condition in conditions {
                    condition.validate()?;
                }
                Ok(())
            }
            Self::Not { condition } => condition.validate(),
            _ => Ok(()),
        }
    }

    /// Evaluates this condition; missing required world data is an error.
    pub fn evaluate(&self, context: &DialogueContext<'_>) -> Result<bool, DialogueError> {
        self.validate()?;
        Ok(match self {
            Self::Always => true,
            Self::Flag { name, value } => context.state.flag(name) == *value,
            Self::Variable {
                name,
                comparison,
                value,
            } => {
                let found = context.state.variable(name);
                match comparison {
                    Comparison::Equal => found == *value,
                    Comparison::NotEqual => found != *value,
                    Comparison::Less => found < *value,
                    Comparison::AtMost => found <= *value,
                    Comparison::Greater => found > *value,
                    Comparison::AtLeast => found >= *value,
                }
            }
            Self::Inventory { item, quantity } => {
                context
                    .inventory
                    .ok_or(DialogueError::MissingInventory)?
                    .count(item)
                    >= *quantity
            }
            Self::Time { start, end } => {
                let clock = context.world.resource::<GameClock>()?;
                let now = u16::from(clock.hour()) * 60 + u16::from(clock.minute());
                if start == end {
                    true
                } else if start < end {
                    now >= *start && now < *end
                } else {
                    now >= *start || now < *end
                }
            }
            Self::Weather { value } => {
                weather_for(context.world, context.map)? == parse_weather(value)?
            }
            Self::WorldTag { name } => {
                let global = context
                    .world
                    .resource::<WorldConditions>()?
                    .tags
                    .contains(name);
                let local = if let Some(map) = context.map {
                    context
                        .world
                        .resource::<MapConditions>()?
                        .get(map)
                        .is_some_and(|area| area.tags.contains(name))
                } else {
                    false
                };
                global || local
            }
            Self::CharacterData { id, key, value } => {
                let npc = context
                    .world
                    .entities()
                    .find_map(|entity| context.world.get::<Npc>(entity).filter(|npc| npc.id == *id))
                    .ok_or_else(|| DialogueError::CharacterMissing(id.clone()))?;
                npc.data.get(key) == Some(value)
            }
            Self::All { conditions } => {
                for condition in conditions {
                    if !condition.evaluate(context)? {
                        return Ok(false);
                    }
                }
                true
            }
            Self::Any { conditions } => {
                for condition in conditions {
                    if condition.evaluate(context)? {
                        return Ok(true);
                    }
                }
                false
            }
            Self::Not { condition } => !condition.evaluate(context)?,
        })
    }
}

fn parse_weather(value: &str) -> Result<Weather, DialogueError> {
    match value {
        "clear" => Ok(Weather::Clear),
        "rain" => Ok(Weather::Rain),
        "snow" => Ok(Weather::Snow),
        "wind" => Ok(Weather::Wind),
        "storm" => Ok(Weather::Storm),
        _ => Err(DialogueError::Invalid(format!("unknown weather {value:?}"))),
    }
}
