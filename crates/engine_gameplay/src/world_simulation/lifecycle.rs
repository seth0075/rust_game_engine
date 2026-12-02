use std::collections::BTreeMap;

use rust_game_engine::{Component, Entity, Sprite, World};

use crate::inventory::ItemSprites;
use crate::items::SpriteRef;

use super::SimulationError;
use super::environment::growth_multiplier;

/// One named lifecycle stage and the time needed to leave it.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleStageDefinition {
    /// Stable stage name, such as `"seedling"` or `"ripe"`.
    pub name: String,
    /// Game-world minutes spent here before trying the next stage.
    pub duration_minutes: u64,
    /// Sprite to apply while the object is in this stage.
    pub sprite: Option<SpriteRef>,
    /// Optional condition flag required to leave this stage.
    pub requires_condition: Option<String>,
}

impl LifecycleStageDefinition {
    /// Creates a stage that lasts for `duration_minutes`.
    pub fn new(name: &str, duration_minutes: u64) -> Self {
        Self {
            name: name.to_owned(),
            duration_minutes,
            sprite: None,
            requires_condition: None,
        }
    }

    /// Sets the sprite shown during this stage.
    pub fn sprite(mut self, atlas: &str, region: &str) -> Self {
        self.sprite = Some(SpriteRef {
            atlas: atlas.to_owned(),
            region: region.to_owned(),
        });
        self
    }

    /// Requires a condition flag before this stage can advance.
    pub fn requiring(mut self, condition: &str) -> Self {
        self.requires_condition = Some(condition.to_owned());
        self
    }
}

/// Lifecycle stages for a crop, tree, crystal, incubating creature or
/// another time-dependent entity.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleDefinition {
    /// Stable id.
    pub id: String,
    /// Ordered stages.
    pub stages: Vec<LifecycleStageDefinition>,
    /// Whether the last stage returns to the first after its duration.
    pub renewable: bool,
}

impl LifecycleDefinition {
    /// Creates a lifecycle definition.
    pub fn new(id: &str, stages: impl IntoIterator<Item = LifecycleStageDefinition>) -> Self {
        Self {
            id: id.to_owned(),
            stages: stages.into_iter().collect(),
            renewable: false,
        }
    }

    /// Makes the final stage cycle back to the first when its duration ends.
    pub fn renewable(mut self) -> Self {
        self.renewable = true;
        self
    }
}

/// Validated lifecycle definitions.
#[derive(Debug, Clone, Default)]
pub struct LifecycleRegistry {
    definitions: BTreeMap<String, LifecycleDefinition>,
}

impl LifecycleRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and adds one definition.
    pub fn register(&mut self, definition: LifecycleDefinition) -> Result<(), SimulationError> {
        if definition.id.trim().is_empty()
            || definition.stages.is_empty()
            || definition.stages.iter().any(|stage| {
                stage.name.trim().is_empty()
                    || stage.duration_minutes == 0
                    || stage
                        .requires_condition
                        .as_ref()
                        .is_some_and(String::is_empty)
            })
        {
            return Err(SimulationError::InvalidLifecycle(definition.id));
        }
        if self.definitions.contains_key(&definition.id) {
            return Err(SimulationError::DuplicateDefinition(definition.id));
        }
        self.definitions.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// Finds a lifecycle definition.
    pub fn get(&self, id: &str) -> Option<&LifecycleDefinition> {
        self.definitions.get(id)
    }
}

/// Per-entity lifecycle progress in game-world minutes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Lifecycle {
    /// Lifecycle definition id.
    pub definition: String,
    /// Current zero-based stage.
    pub stage: usize,
    /// Fractional minutes elapsed in the current stage.
    pub progress_minutes: f64,
    /// Optional area id used for environment growth modifiers.
    pub map: Option<String>,
}

impl Lifecycle {
    /// Starts an entity at the first stage.
    pub fn new(definition: &str) -> Self {
        Self {
            definition: definition.to_owned(),
            stage: 0,
            progress_minutes: 0.0,
            map: None,
        }
    }

    /// Associates the lifecycle with a named map/area.
    pub fn on_map(mut self, map: &str) -> Self {
        self.map = Some(map.to_owned());
        self
    }
}

impl Component for Lifecycle {}

/// Emitted when an entity enters a new lifecycle stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifecycleStageChanged {
    /// Entity whose stage changed.
    pub entity: Entity,
    /// Lifecycle id.
    pub definition: String,
    /// Previous stage name.
    pub from: String,
    /// New stage name.
    pub to: String,
}

/// Advances lifecycle stages by the elapsed game time and applies configured
/// sprites when the stage changes.
pub fn advance_lifecycles(world: &mut World, game_minutes: f64) -> Result<(), SimulationError> {
    if !game_minutes.is_finite() || game_minutes < 0.0 {
        return Err(SimulationError::InvalidLifecycleDelta);
    }
    let registry = world.resource::<LifecycleRegistry>()?.clone();
    let mut entities = Vec::new();
    world.query::<&Lifecycle>(|entity, _| entities.push(entity))?;
    for entity in entities {
        let Some(mut lifecycle) = world.get::<Lifecycle>(entity).cloned() else {
            continue;
        };
        let definition = registry
            .get(&lifecycle.definition)
            .ok_or_else(|| SimulationError::UnknownDefinition(lifecycle.definition.clone()))?;
        if lifecycle.stage >= definition.stages.len() {
            return Err(SimulationError::InvalidLifecycle(
                lifecycle.definition.clone(),
            ));
        }
        let modifier = growth_multiplier(world, lifecycle.map.as_deref())?;
        lifecycle.progress_minutes += game_minutes * f64::from(modifier);
        let mut changes = Vec::new();
        loop {
            let stage = &definition.stages[lifecycle.stage];
            if lifecycle.progress_minutes < stage.duration_minutes as f64 {
                break;
            }
            if let Some(condition) = &stage.requires_condition
                && !super::environment::has_condition(world, lifecycle.map.as_deref(), condition)
            {
                break;
            }
            lifecycle.progress_minutes -= stage.duration_minutes as f64;
            let next = if lifecycle.stage + 1 < definition.stages.len() {
                Some(lifecycle.stage + 1)
            } else if definition.renewable {
                Some(0)
            } else {
                None
            };
            let Some(next) = next else {
                lifecycle.progress_minutes = 0.0;
                break;
            };
            let previous = definition.stages[lifecycle.stage].name.clone();
            let current = definition.stages[next].name.clone();
            lifecycle.stage = next;
            changes.push((previous, current));
        }
        if let Some(stage) = definition.stages.get(lifecycle.stage)
            && let Some(sprite) = &stage.sprite
        {
            set_stage_sprite(world, entity, sprite)?;
        }
        *world
            .get_mut::<Lifecycle>(entity)
            .ok_or(SimulationError::MissingComponent {
                entity,
                component: std::any::type_name::<Lifecycle>(),
            })? = lifecycle.clone();
        for (from, to) in changes {
            world.send_event(LifecycleStageChanged {
                entity,
                definition: lifecycle.definition.clone(),
                from,
                to,
            })?;
        }
    }
    Ok(())
}

fn set_stage_sprite(
    world: &mut World,
    entity: Entity,
    sprite_ref: &SpriteRef,
) -> Result<(), SimulationError> {
    let (texture, region) = world
        .resource::<ItemSprites>()?
        .lookup(sprite_ref)
        .ok_or_else(|| SimulationError::UnknownSprite(sprite_ref.clone()))?;
    let sprite = match world.get::<Sprite>(entity).cloned() {
        Some(mut sprite) => {
            sprite.texture = texture;
            sprite.region = region;
            sprite
        }
        None => {
            let mut sprite = Sprite::new(texture);
            sprite.region = region;
            sprite
        }
    };
    world.set_sprite(entity, sprite)?;
    Ok(())
}
