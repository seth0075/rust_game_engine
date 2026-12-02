//! Placed world objects: components, the occupancy grid, and the operations
//! that place, move, damage, change and remove them.

use std::collections::HashMap;

use rust_game_engine::{
    AssetManager, BodyKind, Collider, Component, Entity, GridCoord, PrefabRegistry, Sprite,
    Transform2d, Vec2, World,
};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use super::WorldObjectError;
use super::definition::{ObjectCollision, ObjectDefinition, ObjectId, ObjectRegistry};
use super::pickups::spawn_pickup;
use crate::interaction::Interactable;
use crate::inventory::{ItemSprites, with_registry};
use crate::items::SpriteRef;

/// Marks an entity as an instance of a world object and records its state.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldObject {
    /// Which kind of object this is.
    pub id: ObjectId,
    /// The tile at the bottom-left corner of its footprint.
    pub origin: GridCoord,
    /// Quarter turns (0 to 3).
    pub rotation: u8,
    /// Its current state name.
    pub state: String,
    /// Every tile it covers.
    pub cells: Vec<GridCoord>,
}

impl Component for WorldObject {}

/// Hit points of a destructible object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectHealth {
    /// Hit points left.
    pub current: u32,
    /// Hit points when new.
    pub max: u32,
}

impl Component for ObjectHealth {}

/// Which tiles are taken, plus the rules for where objects may go.
///
/// Lives in the world as a resource. Tile coordinates are `x` right and `y`
/// up; a tile's corner is at `tile * tile_size`.
pub struct ObjectGrid {
    tile_size: Vec2,
    // Inclusive-exclusive: tiles `0..width` by `0..height`.
    bounds: Option<(i32, i32)>,
    occupied: HashMap<GridCoord, Entity>,
    // A boxed closure answers "what terrain is under this tile?".
    terrain: Option<Box<dyn Fn(GridCoord) -> Option<String>>>,
}

impl Default for ObjectGrid {
    fn default() -> Self {
        Self::new(Vec2::splat(16.0))
    }
}

impl ObjectGrid {
    /// A grid with square-ish tiles of `tile_size` world units and no bounds.
    pub fn new(tile_size: Vec2) -> Self {
        Self {
            tile_size,
            bounds: None,
            occupied: HashMap::new(),
            terrain: None,
        }
    }

    /// Limits objects to tiles `0..width` by `0..height`.
    pub fn with_bounds(mut self, width: i32, height: i32) -> Self {
        self.bounds = Some((width, height));
        self
    }

    /// Supplies the terrain lookup used by terrain requirements.
    pub fn set_terrain(&mut self, lookup: impl Fn(GridCoord) -> Option<String> + 'static) {
        self.terrain = Some(Box::new(lookup));
    }

    /// The tile size in world units.
    pub fn tile_size(&self) -> Vec2 {
        self.tile_size
    }

    /// The tile containing a world position.
    pub fn tile_at(&self, position: Vec2) -> GridCoord {
        GridCoord::new(
            (position.x / self.tile_size.x).floor() as i32,
            (position.y / self.tile_size.y).floor() as i32,
        )
    }

    /// The world position of a tile's bottom-left corner.
    pub fn tile_min(&self, tile: GridCoord) -> Vec2 {
        Vec2::new(
            tile.x as f32 * self.tile_size.x,
            tile.y as f32 * self.tile_size.y,
        )
    }

    fn in_bounds(&self, tile: GridCoord) -> bool {
        match self.bounds {
            Some((width, height)) => {
                tile.x >= 0 && tile.y >= 0 && tile.x < width && tile.y < height
            }
            None => true,
        }
    }
}

/// A small deterministic random source for drop tables.
#[derive(Debug, Clone)]
pub struct ObjectRng(u64);

impl ObjectRng {
    /// Starts a sequence from `seed`.
    pub fn new(seed: u64) -> Self {
        // A zero state would stay zero forever with xorshift.
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        // xorshift64: three shift-and-xor steps scramble the bits.
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

impl Default for ObjectRng {
    fn default() -> Self {
        Self::new(0x9E37_79B9_7F4A_7C15)
    }
}

macro_rules! object_events {
    ($($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $field:ident : $ty:ty),* $(,)? })*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, PartialEq)]
            pub struct $name {
                $($(#[$fdoc])* pub $field: $ty,)*
            }
        )*
    };
}

object_events! {
    /// An object was placed or restored.
    ObjectPlaced {
        /// The new entity.
        entity: Entity,
        /// Its kind.
        id: ObjectId,
        /// Its origin tile.
        origin: GridCoord,
    }
    /// An object was removed without being destroyed.
    ObjectRemoved {
        /// The (now gone) entity.
        entity: Entity,
        /// Its kind.
        id: ObjectId,
        /// Where it was.
        origin: GridCoord,
    }
    /// An object moved or was rotated.
    ObjectMoved {
        /// The entity.
        entity: Entity,
        /// The old origin.
        from: GridCoord,
        /// The new origin.
        to: GridCoord,
    }
    /// An object took damage.
    ObjectDamaged {
        /// The entity.
        entity: Entity,
        /// Damage dealt.
        amount: u32,
        /// Hit points left.
        remaining: u32,
    }
    /// An object ran out of hit points and was removed.
    ObjectDestroyed {
        /// The (now gone) entity.
        entity: Entity,
        /// Its kind.
        id: ObjectId,
        /// Where it was.
        origin: GridCoord,
    }
    /// An object changed state.
    ObjectStateChanged {
        /// The entity.
        entity: Entity,
        /// The old state.
        from: String,
        /// The new state.
        to: String,
    }
}

/// What a hit did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DamageOutcome {
    /// The object survived.
    Damaged {
        /// Hit points left.
        remaining: u32,
    },
    /// The object was destroyed and its drops spawned.
    Destroyed,
}

/// A saved object, for writing to a save file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectSave {
    /// The kind's identifier.
    pub id: String,
    /// Origin tile x.
    pub x: i32,
    /// Origin tile y.
    pub y: i32,
    /// Quarter turns.
    pub rotation: u8,
    /// State name.
    pub state: String,
    /// Hit points left, if destructible.
    pub health: Option<u32>,
}

// Cloning the definition ends the registry borrow, so callers can then
// change the world freely.
pub(super) fn definition(world: &World, id: &str) -> Result<ObjectDefinition, WorldObjectError> {
    world
        .resource::<ObjectRegistry>()?
        .get(id)
        .cloned()
        .ok_or_else(|| WorldObjectError::UnknownObject(id.to_owned()))
}

/// The tiles a footprint covers when placed at `origin` with `rotation`.
pub fn footprint_cells(
    definition: &ObjectDefinition,
    origin: GridCoord,
    rotation: u8,
) -> Vec<GridCoord> {
    let size = definition.footprint.rotated(rotation);
    let mut cells = Vec::new();
    for dy in 0..size.height as i32 {
        for dx in 0..size.width as i32 {
            cells.push(GridCoord::new(origin.x + dx, origin.y + dy));
        }
    }
    cells
}

/// The live object occupying a tile, if any.
pub fn object_at(world: &World, tile: GridCoord) -> Option<Entity> {
    let grid = world.resource::<ObjectGrid>().ok()?;
    let entity = *grid.occupied.get(&tile)?;
    // Scene switches can despawn objects behind the grid's back.
    world.is_alive(entity).then_some(entity)
}

/// Checks that `id` could be placed at `origin`: it must be known, rotatable
/// if rotated, inside the bounds, on free tiles, and on the right terrain.
/// `ignore` is an object that is about to move and so does not block itself.
pub fn check_placement(
    world: &World,
    id: &str,
    origin: GridCoord,
    rotation: u8,
    ignore: Option<Entity>,
) -> Result<(), WorldObjectError> {
    let definition = definition(world, id)?;
    if !rotation.is_multiple_of(4) && !definition.rotatable {
        return Err(WorldObjectError::NotRotatable(definition.id.to_string()));
    }
    let grid = world.resource::<ObjectGrid>()?;
    for tile in footprint_cells(&definition, origin, rotation) {
        if !grid.in_bounds(tile) {
            return Err(WorldObjectError::OutOfBounds(tile));
        }
        if let Some(&occupant) = grid.occupied.get(&tile)
            && Some(occupant) != ignore
            && world.is_alive(occupant)
        {
            return Err(WorldObjectError::Occupied(tile));
        }
        if !definition.terrain.is_empty() {
            let found = grid.terrain.as_ref().and_then(|lookup| lookup(tile));
            if !found
                .as_ref()
                .is_some_and(|name| definition.terrain.contains(name))
            {
                return Err(WorldObjectError::WrongTerrain { tile, found });
            }
        }
    }
    Ok(())
}

pub(super) fn size_and_center(
    world: &World,
    definition: &ObjectDefinition,
    origin: GridCoord,
    rotation: u8,
) -> Result<(Vec2, Vec2), WorldObjectError> {
    let grid = world.resource::<ObjectGrid>()?;
    let tiles = definition.footprint.rotated(rotation);
    let size = Vec2::new(
        tiles.width as f32 * grid.tile_size.x,
        tiles.height as f32 * grid.tile_size.y,
    );
    Ok((size, grid.tile_min(origin) + size * 0.5))
}

/// A sprite for an atlas region, if the `ItemSprites` resource has the atlas.
pub(super) fn sprite_for(world: &World, sprite: &SpriteRef, size: Vec2) -> Option<Sprite> {
    let sprites = world.resource::<ItemSprites>().ok()?;
    let (texture, region) = sprites.lookup(sprite)?;
    let mut result = Sprite::new(texture);
    result.region = region;
    result.size = [size.x, size.y];
    Some(result)
}

pub(super) fn position_of(world: &World, entity: Entity) -> Result<Vec2, WorldObjectError> {
    let matrix = world.world_transform(entity)?;
    Ok(Vec2::new(matrix.w_axis.x, matrix.w_axis.y))
}

fn instantiate_prefab(
    world: &mut World,
    path: &str,
    center: Vec2,
) -> Result<Entity, WorldObjectError> {
    // The prefab's own `transform` is replaced by one at the object's center.
    let mut transform = Table::new();
    transform.insert(
        "position".into(),
        Value::Array(vec![
            Value::Float(f64::from(center.x)),
            Value::Float(f64::from(center.y)),
        ]),
    );
    let mut overrides = Table::new();
    overrides.insert("transform".into(), Value::Table(transform));
    // `resource_scope` lends a resource out of the world while the closure
    // also uses the world; each layer returns a Result, hence `???`.
    Ok(
        world.resource_scope::<PrefabRegistry, _>(|world, registry| {
            world.resource_scope::<AssetManager, _>(|world, assets| {
                registry.instantiate_path(world, assets, path, &overrides)
            })
        })???,
    )
}

// Adds everything an object needs on top of its bare entity.
fn decorate(
    world: &mut World,
    entity: Entity,
    definition: &ObjectDefinition,
    object: WorldObject,
    size: Vec2,
    health: Option<u32>,
) -> Result<(), WorldObjectError> {
    if definition.prefab.is_none() {
        if let Some(sprite) = &definition.sprite
            && let Some(sprite) = sprite_for(world, sprite, size)
        {
            world.set_sprite(entity, sprite)?;
        }
        world.set_layer(entity, definition.layer)?;
    }
    if definition.collision == ObjectCollision::Solid {
        world.set_collider(
            entity,
            Collider {
                body: BodyKind::Static,
                ..Collider::new(Vec2::ZERO, size)?
            },
        )?;
    }
    if !definition.interactions.is_empty() {
        let interactable = definition
            .interactions
            .iter()
            .cloned()
            .fold(Interactable::new(size), Interactable::option);
        world.insert(entity, interactable)?;
    }
    if let Some(max) = definition.max_health {
        world.insert(
            entity,
            ObjectHealth {
                current: health.unwrap_or(max).min(max),
                max,
            },
        )?;
    }
    if definition.persistent {
        world.mark_persistent(entity)?;
    }
    let mut grid = world.resource_mut::<ObjectGrid>()?;
    for cell in &object.cells {
        grid.occupied.insert(*cell, entity);
    }
    drop(grid);
    world.insert(entity, object)?;
    Ok(())
}

// Builds the entity without checking placement rules.
pub(super) fn spawn_unchecked(
    world: &mut World,
    definition: &ObjectDefinition,
    origin: GridCoord,
    rotation: u8,
    state: Option<String>,
    health: Option<u32>,
) -> Result<Entity, WorldObjectError> {
    let rotation = rotation % 4;
    let (size, center) = size_and_center(world, definition, origin, rotation)?;
    let entity = match &definition.prefab {
        Some(path) => instantiate_prefab(world, path, center)?,
        None => world.spawn_object(Transform2d {
            position: center,
            ..Transform2d::default()
        })?,
    };
    let object = WorldObject {
        id: definition.id.clone(),
        origin,
        rotation,
        state: state.unwrap_or_else(|| definition.initial_state.clone()),
        cells: footprint_cells(definition, origin, rotation),
    };
    if let Err(error) = decorate(world, entity, definition, object, size, health) {
        // Do not leave a half-built object behind.
        let _ = world.despawn(entity);
        return Err(error);
    }
    Ok(entity)
}

/// Places a new object after checking the placement rules.
pub fn place_object(
    world: &mut World,
    id: &str,
    origin: GridCoord,
    rotation: u8,
) -> Result<Entity, WorldObjectError> {
    check_placement(world, id, origin, rotation, None)?;
    let definition = definition(world, id)?;
    let entity = spawn_unchecked(world, &definition, origin, rotation, None, None)?;
    world.send_event(ObjectPlaced {
        entity,
        id: definition.id,
        origin,
    })?;
    Ok(entity)
}

fn object_of(world: &World, entity: Entity) -> Result<WorldObject, WorldObjectError> {
    world
        .get::<WorldObject>(entity)
        .cloned()
        .ok_or(WorldObjectError::NotAnObject(entity))
}

fn vacate(world: &World, entity: Entity, object: &WorldObject) -> Result<(), WorldObjectError> {
    let mut grid = world.resource_mut::<ObjectGrid>()?;
    for cell in &object.cells {
        // Only clear tiles that still point at this entity.
        if grid.occupied.get(cell) == Some(&entity) {
            grid.occupied.remove(cell);
        }
    }
    Ok(())
}

/// Removes an object. With `give_item` its placing item drops as a pickup.
pub fn remove_object(
    world: &mut World,
    entity: Entity,
    give_item: bool,
) -> Result<(), WorldObjectError> {
    let object = object_of(world, entity)?;
    let definition = definition(world, object.id.as_str())?;
    let center = position_of(world, entity)?;
    vacate(world, entity, &object)?;
    world.despawn(entity)?;
    if give_item && let Some(item) = &definition.item {
        drop_item(world, item, 1, center)?;
    }
    world.send_event(ObjectRemoved {
        entity,
        id: object.id,
        origin: object.origin,
    })?;
    Ok(())
}

/// Moves (and optionally rotates) an object, checking the new spot first.
pub fn relocate_object(
    world: &mut World,
    entity: Entity,
    origin: GridCoord,
    rotation: u8,
) -> Result<(), WorldObjectError> {
    let object = object_of(world, entity)?;
    check_placement(world, object.id.as_str(), origin, rotation, Some(entity))?;
    let definition = definition(world, object.id.as_str())?;
    let rotation = rotation % 4;
    let (size, center) = size_and_center(world, &definition, origin, rotation)?;
    vacate(world, entity, &object)?;
    world.set_transform(
        entity,
        Transform2d {
            position: center,
            ..Transform2d::default()
        },
    )?;
    if let Some(collider) = world.get_mut::<Collider>(entity) {
        collider.size = size;
    }
    if let Some(interactable) = world.get_mut::<Interactable>(entity) {
        interactable.size = size;
    }
    let cells = footprint_cells(&definition, origin, rotation);
    let mut grid = world.resource_mut::<ObjectGrid>()?;
    for cell in &cells {
        grid.occupied.insert(*cell, entity);
    }
    drop(grid);
    if let Some(stored) = world.get_mut::<WorldObject>(entity) {
        stored.origin = origin;
        stored.rotation = rotation;
        stored.cells = cells;
    }
    world.send_event(ObjectMoved {
        entity,
        from: object.origin,
        to: origin,
    })?;
    Ok(())
}

// Spawns a pickup for `quantity` of `item` (nothing if the quantity is 0).
fn drop_item(
    world: &mut World,
    item: &str,
    quantity: u32,
    at: Vec2,
) -> Result<(), WorldObjectError> {
    if quantity == 0 {
        return Ok(());
    }
    let stack = with_registry(world, |_, registry| registry.create_stack(item, quantity))??;
    spawn_pickup(world, stack, at)?;
    Ok(())
}

fn roll(world: &World) -> u64 {
    world
        .resource_mut::<ObjectRng>()
        .map(|mut rng| rng.next())
        .unwrap_or(0)
}

/// Hurts a destructible object. At zero hit points it drops its drop table
/// and is removed.
pub fn damage_object(
    world: &mut World,
    entity: Entity,
    amount: u32,
) -> Result<DamageOutcome, WorldObjectError> {
    let remaining = {
        let health = world
            .get_mut::<ObjectHealth>(entity)
            .ok_or(WorldObjectError::NotDestructible(entity))?;
        health.current = health.current.saturating_sub(amount);
        health.current
    };
    world.send_event(ObjectDamaged {
        entity,
        amount,
        remaining,
    })?;
    if remaining > 0 {
        return Ok(DamageOutcome::Damaged { remaining });
    }
    let object = object_of(world, entity)?;
    let definition = definition(world, object.id.as_str())?;
    let center = position_of(world, entity)?;
    for line in &definition.drops {
        if roll(world) % 100 >= u64::from(line.chance) {
            continue;
        }
        let span = u64::from(line.max - line.min) + 1;
        let quantity = line.min + (roll(world) % span) as u32;
        drop_item(world, &line.item, quantity, center)?;
    }
    remove_object(world, entity, false)?;
    world.send_event(ObjectDestroyed {
        entity,
        id: object.id,
        origin: object.origin,
    })?;
    Ok(DamageOutcome::Destroyed)
}

/// Fires `trigger` on an object. If one of its transitions matches the
/// current state, the state changes and `true` is returned.
pub fn trigger_object(
    world: &mut World,
    entity: Entity,
    trigger: &str,
) -> Result<bool, WorldObjectError> {
    let object = object_of(world, entity)?;
    let definition = definition(world, object.id.as_str())?;
    let Some(transition) = definition
        .transitions
        .iter()
        .find(|t| t.trigger == trigger && t.from == object.state)
    else {
        return Ok(false);
    };
    if let Some(stored) = world.get_mut::<WorldObject>(entity) {
        stored.state = transition.to.clone();
    }
    world.send_event(ObjectStateChanged {
        entity,
        from: transition.from.clone(),
        to: transition.to.clone(),
    })?;
    Ok(true)
}

/// Captures every object so it can be written to a save file.
pub fn save_objects(world: &World) -> Result<Vec<ObjectSave>, WorldObjectError> {
    let mut saves = Vec::new();
    world.query::<&WorldObject>(|entity, object| {
        saves.push((
            entity,
            ObjectSave {
                id: object.id.to_string(),
                x: object.origin.x,
                y: object.origin.y,
                rotation: object.rotation,
                state: object.state.clone(),
                health: None,
            },
        ));
    })?;
    // Health is a different component, so it is looked up per entity.
    let mut saves: Vec<ObjectSave> = saves
        .into_iter()
        .map(|(entity, mut save)| {
            save.health = world.get::<ObjectHealth>(entity).map(|h| h.current);
            save
        })
        .collect();
    saves.sort_by(|a, b| (a.y, a.x, &a.id).cmp(&(b.y, b.x, &b.id)));
    Ok(saves)
}

/// Recreates saved objects. If any fails, the ones already created are
/// removed again and the error is returned.
pub fn restore_objects(
    world: &mut World,
    saves: &[ObjectSave],
) -> Result<Vec<Entity>, WorldObjectError> {
    let mut created = Vec::new();
    for save in saves {
        let result = restore_one(world, save);
        match result {
            Ok(entity) => created.push(entity),
            Err(error) => {
                for entity in created {
                    let _ = remove_object(world, entity, false);
                }
                return Err(error);
            }
        }
    }
    Ok(created)
}

fn restore_one(world: &mut World, save: &ObjectSave) -> Result<Entity, WorldObjectError> {
    let origin = GridCoord::new(save.x, save.y);
    check_placement(world, &save.id, origin, save.rotation, None)?;
    let definition = definition(world, &save.id)?;
    let entity = spawn_unchecked(
        world,
        &definition,
        origin,
        save.rotation,
        Some(save.state.clone()),
        save.health,
    )?;
    world.send_event(ObjectPlaced {
        entity,
        id: definition.id,
        origin,
    })?;
    Ok(entity)
}
