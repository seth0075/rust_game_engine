//! Showing items on characters: the item in hand and worn equipment appear
//! as small child sprites of the character.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::Path;

use rust_game_engine::{
    Atlas, Component, Entity, Sprite, SpriteError, SystemResult, Texture, TextureRegion,
    Transform2d, Vec2, World,
};

use super::container::{EquipmentInventory, Inventory};
use super::hotbar::Hotbar;
use super::slot::SlotRestriction;
use crate::items::{ItemId, ItemRegistry, SpriteRef};

/// Loaded sprite atlases, by the name items use in their `sprite.atlas`
/// field (such as `"sprites.toml"`). Used for item icons and visuals.
#[derive(Default)]
pub struct ItemSprites {
    atlases: HashMap<String, Atlas>,
}

impl ItemSprites {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an atlas under the name items refer to it by.
    pub fn insert(&mut self, name: impl Into<String>, atlas: Atlas) {
        self.atlases.insert(name.into(), atlas);
    }

    /// Loads `root/name` and stores it as `name`.
    pub fn load(&mut self, root: &Path, name: &str) -> Result<(), SpriteError> {
        let atlas = Atlas::load(root.join(name))?;
        self.insert(name, atlas);
        Ok(())
    }

    /// The texture and region an item sprite refers to, if loaded.
    pub fn lookup(&self, sprite: &SpriteRef) -> Option<(Texture, TextureRegion)> {
        let atlas = self.atlases.get(&sprite.atlas)?;
        let region = atlas.region(&sprite.region).ok()?;
        Some((atlas.texture().clone(), region))
    }
}

/// Makes the entity display its held and equipped items as child sprites.
///
/// The held item is the active [`Hotbar`] slot's stack. Equipped items come
/// from the entity's [`EquipmentInventory`].
#[derive(Debug, Clone)]
pub struct ItemVisuals {
    /// Where the held item appears, relative to the entity.
    pub held_offset: Vec2,
    /// Where each equipment slot's item appears, by slot name. Slots not
    /// listed here are not drawn.
    pub equipment_offsets: BTreeMap<String, Vec2>,
    /// Width and height of the item sprites, in world units.
    pub size: f32,
    /// Render layer of the item sprites.
    pub layer: i32,
    // Key ("held" or "equip:<slot>") -> the item shown and its sprite entity.
    shown: BTreeMap<String, (ItemId, Entity)>,
}

impl Component for ItemVisuals {}

impl Default for ItemVisuals {
    fn default() -> Self {
        Self {
            held_offset: Vec2::new(6.0, -2.0),
            equipment_offsets: BTreeMap::new(),
            size: 8.0,
            layer: 10,
            shown: BTreeMap::new(),
        }
    }
}

impl ItemVisuals {
    /// Visuals with default sizes and the held item to the side.
    pub fn new() -> Self {
        Self::default()
    }

    /// Draws the item worn in `slot` at `offset`.
    pub fn with_equipment(mut self, slot: &str, offset: Vec2) -> Self {
        self.equipment_offsets.insert(slot.to_owned(), offset);
        self
    }

    /// The sprite entity currently showing the held item.
    pub fn held_entity(&self) -> Option<Entity> {
        self.shown.get("held").map(|(_, entity)| *entity)
    }

    /// How many item sprites are currently shown.
    pub fn shown_count(&self) -> usize {
        self.shown.len()
    }
}

// What one sprite should look like this frame.
struct Wanted {
    key: String,
    item: ItemId,
    texture: Texture,
    region: TextureRegion,
    offset: Vec2,
}

// Works out which sprites `owner` should show, without changing anything.
fn wanted_for(world: &World, owner: Entity, visuals: &ItemVisuals) -> Vec<Wanted> {
    let (Ok(registry), Ok(sprites)) = (
        world.resource::<ItemRegistry>(),
        world.resource::<ItemSprites>(),
    ) else {
        return Vec::new();
    };
    let mut wanted = Vec::new();
    let mut want = |key: String, stack: &crate::items::ItemStack, offset: Vec2| {
        let sprite = registry
            .get(stack.item().as_str())
            .and_then(|definition| definition.sprite.as_ref());
        if let Some((texture, region)) = sprite.and_then(|sprite| sprites.lookup(sprite)) {
            wanted.push(Wanted {
                key,
                item: stack.item().clone(),
                texture,
                region,
                offset,
            });
        }
    };

    if let (Some(hotbar), Some(inventory)) =
        (world.get::<Hotbar>(owner), world.get::<Inventory>(owner))
        && let Some(stack) = hotbar.active_stack(inventory)
    {
        want("held".to_owned(), stack, visuals.held_offset);
    }
    if let Some(equipment) = world.get::<EquipmentInventory>(owner) {
        for slot in equipment.slots() {
            let (SlotRestriction::EquipSlot(name), Some(stack)) =
                (slot.restriction(), slot.stack())
            else {
                continue;
            };
            if let Some(offset) = visuals.equipment_offsets.get(name) {
                want(format!("equip:{name}"), stack, *offset);
            }
        }
    }
    wanted
}

/// Keeps every [`ItemVisuals`] entity's child sprites in step with what it
/// holds and wears. Only changed sprites are spawned or removed.
pub(super) fn item_visuals_system(world: &mut World) -> SystemResult {
    let mut owners = Vec::new();
    world.query::<&ItemVisuals>(|entity, visuals| owners.push((entity, visuals.clone())))?;

    for (owner, visuals) in owners {
        let wanted = wanted_for(world, owner, &visuals);
        let mut shown = visuals.shown.clone();

        // Remove sprites that are gone or now show a different item.
        let stale: Vec<String> = shown
            .iter()
            .filter(|(key, (item, _))| !wanted.iter().any(|w| &w.key == *key && &w.item == item))
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            if let Some((_, entity)) = shown.remove(&key) {
                // The sprite may already be gone if its owner was destroyed.
                let _ = world.destroy(entity);
            }
        }

        for want in wanted {
            if shown.contains_key(&want.key) {
                continue;
            }
            let entity = spawn_item_sprite(world, owner, &visuals, &want)?;
            shown.insert(want.key, (want.item, entity));
        }

        if let Some(component) = world.get_mut::<ItemVisuals>(owner) {
            component.shown = shown;
        }
    }
    Ok(())
}

fn spawn_item_sprite(
    world: &mut World,
    owner: Entity,
    visuals: &ItemVisuals,
    want: &Wanted,
) -> Result<Entity, Box<dyn Error + Send + Sync>> {
    let entity = world.spawn_object(Transform2d {
        position: want.offset,
        ..Transform2d::default()
    })?;
    let mut sprite = Sprite::new(want.texture.clone());
    sprite.region = want.region;
    sprite.size = [visuals.size, visuals.size];
    world.set_sprite(entity, sprite)?;
    world.set_layer(entity, visuals.layer)?;
    world.set_parent(entity, Some(owner))?;
    Ok(entity)
}
