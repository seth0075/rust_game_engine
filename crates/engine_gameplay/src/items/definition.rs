//! Item definitions: the shared, unchanging description of each kind of item.
//!
//! A definition says what an item *is* (its name, sprite, stack size, what it
//! does when used). It never changes while the game runs. What a player
//! carries are item *stacks* (see `stack.rs`), which point at a definition.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use super::ItemError;

/// A stable, human-readable item identifier such as `"food.apple"`.
///
/// Identifiers are what save files and data files refer to, so they must not
/// change once a game ships. They may contain lowercase ASCII letters,
/// digits, `_` and `.` (as a namespace separator).
// `try_from`/`into` make serde read and write the id as a plain string while
// still running the validation in `TryFrom<String>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ItemId(String);

impl ItemId {
    /// Validates and wraps an identifier.
    pub fn new(text: &str) -> Result<Self, ItemError> {
        let valid = !text.is_empty()
            && !text.starts_with('.')
            && !text.ends_with('.')
            && !text.contains("..")
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(ItemError::InvalidId(text.to_owned()))
        }
    }

    /// The identifier as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ItemId {
    type Error = ItemError;

    fn try_from(text: String) -> Result<Self, ItemError> {
        Self::new(&text)
    }
}

impl From<ItemId> for String {
    fn from(id: ItemId) -> String {
        id.0
    }
}

// Lets a `BTreeMap<ItemId, _>` be searched with a plain `&str`. This is only
// correct because `ItemId` orders exactly like its inner string.
impl Borrow<str> for ItemId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A custom property value: items carry these in their definition and, per
/// instance, in a stack's metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// `untagged` means the value is written as a bare TOML bool/number/string.
#[serde(untagged)]
pub enum PropertyValue {
    /// A true/false flag.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// A decimal number.
    Float(f64),
    /// Text.
    Text(String),
}

impl PropertyValue {
    /// The value as a bool, if it is one.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The value as an integer, if it is one.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// The value as a float. Integers convert, since `5` and `5.0` are the
    /// same quantity to most data files.
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => Some(*value as f64),
            _ => None,
        }
    }

    /// The value as text, if it is text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }
}

impl From<bool> for PropertyValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for PropertyValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for PropertyValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for PropertyValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

/// Named custom values. A `BTreeMap` keeps keys sorted, so comparing and
/// saving properties is deterministic.
pub type Properties = BTreeMap<String, PropertyValue>;

/// A broad grouping used for sorting, filtering and shop tabs.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ItemCategory {
    /// Hand tools such as a hoe or watering can.
    Tool,
    /// Seeds and saplings.
    Seed,
    /// Harvested produce.
    Crop,
    /// Food and drink.
    Food,
    /// Raw materials.
    Resource,
    /// Objects placed in the world.
    Furniture,
    /// Clothing, hats and accessories.
    Equipment,
    /// Anything else.
    #[default]
    Misc,
}

/// Where an item's picture comes from: a named region of a sprite atlas file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpriteRef {
    /// Atlas file, relative to the asset root (such as `"sprites.toml"`).
    pub atlas: String,
    /// Region name inside the atlas.
    pub region: String,
}

/// One effect of using an item. Effects are data: the item system reports
/// them as [`ItemEffectApplied`](super::ItemEffectApplied) events and the
/// game decides what each one means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum ItemEffect {
    /// Change a named stat by an amount (negative to harm).
    Modify {
        /// The stat, such as `"health"` or `"energy"`.
        stat: String,
        /// How much to add.
        amount: f32,
    },
    /// Show a message to the player.
    Message {
        /// The message text.
        text: String,
    },
    /// A game-defined effect.
    Custom {
        /// Name the game recognizes.
        name: String,
        /// A magnitude the game may use.
        #[serde(default)]
        value: f32,
    },
}

/// What using the item does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemAction {
    /// Used up when used; applies its effects.
    Consume {
        /// Effects applied on use.
        #[serde(default)]
        effects: Vec<ItemEffect>,
    },
    /// Spawns a prefab in the world at the target position.
    Place {
        /// Prefab file, relative to the asset root.
        prefab: String,
    },
    /// Moves into an equipment slot of the user.
    Equip {
        /// Slot name such as `"hat"`.
        slot: String,
    },
    /// Handled by a game-registered [`ItemHandler`](super::ItemHandler).
    Custom {
        /// The handler's registered name.
        name: String,
        /// Effects the handler may apply.
        #[serde(default)]
        effects: Vec<ItemEffect>,
    },
}

// Names built-in handlers answer to, so custom actions cannot shadow them.
pub(super) const RESERVED_ACTIONS: [&str; 3] = ["consume", "place", "equip"];

impl ItemAction {
    /// The name of the handler that runs this action.
    pub fn handler_key(&self) -> &str {
        match self {
            Self::Consume { .. } => "consume",
            Self::Place { .. } => "place",
            Self::Equip { .. } => "equip",
            Self::Custom { name, .. } => name,
        }
    }

    /// The configured effects (empty for actions that have none).
    pub fn effects(&self) -> &[ItemEffect] {
        match self {
            Self::Consume { effects } | Self::Custom { effects, .. } => effects,
            Self::Place { .. } | Self::Equip { .. } => &[],
        }
    }
}

fn default_max_stack() -> u32 {
    99
}

/// Everything fixed about one kind of item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDefinition {
    /// Stable identifier.
    pub id: ItemId,
    /// Display name.
    pub name: String,
    /// Longer description for tooltips.
    #[serde(default)]
    pub description: String,
    /// Picture, if any.
    #[serde(default)]
    pub sprite: Option<SpriteRef>,
    /// Broad grouping.
    #[serde(default)]
    pub category: ItemCategory,
    /// Free-form labels such as `"edible"`; a set, so order and repeats
    /// never matter.
    #[serde(default)]
    pub tags: BTreeSet<String>,
    /// Most items one stack may hold. `1` means the item never stacks.
    #[serde(default = "default_max_stack")]
    pub max_stack: u32,
    /// Whether every instance is individually identifiable.
    #[serde(default)]
    pub unique: bool,
    /// Custom values for game code to read.
    #[serde(default)]
    pub properties: Properties,
    /// What using the item does, if anything.
    #[serde(default)]
    pub action: Option<ItemAction>,
}

impl ItemDefinition {
    /// Starts a definition with defaults (category `Misc`, stacks of 99).
    pub fn new(id: &str, name: &str) -> Result<Self, ItemError> {
        Ok(Self {
            id: ItemId::new(id)?,
            name: name.to_owned(),
            description: String::new(),
            sprite: None,
            category: ItemCategory::Misc,
            tags: BTreeSet::new(),
            max_stack: default_max_stack(),
            unique: false,
            properties: Properties::new(),
            action: None,
        })
    }

    /// Sets the description.
    pub fn with_description(mut self, description: &str) -> Self {
        self.description = description.to_owned();
        self
    }

    /// Sets the sprite region.
    pub fn with_sprite(mut self, atlas: &str, region: &str) -> Self {
        self.sprite = Some(SpriteRef {
            atlas: atlas.to_owned(),
            region: region.to_owned(),
        });
        self
    }

    /// Sets the category.
    pub fn with_category(mut self, category: ItemCategory) -> Self {
        self.category = category;
        self
    }

    /// Adds a tag.
    pub fn with_tag(mut self, tag: &str) -> Self {
        self.tags.insert(tag.to_owned());
        self
    }

    /// Sets the maximum stack size.
    pub fn with_max_stack(mut self, max_stack: u32) -> Self {
        self.max_stack = max_stack;
        self
    }

    /// Makes every instance unique (which also means it cannot stack).
    pub fn with_unique(mut self) -> Self {
        self.unique = true;
        self.max_stack = 1;
        self
    }

    /// Sets a custom property.
    pub fn with_property(mut self, key: &str, value: impl Into<PropertyValue>) -> Self {
        self.properties.insert(key.to_owned(), value.into());
        self
    }

    /// Sets the use action.
    pub fn with_action(mut self, action: ItemAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Whether the item has the tag.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.contains(tag)
    }

    /// Checks the definition for mistakes a data file could contain.
    pub fn validate(&self) -> Result<(), ItemError> {
        let bad = |reason: String| ItemError::Invalid {
            id: self.id.clone(),
            reason,
        };
        if self.name.trim().is_empty() {
            return Err(bad("name is empty".into()));
        }
        if self.max_stack == 0 {
            return Err(bad("max_stack must be at least 1".into()));
        }
        if self.unique && self.max_stack != 1 {
            return Err(bad("unique items must have max_stack 1".into()));
        }
        for tag in &self.tags {
            let valid = !tag.is_empty()
                && tag
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
            if !valid {
                return Err(bad(format!(
                    "tag {tag:?} must be lowercase letters, digits, _ or -"
                )));
            }
        }
        if let Some(sprite) = &self.sprite
            && (sprite.atlas.is_empty() || sprite.region.is_empty())
        {
            return Err(bad("sprite needs an atlas and a region".into()));
        }
        for (key, value) in &self.properties {
            if key.is_empty() {
                return Err(bad("property names cannot be empty".into()));
            }
            if matches!(value, PropertyValue::Float(number) if !number.is_finite()) {
                return Err(bad(format!("property {key:?} is not a finite number")));
            }
        }
        if let Some(action) = &self.action {
            self.validate_action(action).map_err(bad)?;
        }
        Ok(())
    }

    fn validate_action(&self, action: &ItemAction) -> Result<(), String> {
        match action {
            ItemAction::Place { prefab } if prefab.is_empty() => {
                return Err("place action needs a prefab".into());
            }
            ItemAction::Equip { slot } if slot.is_empty() => {
                return Err("equip action needs a slot".into());
            }
            ItemAction::Custom { name, .. } if name.is_empty() => {
                return Err("custom action needs a name".into());
            }
            ItemAction::Custom { name, .. } if RESERVED_ACTIONS.contains(&name.as_str()) => {
                return Err(format!("custom action name {name:?} is reserved"));
            }
            _ => {}
        }
        for effect in action.effects() {
            match effect {
                ItemEffect::Modify { stat, amount } if stat.is_empty() || !amount.is_finite() => {
                    return Err("modify effect needs a stat and a finite amount".into());
                }
                ItemEffect::Message { text } if text.is_empty() => {
                    return Err("message effect needs text".into());
                }
                ItemEffect::Custom { name, value } if name.is_empty() || !value.is_finite() => {
                    return Err("custom effect needs a name and a finite value".into());
                }
                _ => {}
            }
        }
        Ok(())
    }
}
