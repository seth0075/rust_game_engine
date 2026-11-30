//! Prefabs: reusable entity templates described by data files.
//!
//! A prefab is a tree of nodes. Each node names components by string
//! (`"transform"`, `"sprite"`, ...) and gives each a TOML value. A
//! [`PrefabRegistry`] knows how to turn each name into a real component.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use super::{Persistent, SceneError};
use crate::{
    AssetManager, BodyKind, Character, Collider, Component, DataFile, Entity, MovementConfig,
    RenderLayer, Sprite, Transform2d, Vec2, Visibility, World,
};

/// One node of a prefab tree. It is the file format of a prefab.
///
/// ```toml
/// prefab = "prefabs/flower.toml"   # optional base prefab to start from
/// persistent = false               # survive scene changes?
///
/// [components.transform]           # overrides merge into the base's values
/// position = [32.0, 16.0]
///
/// [[children]]                     # child nodes, which may use prefabs too
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
// `deny_unknown_fields` turns typos in a data file into errors instead of
// silently ignoring them; `default` lets every field be left out.
#[serde(deny_unknown_fields, default)]
pub struct Prefab {
    /// Path of a base prefab (relative to the asset root). Its components
    /// are applied first and this node's components override them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefab: Option<String>,
    /// Whether the entity survives scene changes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub persistent: bool,
    /// Component values keyed by registered component name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<String, Value>,
    /// Child nodes, parented to this entity.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Prefab>,
}

impl Prefab {
    /// A node that instantiates the prefab file at `path` unchanged.
    pub fn from_path(path: impl Into<String>) -> Self {
        Self {
            prefab: Some(path.into()),
            ..Self::default()
        }
    }

    /// Serializes the prefab as TOML text.
    pub fn to_toml(&self) -> Result<String, SceneError> {
        toml::to_string_pretty(self).map_err(|error| SceneError::Serialize(error.to_string()))
    }

    /// Parses a prefab from TOML text.
    pub fn from_toml(text: &str) -> Result<Self, SceneError> {
        toml::from_str(text).map_err(|error| SceneError::Serialize(error.to_string()))
    }
}

/// Merges `over` into `base`: tables merge key by key, anything else is replaced.
fn merge_value(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Table(base), Value::Table(over)) => {
            for (key, value) in over {
                match base.get_mut(key) {
                    Some(existing) => merge_value(existing, value),
                    None => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, over) => *base = over.clone(),
    }
}

/// Follows `node`'s base-prefab chain and returns the merged node.
///
/// Every base path visited is pushed onto `stack` and left there; the caller
/// truncates it once the node (and its children) are done. A path that is
/// already on the stack means the prefabs include themselves.
fn resolve(
    assets: &mut AssetManager,
    node: &Prefab,
    stack: &mut Vec<String>,
) -> Result<Prefab, SceneError> {
    let Some(path) = &node.prefab else {
        return Ok(node.clone());
    };
    if stack.contains(path) {
        return Err(SceneError::PrefabCycle(path.clone()));
    }
    stack.push(path.clone());
    let handle = assets.load::<DataFile<Prefab>>(path)?;
    let base = assets
        .shared(&handle)
        .ok_or_else(|| SceneError::MissingPrefab(path.clone()))?;
    let mut merged = resolve(assets, &base.0, stack)?;
    for (name, value) in &node.components {
        match merged.components.get_mut(name) {
            Some(existing) => merge_value(existing, value),
            None => {
                merged.components.insert(name.clone(), value.clone());
            }
        }
    }
    merged.children.extend(node.children.iter().cloned());
    merged.persistent |= node.persistent;
    Ok(merged)
}

type LoadFn = Box<dyn Fn(&mut World, &mut AssetManager, Entity, &Value) -> Result<(), SceneError>>;
type SaveFn = Box<dyn Fn(&World, Entity) -> Result<Option<Value>, SceneError>>;

struct Entry {
    load: LoadFn,
    save: Option<SaveFn>,
}

/// Maps component names to the code that builds (and optionally saves) them.
///
/// Prefab files only contain text, so each component type that should be
/// usable from a file is registered under a name. The engine registers its own
/// components; games register theirs.
pub struct PrefabRegistry {
    entries: BTreeMap<String, Entry>,
}

impl std::fmt::Debug for PrefabRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.entries.keys()).finish()
    }
}

impl Default for PrefabRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl PrefabRegistry {
    /// A registry with no components at all.
    pub fn empty() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// A registry with the engine's components: `transform`, `visible`,
    /// `layer`, `sprite`, `collider`, and `character`.
    pub fn with_builtins() -> Self {
        let mut registry = Self::empty();
        registry.register_builtins();
        registry
    }

    /// Whether a component name is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Registered component names in alphabetical order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Registers a component type that can be read from and written to TOML
    /// directly through `serde`. This is the usual way for games to add components.
    pub fn register<T>(&mut self, name: &str)
    where
        T: Component + Serialize + DeserializeOwned,
    {
        self.register_with(
            name,
            |world, _assets, entity, value| {
                let component: T = value.clone().try_into().map_err(|error: toml::de::Error| {
                    SceneError::Component {
                        name: std::any::type_name::<T>().to_owned(),
                        message: error.to_string(),
                    }
                })?;
                world.insert(entity, component)?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<T>(entity)
                    .map(|component| {
                        Value::try_from(component)
                            .map_err(|error| SceneError::Serialize(error.to_string()))
                    })
                    .transpose()
            }),
        );
    }

    /// Registers a component with custom code, for types that need more than
    /// `serde` (for example a sprite that must load an image first).
    /// Passing `None` for `save` makes the component load-only.
    pub fn register_with(
        &mut self,
        name: &str,
        load: impl Fn(&mut World, &mut AssetManager, Entity, &Value) -> Result<(), SceneError> + 'static,
        save: Option<impl Fn(&World, Entity) -> Result<Option<Value>, SceneError> + 'static>,
    ) {
        self.entries.insert(
            name.to_owned(),
            Entry {
                load: Box::new(load),
                save: save.map(|save| Box::new(save) as SaveFn),
            },
        );
    }

    fn apply(
        &self,
        world: &mut World,
        assets: &mut AssetManager,
        entity: Entity,
        name: &str,
        value: &Value,
    ) -> Result<(), SceneError> {
        let entry = self
            .entries
            .get(name)
            .ok_or_else(|| SceneError::UnknownComponent(name.to_owned()))?;
        (entry.load)(world, assets, entity, value)
    }

    /// Creates the entity tree described by `root` and returns its root entity.
    ///
    /// If anything fails, every entity created so far is removed again, so a
    /// failed instantiation leaves the world as it was.
    pub fn instantiate(
        &self,
        world: &mut World,
        assets: &mut AssetManager,
        root: &Prefab,
    ) -> Result<Entity, SceneError> {
        let mut created = Vec::new();
        let result = self.spawn_node(world, assets, root, &mut Vec::new(), &mut created);
        if result.is_err() {
            for entity in created {
                // Ignore failures: the entity may already be gone.
                let _ = world.despawn(entity);
            }
        }
        result
    }

    /// Instantiates the prefab file at `path`, merging `overrides` (a table of
    /// component values, such as `transform.position`) over its components.
    pub fn instantiate_path(
        &self,
        world: &mut World,
        assets: &mut AssetManager,
        path: &str,
        overrides: &Table,
    ) -> Result<Entity, SceneError> {
        let mut root = Prefab::from_path(path);
        root.components = overrides
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        self.instantiate(world, assets, &root)
    }

    /// Checks that a prefab can be instantiated (known components, valid values,
    /// existing files, no include cycles) by building it in a throwaway world.
    pub fn validate(&self, assets: &mut AssetManager, root: &Prefab) -> Result<(), SceneError> {
        self.instantiate(&mut World::new(), assets, root).map(drop)
    }

    fn spawn_node(
        &self,
        world: &mut World,
        assets: &mut AssetManager,
        node: &Prefab,
        stack: &mut Vec<String>,
        created: &mut Vec<Entity>,
    ) -> Result<Entity, SceneError> {
        let mark = stack.len();
        let resolved = resolve(assets, node, stack)?;
        let entity = world.spawn_object(Transform2d::default())?;
        created.push(entity);
        // Apply the transform first: `character` starts from the position.
        if let Some(value) = resolved.components.get("transform") {
            self.apply(world, assets, entity, "transform", value)?;
        }
        for (name, value) in &resolved.components {
            if name != "transform" {
                self.apply(world, assets, entity, name, value)?;
            }
        }
        if resolved.persistent {
            world.insert(entity, Persistent)?;
        }
        for child in &resolved.children {
            let child = self.spawn_node(world, assets, child, stack, created)?;
            world.set_parent(child, Some(entity))?;
        }
        // Siblings may legitimately use the same prefab, so forget this
        // node's includes once it is complete.
        stack.truncate(mark);
        Ok(entity)
    }

    /// Describes an existing entity (and its children) as a prefab, using the
    /// components that were registered with a save function.
    pub fn capture(&self, world: &World, entity: Entity) -> Result<Prefab, SceneError> {
        let mut components = BTreeMap::new();
        for (name, entry) in &self.entries {
            if let Some(save) = &entry.save
                && let Some(value) = save(world, entity)?
            {
                components.insert(name.clone(), value);
            }
        }
        let children = world
            .children(entity)
            .iter()
            .map(|&child| self.capture(world, child))
            .collect::<Result<_, _>>()?;
        Ok(Prefab {
            prefab: None,
            persistent: world.has::<Persistent>(entity),
            components,
            children,
        })
    }
}

// The private "def" types below mirror engine components in a serde-friendly
// shape (plain arrays instead of `glam` vectors).

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct TransformDef {
    position: [f32; 2],
    rotation: f32,
    scale: [f32; 2],
}

impl Default for TransformDef {
    fn default() -> Self {
        Self {
            position: [0.0; 2],
            rotation: 0.0,
            scale: [1.0; 2],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum BodyDef {
    Static,
    Dynamic,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ColliderDef {
    #[serde(default)]
    offset: [f32; 2],
    size: [f32; 2],
    #[serde(default = "dynamic")]
    body: BodyDef,
    #[serde(default = "first_layer")]
    layers: u32,
    #[serde(default = "every_layer")]
    mask: u32,
    #[serde(default)]
    trigger: bool,
}

fn dynamic() -> BodyDef {
    BodyDef::Dynamic
}

fn first_layer() -> u32 {
    1
}

fn every_layer() -> u32 {
    u32::MAX
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct CharacterDef {
    walk_speed: f32,
    run_speed: f32,
    acceleration: f32,
}

impl Default for CharacterDef {
    fn default() -> Self {
        let config = MovementConfig::default();
        Self {
            walk_speed: config.walk_speed,
            run_speed: config.run_speed,
            acceleration: config.acceleration,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpriteDef {
    atlas: String,
    region: String,
    size: Option<[f32; 2]>,
    origin: Option<[f32; 2]>,
    #[serde(default)]
    flip_x: bool,
    #[serde(default)]
    flip_y: bool,
    tint: Option<[f32; 3]>,
    opacity: Option<f32>,
}

fn parse<T: DeserializeOwned>(name: &str, value: &Value) -> Result<T, SceneError> {
    value
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| SceneError::Component {
            name: name.to_owned(),
            message: error.to_string(),
        })
}

fn to_value<T: Serialize>(value: &T) -> Result<Value, SceneError> {
    Value::try_from(value).map_err(|error| SceneError::Serialize(error.to_string()))
}

impl PrefabRegistry {
    fn register_builtins(&mut self) {
        self.register_with(
            "transform",
            |world, _, entity, value| {
                let def: TransformDef = parse("transform", value)?;
                world.set_transform(
                    entity,
                    Transform2d {
                        position: Vec2::from_array(def.position),
                        rotation: def.rotation,
                        scale: Vec2::from_array(def.scale),
                    },
                )?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<Transform2d>(entity)
                    .map(|t| {
                        to_value(&TransformDef {
                            position: t.position.to_array(),
                            rotation: t.rotation,
                            scale: t.scale.to_array(),
                        })
                    })
                    .transpose()
            }),
        );
        self.register_with(
            "visible",
            |world, _, entity, value| {
                let visible: bool = parse("visible", value)?;
                world.set_visible(entity, visible)?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<Visibility>(entity)
                    .map(|visibility| to_value(&visibility.0))
                    .transpose()
            }),
        );
        self.register_with(
            "layer",
            |world, _, entity, value| {
                let layer: i32 = parse("layer", value)?;
                world.set_layer(entity, layer)?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<RenderLayer>(entity)
                    .map(|layer| to_value(&layer.0))
                    .transpose()
            }),
        );
        self.register_with(
            "collider",
            |world, _, entity, value| {
                let def: ColliderDef = parse("collider", value)?;
                let mut collider =
                    Collider::new(Vec2::from_array(def.offset), Vec2::from_array(def.size))?;
                collider.body = match def.body {
                    BodyDef::Static => BodyKind::Static,
                    BodyDef::Dynamic => BodyKind::Dynamic,
                };
                collider.layers = def.layers;
                collider.mask = def.mask;
                collider.trigger = def.trigger;
                world.set_collider(entity, collider)?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<Collider>(entity)
                    .map(|c| {
                        to_value(&ColliderDef {
                            offset: c.offset.to_array(),
                            size: c.size.to_array(),
                            body: match c.body {
                                BodyKind::Static => BodyDef::Static,
                                BodyKind::Dynamic => BodyDef::Dynamic,
                            },
                            layers: c.layers,
                            mask: c.mask,
                            trigger: c.trigger,
                        })
                    })
                    .transpose()
            }),
        );
        self.register_with(
            "character",
            |world, _, entity, value| {
                let def: CharacterDef = parse("character", value)?;
                world.add_character(
                    entity,
                    MovementConfig {
                        walk_speed: def.walk_speed,
                        run_speed: def.run_speed,
                        acceleration: def.acceleration,
                    },
                )?;
                Ok(())
            },
            Some(|world: &World, entity| {
                world
                    .get::<Character>(entity)
                    .map(|character| {
                        let config = character.config();
                        to_value(&CharacterDef {
                            walk_speed: config.walk_speed,
                            run_speed: config.run_speed,
                            acceleration: config.acceleration,
                        })
                    })
                    .transpose()
            }),
        );
        // Sprites reference an image, so they can be loaded but not saved.
        self.register_with(
            "sprite",
            |world, assets, entity, value| {
                let def: SpriteDef = parse("sprite", value)?;
                let atlas = assets.atlas(&def.atlas)?;
                let region = atlas.region(&def.region)?;
                let mut sprite = Sprite::new(atlas.texture().clone());
                sprite.region = region;
                sprite.size = def
                    .size
                    .unwrap_or([region.width as f32, region.height as f32]);
                if let Some(origin) = def.origin {
                    sprite.origin = origin;
                }
                sprite.flip_x = def.flip_x;
                sprite.flip_y = def.flip_y;
                if let Some(tint) = def.tint {
                    sprite.tint = tint;
                }
                if let Some(opacity) = def.opacity {
                    sprite.opacity = opacity;
                }
                world.set_sprite(entity, sprite)?;
                Ok(())
            },
            None::<fn(&World, Entity) -> Result<Option<Value>, SceneError>>,
        );
    }
}
