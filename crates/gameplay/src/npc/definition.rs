use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use rust_game_engine::{
    AnimationController, AnimationSet, Character, Collider, Component, CompositeAnimator,
    Direction, Entity, MovementConfig, Sprite, Transform2d, Vec2, World,
};
use serde::{Deserialize, Serialize};

use super::{Behavior, NpcBrain, NpcError, NpcSchedule};
use crate::Interactor;

/// Distances and decision frequency for an NPC.
#[derive(Debug, Clone)]
pub struct AiParameters {
    /// Maximum distance at which a target is perceived.
    pub perception_range: f32,
    /// Observers farther away than this use the slower decision interval.
    pub distant_distance: f32,
    /// Time between decisions for nearby NPCs.
    pub near_interval: Duration,
    /// Time between decisions for distant NPCs.
    pub far_interval: Duration,
    /// Waypoint arrival tolerance in world units.
    pub arrival_radius: f32,
}

impl Default for AiParameters {
    fn default() -> Self {
        Self {
            perception_range: 80.0,
            distant_distance: 300.0,
            near_interval: Duration::from_millis(100),
            far_interval: Duration::from_secs(1),
            arrival_radius: 1.0,
        }
    }
}

impl AiParameters {
    pub(super) fn validate(&self) -> Result<(), NpcError> {
        if !self.perception_range.is_finite()
            || self.perception_range < 0.0
            || !self.distant_distance.is_finite()
            || self.distant_distance < 0.0
            || !self.arrival_radius.is_finite()
            || self.arrival_radius < 0.0
            || self.near_interval.is_zero()
            || self.far_interval < self.near_interval
        {
            return Err(NpcError::Invalid("AI distances or decision intervals"));
        }
        Ok(())
    }
}

/// A reusable character definition. Animation data is shared between NPCs.
#[derive(Debug, Clone)]
pub struct NpcDefinition {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Animation set containing an `idle` state.
    pub animations: Arc<AnimationSet>,
    /// Sprite dimensions in world units.
    pub size: Vec2,
    /// Character controller settings.
    pub movement: MovementConfig,
    /// Optional collision shape, required for tile-aware movement.
    pub collider: Option<Collider>,
    /// Behavior used when no schedule or interruption applies.
    pub default_behavior: Behavior,
    /// Daily schedule.
    pub schedule: NpcSchedule,
    /// AI settings.
    pub ai: AiParameters,
}

/// Definitions indexed by their stable identifier.
#[derive(Debug, Default, Clone)]
pub struct NpcRegistry(BTreeMap<String, NpcDefinition>);

impl NpcRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and registers a definition.
    pub fn register(&mut self, definition: NpcDefinition) -> Result<(), NpcError> {
        if definition.id.trim().is_empty()
            || definition.name.trim().is_empty()
            || !definition.size.is_finite()
            || definition.size.min_element() <= 0.0
        {
            return Err(NpcError::Invalid("NPC id, name, or sprite size"));
        }
        definition.ai.validate()?;
        definition.schedule.validate()?;
        definition.default_behavior.validate()?;
        if let Some(collider) = &definition.collider {
            collider
                .validate()
                .map_err(|_| NpcError::Invalid("NPC collider"))?;
        }
        Character::new(definition.movement, Vec2::ZERO)?;
        AnimationController::new(definition.animations.clone(), "idle", Direction::Down)?;
        if self.0.contains_key(&definition.id) {
            return Err(NpcError::Duplicate(definition.id));
        }
        self.0.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// Looks up a registered definition.
    pub fn get(&self, id: &str) -> Option<&NpcDefinition> {
        self.0.get(id)
    }
}

/// Persistent identity and game-defined data on an NPC entity.
#[derive(Debug, Clone)]
pub struct Npc {
    /// Definition identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Current map identifier.
    pub map: String,
    /// Game-specific persistent values.
    pub data: BTreeMap<String, String>,
}

impl Component for Npc {}

/// Serializable NPC identity, location, and game-defined data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NpcSave {
    /// Definition identifier.
    pub id: String,
    /// Map containing the NPC.
    pub map: String,
    /// World-space position.
    pub position: [f32; 2],
    /// Game-defined state.
    pub data: BTreeMap<String, String>,
}

/// Instantiates an NPC with sprite, character controller and AI components.
pub fn spawn_npc(
    world: &mut World,
    registry: &NpcRegistry,
    id: &str,
    map: &str,
    position: Vec2,
) -> Result<Entity, NpcError> {
    let definition = registry
        .get(id)
        .ok_or_else(|| NpcError::Unknown(id.to_owned()))?;
    if map.trim().is_empty() || !position.is_finite() {
        return Err(NpcError::Invalid("NPC map or position"));
    }
    if world
        .entities()
        .any(|entity| world.get::<Npc>(entity).is_some_and(|npc| npc.id == id))
    {
        return Err(NpcError::AlreadySpawned(id.to_owned()));
    }
    let controller =
        AnimationController::new(definition.animations.clone(), "idle", Direction::Down)?;
    let mut sprite = Sprite::new(definition.animations.texture().clone());
    controller.apply_to_sprite(&mut sprite);
    sprite.size = definition.size.to_array();
    let entity = world.spawn_object(Transform2d {
        position,
        ..Transform2d::default()
    })?;
    world.set_sprite(entity, sprite)?;
    if let Some(collider) = definition.collider {
        world.set_collider(entity, collider)?;
    }
    world.add_character(entity, definition.movement)?;
    world.insert(entity, CompositeAnimator::new(controller))?;
    world.insert(entity, Interactor::new())?;
    world.insert(
        entity,
        Npc {
            id: definition.id.clone(),
            name: definition.name.clone(),
            map: map.to_owned(),
            data: BTreeMap::new(),
        },
    )?;
    world.insert(
        entity,
        NpcBrain::new(
            definition.default_behavior.clone(),
            definition.schedule.clone(),
            definition.ai.clone(),
        ),
    )?;
    Ok(entity)
}

/// Extracts persistent NPC data from a live entity.
pub fn save_npc(world: &World, entity: Entity) -> Result<NpcSave, NpcError> {
    let npc = world.get::<Npc>(entity).ok_or(NpcError::Missing {
        entity,
        component: "Npc",
    })?;
    let position = world
        .get::<Character>(entity)
        .ok_or(NpcError::Missing {
            entity,
            component: "Character",
        })?
        .position();
    Ok(NpcSave {
        id: npc.id.clone(),
        map: npc.map.clone(),
        position: position.to_array(),
        data: npc.data.clone(),
    })
}

/// Instantiates a saved NPC and restores its game-defined data.
pub fn restore_npc(
    world: &mut World,
    registry: &NpcRegistry,
    save: &NpcSave,
) -> Result<Entity, NpcError> {
    let entity = spawn_npc(
        world,
        registry,
        &save.id,
        &save.map,
        Vec2::from_array(save.position),
    )?;
    world
        .get_mut::<Npc>(entity)
        .expect("spawned NPC has its component")
        .data = save.data.clone();
    Ok(entity)
}
