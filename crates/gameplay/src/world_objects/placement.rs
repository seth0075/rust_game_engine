//! Placing objects from the hotbar: choosing a tile, previewing, validating
//! and consuming the item.

use rust_game_engine::{
    Component, Entity, GridCoord, Input, KeyCode, MouseButton, Sprite, Transform2d, World,
};

use super::WorldObjectError;
use super::definition::{ObjectId, ObjectRegistry};
use super::objects::{
    ObjectGrid, check_placement, definition, footprint_cells, object_at, place_object,
    remove_object, size_and_center, sprite_for,
};
use crate::interaction::InteractionCursor;
use crate::inventory::{Hotbar, Inventory, InventoryRef, with_inventory};

/// Lets an entity place objects from its hotbar. `rotation` is the current
/// quarter-turn setting (only used by rotatable objects).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placer {
    /// Quarter turns, 0 to 3.
    pub rotation: u8,
}

impl Component for Placer {}

/// Input bindings for placing and removing objects.
#[derive(Debug, Clone, Copy)]
pub struct PlacementConfig {
    /// Mouse button that places the previewed object.
    pub place_button: MouseButton,
    /// Key that rotates the preview.
    pub rotate_key: KeyCode,
    /// Key that removes the object under the cursor (returning its item).
    pub remove_key: KeyCode,
}

impl Default for PlacementConfig {
    fn default() -> Self {
        Self {
            place_button: MouseButton::Left,
            rotate_key: KeyCode::Tab,
            remove_key: KeyCode::Delete,
        }
    }
}

/// Sent when placing from the hotbar failed, with a readable reason.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacementFailed {
    /// Who tried.
    pub user: Entity,
    /// Why it failed.
    pub reason: String,
}

/// The current placement preview: what would be placed where, and whether
/// that is allowed. Also owns the translucent "ghost" sprite.
#[derive(Default)]
pub struct PlacementPreview {
    ghost: Option<Entity>,
    shown: Option<(ObjectId, u8)>,
    object: Option<ObjectId>,
    target: Option<GridCoord>,
    problem: Option<String>,
}

impl PlacementPreview {
    /// The object that would be placed, if a placeable item is selected.
    pub fn object(&self) -> Option<&ObjectId> {
        self.object.as_ref()
    }

    /// The origin tile under the cursor.
    pub fn target(&self) -> Option<GridCoord> {
        self.target
    }

    /// Whether placing right now would succeed.
    pub fn is_valid(&self) -> bool {
        self.object.is_some() && self.target.is_some() && self.problem.is_none()
    }

    /// Why placing would fail, if it would.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The ghost sprite's entity, while a preview is showing.
    pub fn ghost(&self) -> Option<Entity> {
        self.ghost
    }
}

/// The hotbar slot and object kind of the selected placeable item.
pub fn selected_placeable(world: &World, user: Entity) -> Option<(usize, ObjectId)> {
    let slot = world.get::<Hotbar>(user)?.active_slot()?;
    let stack = world.get::<Inventory>(user)?.get(slot)?;
    let registry = world.resource::<ObjectRegistry>().ok()?;
    let object = registry.for_item(stack.item().as_str())?;
    Some((slot, object.id.clone()))
}

/// Places the object for the user's selected hotbar item and consumes one
/// of that item. Either both happen or neither does.
pub fn place_from_hotbar(
    world: &mut World,
    user: Entity,
    origin: GridCoord,
    rotation: u8,
) -> Result<Entity, WorldObjectError> {
    let (slot, id) = selected_placeable(world, user).ok_or(WorldObjectError::NotPlaceable)?;
    let entity = place_object(world, id.as_str(), origin, rotation)?;
    let taken = with_inventory(world, InventoryRef::backpack(user), |inventory| {
        inventory.take(slot, Some(1))
    });
    // `Err` from either layer means the item was not taken: undo the placement.
    if let Err(error) = taken
        .map_err(WorldObjectError::from)
        .and_then(|r| r.map_err(Into::into))
    {
        remove_object(world, entity, false)?;
        return Err(error);
    }
    Ok(entity)
}

fn first_placer(world: &World) -> Result<Option<(Entity, u8)>, WorldObjectError> {
    let mut best: Option<(Entity, u8)> = None;
    world.query::<&Placer>(|entity, placer| {
        if best.is_none_or(|(current, _)| entity < current) {
            best = Some((entity, placer.rotation));
        }
    })?;
    Ok(best)
}

fn cursor_tile(world: &World) -> Option<GridCoord> {
    let cursor = world.resource::<InteractionCursor>().ok()?.0?;
    Some(world.resource::<ObjectGrid>().ok()?.tile_at(cursor))
}

/// Turns clicks and keys into placement, rotation and removal.
pub(super) fn input_system(world: &mut World) -> Result<(), WorldObjectError> {
    let Ok(input) = world.resource::<Input>() else {
        return Ok(());
    };
    let config = world
        .resource::<PlacementConfig>()
        .map_or_else(|_| PlacementConfig::default(), |config| *config);
    let keys_free = !input.keyboard_blocked();
    let rotate = keys_free && input.key_pressed(config.rotate_key);
    let remove = keys_free && input.key_pressed(config.remove_key);
    let place = !input.pointer_blocked() && input.mouse_pressed(config.place_button);
    drop(input);
    let Some((user, rotation)) = first_placer(world)? else {
        return Ok(());
    };

    if rotate && let Some((_, id)) = selected_placeable(world, user) {
        // Objects that cannot rotate stay at zero.
        let rotatable = definition(world, id.as_str())?.rotatable;
        if let Some(placer) = world.get_mut::<Placer>(user) {
            placer.rotation = if rotatable { (rotation + 1) % 4 } else { 0 };
        }
    }
    let Some(tile) = cursor_tile(world) else {
        return Ok(());
    };
    if place && selected_placeable(world, user).is_some() {
        let rotation = world.get::<Placer>(user).map_or(0, |p| p.rotation);
        if let Err(error) = place_from_hotbar(world, user, tile, rotation) {
            world.send_event(PlacementFailed {
                user,
                reason: error.to_string(),
            })?;
        }
    } else if remove && let Some(object) = object_at(world, tile) {
        remove_object(world, object, true)?;
    }
    Ok(())
}

/// Keeps the ghost sprite and preview state in sync with the cursor.
pub(super) fn preview_system(world: &mut World) -> Result<(), WorldObjectError> {
    if !world.has_resource::<PlacementPreview>() {
        return Ok(());
    }
    let placer = first_placer(world)?;
    let selection = placer
        .and_then(|(user, rotation)| selected_placeable(world, user).map(|(_, id)| (id, rotation)));
    let tile = cursor_tile(world);
    world.resource_scope::<PlacementPreview, _>(|world, preview| {
        let (Some((id, rotation)), Some(tile)) = (selection, tile) else {
            hide(world, preview);
            return Ok(());
        };
        let result = check_placement(world, id.as_str(), tile, rotation, None);
        preview.object = Some(id.clone());
        preview.target = Some(tile);
        preview.problem = result.as_ref().err().map(ToString::to_string);

        let definition = definition(world, id.as_str())?;
        let rotation = if definition.rotatable {
            rotation % 4
        } else {
            0
        };
        let (size, center) = size_and_center(world, &definition, tile, rotation)?;
        let ghost = match preview.ghost {
            Some(ghost) if world.is_alive(ghost) => ghost,
            _ => {
                let ghost = world.spawn_object(Transform2d::default())?;
                world.set_layer(ghost, 10)?;
                preview.ghost = Some(ghost);
                preview.shown = None;
                ghost
            }
        };
        world.set_transform(
            ghost,
            Transform2d {
                position: center,
                ..Transform2d::default()
            },
        )?;
        // Rebuild the sprite only when the kind or rotation (so the size) changed.
        if preview.shown.as_ref() != Some(&(id.clone(), rotation)) {
            if let Some(sprite) = &definition.sprite
                && let Some(sprite) = sprite_for(world, sprite, size)
            {
                world.set_sprite(ghost, sprite)?;
            }
            preview.shown = Some((id, rotation));
        }
        let tint = if preview.problem.is_none() {
            [0.5, 1.0, 0.5]
        } else {
            [1.0, 0.4, 0.4]
        };
        if let Some(sprite) = world.get_mut::<Sprite>(ghost) {
            sprite.tint = tint;
            sprite.opacity = 0.6;
        }
        Ok(())
    })?
}

fn hide(world: &mut World, preview: &mut PlacementPreview) {
    if let Some(ghost) = preview.ghost.take() {
        // The ghost may already be gone after a scene switch.
        let _ = world.despawn(ghost);
    }
    preview.shown = None;
    preview.object = None;
    preview.target = None;
    preview.problem = None;
}

/// The tiles the previewed object would cover.
pub fn preview_cells(world: &World, preview: &PlacementPreview, rotation: u8) -> Vec<GridCoord> {
    match (&preview.object, preview.target) {
        (Some(id), Some(tile)) => definition(world, id.as_str())
            .map(|definition| footprint_cells(&definition, tile, rotation))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}
