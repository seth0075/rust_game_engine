//! Describing kinds of world objects (a chest, a fence, a tree) as data.

use std::collections::HashMap;
use std::fmt;

use crate::interaction::InteractionOption;
use crate::items::SpriteRef;

use super::WorldObjectError;

/// A stable identifier for a kind of world object, such as `"furniture.chest"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(String);

impl ObjectId {
    /// Creates an identifier.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How many tiles an object covers, before rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footprint {
    /// Tiles wide.
    pub width: u32,
    /// Tiles tall.
    pub height: u32,
}

impl Footprint {
    /// A footprint of `width` by `height` tiles.
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// One tile.
    pub const fn single() -> Self {
        Self::new(1, 1)
    }

    /// The size after `quarter_turns` of rotation: odd turns swap the sides.
    pub fn rotated(self, quarter_turns: u8) -> Self {
        if quarter_turns % 2 == 1 {
            Self::new(self.height, self.width)
        } else {
            self
        }
    }
}

/// Whether an object blocks movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectCollision {
    /// Characters walk through it.
    #[default]
    None,
    /// A static collider covering the whole footprint.
    Solid,
}

/// Moves an object from one state to another when something triggers it.
///
/// Triggers are plain names; an interaction whose action has the same name
/// fires the transition (see [`WorldObjectsPlugin`](super::WorldObjectsPlugin)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateTransition {
    /// The trigger name.
    pub trigger: String,
    /// The state the object must be in.
    pub from: String,
    /// The state it moves to.
    pub to: String,
}

impl StateTransition {
    /// A transition from `from` to `to` on `trigger`.
    pub fn new(trigger: &str, from: &str, to: &str) -> Self {
        Self {
            trigger: trigger.into(),
            from: from.into(),
            to: to.into(),
        }
    }
}

/// One line of a drop table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDrop {
    /// The item that drops.
    pub item: String,
    /// Fewest dropped.
    pub min: u32,
    /// Most dropped.
    pub max: u32,
    /// Chance of this line dropping at all, from 0 to 100.
    pub chance: u8,
}

impl ObjectDrop {
    /// An always-dropping line of `min..=max` items.
    pub fn new(item: &str, min: u32, max: u32) -> Self {
        Self {
            item: item.into(),
            min,
            max,
            chance: 100,
        }
    }

    /// Sets the percent chance.
    pub fn chance(mut self, percent: u8) -> Self {
        self.chance = percent;
        self
    }
}

/// Everything that defines a kind of world object.
#[derive(Debug, Clone)]
pub struct ObjectDefinition {
    /// The identifier.
    pub id: ObjectId,
    /// Display name.
    pub name: String,
    /// A prefab file to instantiate, relative to the asset root. Without one
    /// the object is built from the fields below.
    pub prefab: Option<String>,
    /// A picture used when there is no prefab.
    pub sprite: Option<SpriteRef>,
    /// The item that places this object, and that removing it returns.
    pub item: Option<String>,
    /// Size in tiles, before rotation.
    pub footprint: Footprint,
    /// Collision behavior.
    pub collision: ObjectCollision,
    /// What the player can do with it (turned into an `Interactable`).
    pub interactions: Vec<InteractionOption>,
    /// The state a new object starts in.
    pub initial_state: String,
    /// Allowed state changes.
    pub transitions: Vec<StateTransition>,
    /// Hit points; `None` means it cannot be damaged.
    pub max_health: Option<u32>,
    /// What it drops when destroyed.
    pub drops: Vec<ObjectDrop>,
    /// Terrain names the tiles must have. Empty means anywhere.
    pub terrain: Vec<String>,
    /// Whether it may be rotated when placed.
    pub rotatable: bool,
    /// Whether it survives scene switches.
    pub persistent: bool,
    /// Draw layer.
    pub layer: i32,
}

impl ObjectDefinition {
    /// A one-tile, non-solid, indestructible object in the `"default"` state.
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: ObjectId::new(id),
            name: name.into(),
            prefab: None,
            sprite: None,
            item: None,
            footprint: Footprint::single(),
            collision: ObjectCollision::None,
            interactions: Vec::new(),
            initial_state: "default".into(),
            transitions: Vec::new(),
            max_health: None,
            drops: Vec::new(),
            terrain: Vec::new(),
            rotatable: false,
            persistent: false,
            layer: 3,
        }
    }

    /// Sets the prefab.
    pub fn prefab(mut self, path: &str) -> Self {
        self.prefab = Some(path.into());
        self
    }

    /// Sets the sprite.
    pub fn sprite(mut self, atlas: &str, region: &str) -> Self {
        self.sprite = Some(SpriteRef {
            atlas: atlas.into(),
            region: region.into(),
        });
        self
    }

    /// Sets the placing item.
    pub fn item(mut self, item: &str) -> Self {
        self.item = Some(item.into());
        self
    }

    /// Sets the footprint.
    pub fn footprint(mut self, width: u32, height: u32) -> Self {
        self.footprint = Footprint::new(width, height);
        self
    }

    /// Makes it block movement.
    pub fn solid(mut self) -> Self {
        self.collision = ObjectCollision::Solid;
        self
    }

    /// Adds an interaction option.
    pub fn interaction(mut self, option: InteractionOption) -> Self {
        self.interactions.push(option);
        self
    }

    /// Sets the starting state.
    pub fn initial_state(mut self, state: &str) -> Self {
        self.initial_state = state.into();
        self
    }

    /// Adds a state transition.
    pub fn transition(mut self, transition: StateTransition) -> Self {
        self.transitions.push(transition);
        self
    }

    /// Makes it destructible with `health` hit points.
    pub fn health(mut self, health: u32) -> Self {
        self.max_health = Some(health);
        self
    }

    /// Adds a drop-table line.
    pub fn drop(mut self, drop: ObjectDrop) -> Self {
        self.drops.push(drop);
        self
    }

    /// Requires one of these terrain names under every covered tile.
    pub fn terrain(mut self, names: &[&str]) -> Self {
        self.terrain = names.iter().map(|name| (*name).to_owned()).collect();
        self
    }

    /// Allows rotation when placing.
    pub fn rotatable(mut self) -> Self {
        self.rotatable = true;
        self
    }

    /// Keeps it across scene switches.
    pub fn persistent(mut self) -> Self {
        self.persistent = true;
        self
    }

    fn validate(&self) -> Result<(), WorldObjectError> {
        let invalid = |reason: &str| WorldObjectError::InvalidDefinition {
            id: self.id.to_string(),
            reason: reason.to_owned(),
        };
        if self.footprint.width == 0 || self.footprint.height == 0 {
            return Err(invalid("the footprint must be at least 1x1"));
        }
        if self.max_health == Some(0) {
            return Err(invalid("health must be above zero"));
        }
        if self
            .drops
            .iter()
            .any(|drop| drop.min > drop.max || drop.chance > 100)
        {
            return Err(invalid("a drop needs min <= max and a chance of 0-100"));
        }
        if self
            .transitions
            .iter()
            .any(|t| t.trigger.is_empty() || t.from == t.to)
        {
            return Err(invalid("a transition needs a trigger and a new state"));
        }
        Ok(())
    }
}

/// All known kinds of world objects. Lives in the world as a resource.
#[derive(Debug, Clone, Default)]
pub struct ObjectRegistry {
    // `HashMap` looks definitions up by identifier text.
    objects: HashMap<ObjectId, ObjectDefinition>,
}

impl ObjectRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and adds a definition.
    pub fn register(&mut self, definition: ObjectDefinition) -> Result<(), WorldObjectError> {
        definition.validate()?;
        if self.objects.contains_key(&definition.id) {
            return Err(WorldObjectError::DuplicateObject(definition.id.to_string()));
        }
        self.objects.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// Looks a definition up.
    pub fn get(&self, id: &str) -> Option<&ObjectDefinition> {
        self.objects.get(&ObjectId::new(id))
    }

    /// The object that the given item places, if any.
    pub fn for_item(&self, item: &str) -> Option<&ObjectDefinition> {
        self.objects
            .values()
            .find(|definition| definition.item.as_deref() == Some(item))
    }

    /// How many definitions are registered.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }
}
