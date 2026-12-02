use std::collections::{BTreeMap, BTreeSet};

use rust_game_engine::{
    Character, Component, Entity, GridCoord, TileId, Tilemap, Transform2d, World,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::SaveError;
use engine_gameplay::{
    GameClockSnapshot, GameState, GameplayProgress, Inventory, ItemRegistry, Lifecycle,
    LifecycleRegistry, Npc, NpcRegistry, NpcSave, ObjectHealth, ObjectRegistry, ObjectSave,
    ProcessingRegistry, ProcessingStation, Statistics, WorldObject, save_npc,
};

/// Stable, game-assigned identity, independent of a runtime ECS entity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PersistentId(String);

impl PersistentId {
    /// Creates a nonempty stable identity.
    pub fn new(id: impl Into<String>) -> Result<Self, SaveError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(SaveError::Invalid("empty persistent entity ID".into()));
        }
        Ok(Self(id))
    }

    /// Stable identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Component for PersistentId {}

/// Save-slot information supplied by the game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveMetadata {
    /// Player-facing name.
    pub name: String,
    /// Unix timestamp in seconds, set by the host.
    pub saved_at_unix: u64,
    /// Total play time in seconds.
    pub play_seconds: u64,
    /// Game-specific location or chapter description.
    pub location: String,
}

/// A persistent entity, excluding GPU handles, event queues, and other runtime state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySnapshot {
    /// World-space position, if applicable.
    pub position: Option<[f32; 2]>,
    /// Inventory including slot restrictions and item instance metadata.
    pub inventory: Option<Inventory>,
    /// NPC identity and state, reconstructed using its definition.
    pub npc: Option<NpcSave>,
    /// Placed object state, reconstructed using its definition.
    pub object: Option<ObjectSave>,
    /// Time-dependent lifecycle state.
    pub lifecycle: Option<Lifecycle>,
    /// Processing queue, job, and station inventories.
    pub processing: Option<ProcessingStation>,
    /// Character statistics, excluding pending change events.
    pub statistics: Option<Statistics>,
    /// Stable references to other persistent entities.
    pub references: BTreeMap<String, PersistentId>,
    /// Game-defined serializable components, including unsupported or missing content.
    pub components: BTreeMap<String, Value>,
}

/// A single replacement or removal of a tile in an original map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TileChange {
    /// Layer index in the original map.
    pub layer: usize,
    /// Tile coordinates.
    pub x: i32,
    /// Tile coordinates.
    pub y: i32,
    /// Replacement tile ID, or `None` for an empty cell.
    pub tile: Option<u32>,
}

/// Modifications applied after the host reloads the original map.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapSnapshot {
    /// Changed cells.
    pub tiles: Vec<TileChange>,
    /// Stable IDs of original map objects removed by the player.
    pub removed_objects: BTreeSet<PersistentId>,
}

/// A referenced definition that is unavailable; the snapshot is left intact.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingContent {
    /// Definition category, such as `item` or `npc`.
    pub kind: &'static str,
    /// Missing definition identifier.
    pub id: String,
}

impl MapSnapshot {
    /// Applies changes to a freshly loaded map atomically. Unknown tiles are
    /// reported to the host, while the snapshot remains intact.
    pub fn apply_tiles(&self, map: &mut Tilemap) -> Result<(), SaveError> {
        let mut staged = map.clone();
        for change in &self.tiles {
            let coord = GridCoord::new(change.x, change.y);
            match change.tile {
                Some(id) => {
                    staged.set_tile(change.layer, coord, TileId(id))?;
                }
                None => {
                    staged.remove_tile(change.layer, coord)?;
                }
            }
        }
        *map = staged;
        Ok(())
    }
}

/// Portable persistent data; the game explicitly selects which state to capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveData {
    /// Information shown in a slot selector.
    pub metadata: SaveMetadata,
    /// Persistent story flags and variables.
    pub flags: GameState,
    /// Clock progress, interpreted using the host's current clock configuration.
    pub clock: Option<GameClockSnapshot>,
    /// All persistent entities, keyed by stable identity.
    pub entities: BTreeMap<PersistentId, EntitySnapshot>,
    /// Modified maps, keyed by the game's map definition ID.
    pub maps: BTreeMap<String, MapSnapshot>,
    /// Game-specific resources such as clock, quest, and progression snapshots.
    pub resources: BTreeMap<String, Value>,
}

impl SaveData {
    /// Creates an empty save with the supplied metadata.
    pub fn new(metadata: SaveMetadata) -> Self {
        Self {
            metadata,
            flags: GameState::default(),
            clock: None,
            entities: BTreeMap::new(),
            maps: BTreeMap::new(),
            resources: BTreeMap::new(),
        }
    }

    /// Checks structural invariants without requiring game content to be installed.
    pub fn validate(&self) -> Result<(), SaveError> {
        if self.metadata.name.trim().is_empty() {
            return Err(SaveError::Invalid("empty save name".into()));
        }
        let mut unique_items = BTreeSet::new();
        for (id, entity) in &self.entities {
            if id.as_str().trim().is_empty()
                || entity
                    .position
                    .is_some_and(|p| p.iter().any(|v| !v.is_finite()))
                || entity.npc.as_ref().is_some_and(|npc| {
                    npc.id.trim().is_empty()
                        || npc.map.trim().is_empty()
                        || npc.position.iter().any(|v| !v.is_finite())
                })
                || entity
                    .object
                    .as_ref()
                    .is_some_and(|object| object.id.trim().is_empty() || object.rotation > 3)
                || entity.lifecycle.as_ref().is_some_and(|life| {
                    life.definition.trim().is_empty()
                        || !life.progress_minutes.is_finite()
                        || life.progress_minutes < 0.0
                        || life.map.as_ref().is_some_and(|map| map.trim().is_empty())
                })
                || entity
                    .processing
                    .as_ref()
                    .is_some_and(|station| !station.valid_snapshot())
                || entity
                    .statistics
                    .as_ref()
                    .is_some_and(|stats| !stats.valid_snapshot())
            {
                return Err(SaveError::Invalid(format!(
                    "invalid entity {}",
                    id.as_str()
                )));
            }
            let inventories = entity.inventory.iter().chain(
                entity
                    .processing
                    .iter()
                    .flat_map(|station| [station.input(), station.output()]),
            );
            for inventory in inventories {
                for (_, stack) in inventory.iter() {
                    if stack.item().as_str().trim().is_empty()
                        || stack.quantity() == 0
                        || (stack.unique_id().is_some() && stack.quantity() != 1)
                        || stack.unique_id().is_some_and(|unique| {
                            unique.get() == 0 || !unique_items.insert(unique.get())
                        })
                    {
                        return Err(SaveError::Invalid(format!(
                            "invalid inventory on entity {}",
                            id.as_str()
                        )));
                    }
                }
            }
            if entity
                .references
                .iter()
                .any(|(name, target)| name.trim().is_empty() || target.as_str().trim().is_empty())
                || entity.components.keys().any(|name| name.trim().is_empty())
            {
                return Err(SaveError::Invalid(format!(
                    "invalid component on {}",
                    id.as_str()
                )));
            }
        }
        for (name, map) in &self.maps {
            let mut cells = BTreeSet::new();
            if name.trim().is_empty()
                || map
                    .removed_objects
                    .iter()
                    .any(|id| id.as_str().trim().is_empty())
                || map
                    .tiles
                    .iter()
                    .any(|tile| !cells.insert((tile.layer, tile.x, tile.y)))
            {
                return Err(SaveError::Invalid(format!("invalid map {name}")));
            }
        }
        if self.resources.keys().any(|key| key.trim().is_empty()) {
            return Err(SaveError::Invalid("empty resource name".into()));
        }
        Ok(())
    }

    /// Lists references that cannot be resolved, without discarding them.
    pub fn unresolved_references(&self) -> Vec<(&PersistentId, &str, &PersistentId)> {
        self.entities
            .iter()
            .flat_map(|(id, entity)| {
                entity.references.iter().filter_map(move |(name, target)| {
                    (!self.entities.contains_key(target)).then_some((id, name.as_str(), target))
                })
            })
            .collect()
    }

    /// Finds missing item definitions without discarding the corresponding stacks.
    /// Existing definitions are checked against stack size and slot restrictions.
    pub fn validate_items(&self, registry: &ItemRegistry) -> Result<Vec<String>, SaveError> {
        self.validate()?;
        let mut missing = BTreeSet::new();
        for entity in self.entities.values() {
            let inventories = entity.inventory.iter().chain(
                entity
                    .processing
                    .iter()
                    .flat_map(|station| [station.input(), station.output()]),
            );
            for inventory in inventories {
                for slot in inventory.slots() {
                    if let Some(stack) = slot.stack() {
                        match registry.get(stack.item().as_str()) {
                            None => {
                                missing.insert(stack.item().as_str().to_owned());
                            }
                            Some(definition)
                                if stack.quantity() > definition.max_stack
                                    || definition.unique != stack.unique_id().is_some()
                                    || !slot.accepts(definition) =>
                            {
                                return Err(SaveError::Invalid(format!(
                                    "saved stack conflicts with item definition {}",
                                    stack.item().as_str()
                                )));
                            }
                            Some(_) => {}
                        }
                    }
                }
            }
        }
        Ok(missing.into_iter().collect())
    }

    /// Reports unresolved built-in definitions without substituting or discarding them.
    pub fn missing_content(
        &self,
        items: &ItemRegistry,
        npcs: &NpcRegistry,
        objects: &ObjectRegistry,
        lifecycles: &LifecycleRegistry,
        processing: &ProcessingRegistry,
    ) -> Result<Vec<MissingContent>, SaveError> {
        let mut missing = BTreeSet::new();
        for id in self.validate_items(items)? {
            missing.insert(MissingContent { kind: "item", id });
        }
        for entity in self.entities.values() {
            if let Some(npc) = &entity.npc
                && npcs.get(&npc.id).is_none()
            {
                missing.insert(MissingContent {
                    kind: "npc",
                    id: npc.id.clone(),
                });
            }
            if let Some(object) = &entity.object
                && objects.get(&object.id).is_none()
            {
                missing.insert(MissingContent {
                    kind: "object",
                    id: object.id.clone(),
                });
            }
            if let Some(life) = &entity.lifecycle {
                match lifecycles.get(&life.definition) {
                    None => {
                        missing.insert(MissingContent {
                            kind: "lifecycle",
                            id: life.definition.clone(),
                        });
                    }
                    Some(definition) if life.stage >= definition.stages.len() => {
                        return Err(SaveError::Invalid(format!(
                            "saved lifecycle stage no longer exists in {}",
                            life.definition
                        )));
                    }
                    Some(_) => {}
                }
            }
            if let Some(station) = &entity.processing {
                let active = station.active().map(|job| job.recipe());
                for id in active.into_iter().chain(station.queued_recipes()) {
                    if processing.get(id).is_none() {
                        missing.insert(MissingContent {
                            kind: "processing_recipe",
                            id: id.into(),
                        });
                    }
                }
            }
        }
        Ok(missing.into_iter().collect())
    }

    /// Reserves restored unique item IDs before the game creates new items.
    pub fn reserve_unique_item_ids(&self, registry: &ItemRegistry) -> Result<(), SaveError> {
        self.validate()?;
        let highest = self
            .entities
            .values()
            .flat_map(|entity| {
                entity.inventory.iter().chain(
                    entity
                        .processing
                        .iter()
                        .flat_map(|station| [station.input(), station.output()]),
                )
            })
            .flat_map(|inventory| inventory.iter().filter_map(|(_, stack)| stack.unique_id()))
            .map(|id| id.get())
            .max()
            .unwrap_or(0);
        registry.reserve_unique_ids_through(highest);
        Ok(())
    }
}

/// Resolves stable IDs to the entities currently present in a world.
pub fn persistent_entities(world: &World) -> Result<BTreeMap<PersistentId, Entity>, SaveError> {
    let mut entities = BTreeMap::new();
    for entity in world.entities() {
        if let Some(id) = world.get::<PersistentId>(entity)
            && (id.as_str().trim().is_empty() || entities.insert(id.clone(), entity).is_some())
        {
            return Err(SaveError::Invalid(format!(
                "duplicate or invalid entity ID {}",
                id.as_str()
            )));
        }
    }
    Ok(entities)
}

/// Captures supported components of entities explicitly marked with persistent IDs.
/// Games must separately capture custom components, resources, and references.
pub fn capture_entities(
    world: &World,
) -> Result<BTreeMap<PersistentId, EntitySnapshot>, SaveError> {
    let mut snapshots = BTreeMap::new();
    for (id, entity) in persistent_entities(world)? {
        let position = if let Some(character) = world.get::<Character>(entity) {
            Some(character.position().to_array())
        } else if world.get::<Transform2d>(entity).is_some() {
            Some(
                world
                    .world_transform(entity)?
                    .w_axis
                    .truncate()
                    .truncate()
                    .to_array(),
            )
        } else {
            None
        };
        let npc = if world.get::<Npc>(entity).is_some() {
            Some(save_npc(world, entity)?)
        } else {
            None
        };
        let object = world.get::<WorldObject>(entity).map(|object| ObjectSave {
            id: object.id.to_string(),
            x: object.origin.x,
            y: object.origin.y,
            rotation: object.rotation,
            state: object.state.clone(),
            health: world
                .get::<ObjectHealth>(entity)
                .map(|health| health.current),
        });
        snapshots.insert(
            id,
            EntitySnapshot {
                position,
                inventory: world.get::<Inventory>(entity).cloned(),
                npc,
                object,
                lifecycle: world.get::<Lifecycle>(entity).cloned(),
                processing: world.get::<ProcessingStation>(entity).cloned(),
                statistics: world
                    .get::<GameplayProgress>(entity)
                    .map(|progress| progress.statistics.clone()),
                ..EntitySnapshot::default()
            },
        );
    }
    Ok(snapshots)
}
