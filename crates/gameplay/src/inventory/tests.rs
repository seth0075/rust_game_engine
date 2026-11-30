use rust_game_engine::{EventCursor, Vec2, World};

use super::*;
use crate::items::{ItemRegistry, ItemStack, ItemsPlugin, install_for_tests};

const SAMPLE: &str = r#"
[[items]]
id = "food.apple"
name = "Apple"
category = "food"
tags = ["edible"]
max_stack = 10
sprite = { atlas = "sprites.toml", region = "flower" }
[items.action]
kind = "consume"
effects = [{ effect = "modify", stat = "energy", amount = 5.0 }]

[[items]]
id = "resource.gem"
name = "Gem"
category = "resource"
max_stack = 5

[[items]]
id = "tool.hoe"
name = "Hoe"
category = "tool"
max_stack = 1

[[items]]
id = "gear.charm"
name = "Charm"
category = "equipment"
unique = true
max_stack = 1
[items.action]
kind = "equip"
slot = "neck"

[[items]]
id = "gear.ring"
name = "Ring"
category = "equipment"
max_stack = 5
sprite = { atlas = "sprites.toml", region = "gem" }
[items.action]
kind = "equip"
slot = "neck"
"#;

fn registry() -> ItemRegistry {
    let mut registry = ItemRegistry::new();
    registry.load_toml_str(SAMPLE, "sample").unwrap();
    registry
}

fn stack(registry: &ItemRegistry, id: &str, quantity: u32) -> ItemStack {
    registry.create_stack(id, quantity).unwrap()
}

fn counts(inventory: &Inventory) -> Vec<(usize, String, u32)> {
    inventory
        .iter()
        .map(|(index, stack)| (index, stack.item().to_string(), stack.quantity()))
        .collect()
}

#[test]
fn adding_fills_stacks_first_then_empty_slots_and_reports_leftovers() {
    let registry = registry();
    let mut inventory = Inventory::new(2);
    assert_eq!(
        inventory.available_capacity(&registry, &stack(&registry, "food.apple", 1)),
        20
    );

    assert!(
        inventory
            .add(&registry, stack(&registry, "food.apple", 7))
            .unwrap()
            .is_none()
    );
    assert!(
        inventory
            .add(&registry, stack(&registry, "food.apple", 6))
            .unwrap()
            .is_none()
    );
    // 13 apples: a full stack of 10 and 3 more.
    assert_eq!(
        counts(&inventory),
        vec![(0, "food.apple".into(), 10), (1, "food.apple".into(), 3)]
    );

    let leftover = inventory
        .add(&registry, stack(&registry, "food.apple", 10))
        .unwrap()
        .unwrap();
    assert_eq!(leftover.quantity(), 3);
    assert_eq!(inventory.count("food.apple"), 20);
    assert_eq!(
        inventory.available_capacity(&registry, &stack(&registry, "food.apple", 1)),
        0
    );
    assert!(
        inventory
            .add(&registry, stack(&registry, "resource.gem", 1))
            .unwrap()
            .is_some()
    );
}

#[test]
fn try_add_is_all_or_nothing() {
    let registry = registry();
    let mut inventory = Inventory::new(1);
    inventory
        .try_add(&registry, stack(&registry, "resource.gem", 4))
        .unwrap();
    let error = inventory
        .try_add(&registry, stack(&registry, "resource.gem", 2))
        .unwrap_err();
    assert!(matches!(error, InventoryError::NoSpace { .. }));
    assert_eq!(inventory.count("resource.gem"), 4);
}

#[test]
fn removing_by_slot_and_by_item_id() {
    let registry = registry();
    let mut inventory = Inventory::new(3);
    inventory
        .add(&registry, stack(&registry, "resource.gem", 5))
        .unwrap();
    inventory
        .add(&registry, stack(&registry, "resource.gem", 3))
        .unwrap();

    let part = inventory.take(0, Some(2)).unwrap();
    assert_eq!(part.quantity(), 2);
    assert_eq!(inventory.get(0).unwrap().quantity(), 3);
    assert!(matches!(
        inventory.take(0, Some(9)),
        Err(InventoryError::NotEnough { .. })
    ));
    assert!(matches!(
        inventory.take(2, None),
        Err(InventoryError::EmptySlot(2))
    ));
    assert!(matches!(
        inventory.take(9, None),
        Err(InventoryError::SlotOutOfRange { .. })
    ));
    inventory.take(0, None).unwrap();
    assert!(inventory.slot(0).unwrap().is_empty());

    // Not enough removes nothing; enough removes across stacks.
    inventory
        .add(&registry, stack(&registry, "resource.gem", 5))
        .unwrap();
    assert!(inventory.remove_item("resource.gem", 99).is_err());
    assert_eq!(inventory.count("resource.gem"), 8);
    let removed = inventory.remove_item("resource.gem", 6).unwrap();
    assert_eq!(removed.iter().map(ItemStack::quantity).sum::<u32>(), 6);
    assert_eq!(inventory.count("resource.gem"), 2);
}

#[test]
fn unique_items_can_be_taken_whole_but_not_split() {
    let registry = registry();
    let mut inventory = Inventory::new(2);
    inventory
        .add(&registry, stack(&registry, "gear.charm", 1))
        .unwrap();
    assert!(inventory.split(&registry, 0, 1).is_err());
    assert_eq!(inventory.take(0, Some(1)).unwrap().quantity(), 1);
}

#[test]
fn swap_merge_and_split() {
    let registry = registry();
    let mut inventory = Inventory::new(4);
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "resource.gem", 3))
        .unwrap();
    inventory
        .add_to_slot(&registry, 1, stack(&registry, "food.apple", 2))
        .unwrap();
    inventory.swap(&registry, 0, 1).unwrap();
    assert_eq!(inventory.get(0).unwrap().item().as_str(), "food.apple");

    inventory
        .add_to_slot(&registry, 2, stack(&registry, "resource.gem", 4))
        .unwrap();
    // 3 gems merge into 4 but only 1 fits (max 5).
    assert_eq!(inventory.merge_slots(&registry, 1, 2).unwrap(), 1);
    assert_eq!(inventory.get(1).unwrap().quantity(), 2);
    assert!(inventory.merge_slots(&registry, 0, 2).is_err());

    let target = inventory.split(&registry, 2, 2).unwrap();
    assert_eq!(target, 3);
    assert_eq!(inventory.get(2).unwrap().quantity(), 3);
    assert_eq!(inventory.get(3).unwrap().quantity(), 2);
    // The inventory is full now, so another split fails and changes nothing.
    assert!(inventory.split(&registry, 2, 1).is_err());
    assert_eq!(inventory.get(2).unwrap().quantity(), 3);
    assert!(inventory.split(&registry, 2, 3).is_err());
}

#[test]
fn moving_stacks_moves_merges_or_swaps() {
    let registry = registry();
    let mut inventory = Inventory::new(3);
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "resource.gem", 4))
        .unwrap();
    assert_eq!(
        inventory.move_stack(&registry, 0, 2).unwrap(),
        MoveOutcome::Moved
    );
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "resource.gem", 3))
        .unwrap();
    assert_eq!(
        inventory.move_stack(&registry, 0, 2).unwrap(),
        MoveOutcome::Merged(1)
    );
    assert_eq!(inventory.get(0).unwrap().quantity(), 2);
    inventory
        .add_to_slot(&registry, 1, stack(&registry, "food.apple", 1))
        .unwrap();
    assert_eq!(
        inventory.move_stack(&registry, 2, 1).unwrap(),
        MoveOutcome::Swapped
    );
    assert_eq!(inventory.get(1).unwrap().item().as_str(), "resource.gem");
}

#[test]
fn sorting_consolidates_and_orders_unrestricted_slots() {
    let registry = registry();
    let mut inventory = Inventory::with_restrictions([
        SlotRestriction::Tag("edible".into()),
        SlotRestriction::Any,
        SlotRestriction::Any,
        SlotRestriction::Any,
        SlotRestriction::Any,
    ]);
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "food.apple", 1))
        .unwrap();
    inventory
        .add_to_slot(&registry, 4, stack(&registry, "resource.gem", 2))
        .unwrap();
    inventory
        .add_to_slot(&registry, 2, stack(&registry, "resource.gem", 2))
        .unwrap();
    inventory
        .add_to_slot(&registry, 3, stack(&registry, "tool.hoe", 1))
        .unwrap();

    inventory.sort(&registry).unwrap();
    let items: Vec<_> = inventory
        .iter()
        .map(|(i, s)| (i, s.item().to_string(), s.quantity()))
        .collect();
    // The restricted slot 0 is untouched; the gems merged, and categories
    // follow `ItemCategory`'s order (tools before resources).
    assert_eq!(items[0], (0, "food.apple".into(), 1));
    assert_eq!(items[1], (1, "tool.hoe".into(), 1));
    assert_eq!(items[2], (2, "resource.gem".into(), 4));
    assert_eq!(items.len(), 3);
}

#[test]
fn expanding_adds_empty_slots() {
    let mut inventory = Inventory::new(2);
    inventory.expand(3);
    assert_eq!(inventory.capacity(), 5);
    assert_eq!(inventory.empty_count(), 5);
}

#[test]
fn restricted_slots_refuse_the_wrong_items() {
    let registry = registry();
    let mut inventory = Inventory::with_restrictions([
        SlotRestriction::Category(crate::ItemCategory::Resource),
        SlotRestriction::EquipSlot("neck".into()),
    ]);
    assert!(matches!(
        inventory.add_to_slot(&registry, 0, stack(&registry, "food.apple", 1)),
        Err(InventoryError::Restricted { .. })
    ));
    inventory
        .add_to_slot(&registry, 1, stack(&registry, "gear.ring", 1))
        .unwrap();
    // `add` skips slots that refuse the item.
    assert!(
        inventory
            .add(&registry, stack(&registry, "food.apple", 1))
            .unwrap()
            .is_some()
    );
    // Swapping an apple into the neck slot is refused and nothing moves.
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "resource.gem", 1))
        .unwrap();
    assert!(inventory.swap(&registry, 0, 1).is_err());
    assert_eq!(inventory.get(0).unwrap().item().as_str(), "resource.gem");
}

#[test]
fn failed_transactions_roll_back() {
    let registry = registry();
    let mut inventory = Inventory::new(2);
    inventory
        .add(&registry, stack(&registry, "resource.gem", 3))
        .unwrap();
    let before = inventory.clone();
    let result: Result<(), InventoryError> = inventory.transaction(|inventory| {
        inventory.take(0, Some(2))?;
        inventory.add(&registry, stack(&registry, "food.apple", 1))?;
        inventory.take(1, None)?; // slot 1 holds the apple; take it...
        inventory.take(1, None)?; // ...and this one fails: it is empty now
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(inventory, before);
    assert_eq!(inventory.count("resource.gem"), 3);
}

#[test]
fn inventories_survive_a_save_round_trip() {
    let registry = registry();
    let mut inventory =
        Inventory::with_restrictions([SlotRestriction::Any, SlotRestriction::Tag("edible".into())]);
    inventory
        .add_to_slot(&registry, 0, stack(&registry, "gear.charm", 1))
        .unwrap();
    let text = toml::to_string(&inventory).unwrap();
    let back: Inventory = toml::from_str(&text).unwrap();
    assert_eq!(back, inventory);
}

// A world with the item resources and one entity with a backpack.
fn world_with_items() -> (World, rust_game_engine::Entity) {
    let mut world = World::new();
    install_for_tests(&mut world, registry());
    world.register_event::<InventoryChanged>();
    let entity = world.spawn().unwrap();
    world.insert(entity, Inventory::new(3)).unwrap();
    (world, entity)
}

fn give(world: &mut World, which: InventoryRef, id: &str, quantity: u32) {
    with_registry(world, |world, registry| {
        let stack = registry.create_stack(id, quantity).unwrap();
        with_inventory(world, which, |inventory| inventory.add(registry, stack))
            .unwrap()
            .unwrap()
    })
    .unwrap();
}

#[test]
fn transfers_move_items_between_entities_and_keep_leftovers() {
    let (mut world, player) = world_with_items();
    let chest = spawn_container(&mut world, "Chest", 1).unwrap();
    let (from, to) = (
        InventoryRef::backpack(player),
        InventoryRef::backpack(chest),
    );
    give(&mut world, from, "resource.gem", 5);
    give(&mut world, from, "resource.gem", 2);

    assert_eq!(transfer(&mut world, from, 0, to, Some(3)).unwrap(), 3);
    assert_eq!(inventory(&world, to).unwrap().count("resource.gem"), 3);
    assert_eq!(inventory(&world, from).unwrap().count("resource.gem"), 4);

    // The chest has one slot with room for two more gems.
    assert_eq!(transfer(&mut world, from, 0, to, None).unwrap(), 2);
    assert_eq!(inventory(&world, from).unwrap().count("resource.gem"), 2);
    // Now it is full of gems; a different item does not fit at all.
    give(&mut world, from, "food.apple", 1);
    let apple_slot = inventory(&world, from).unwrap().find("food.apple").unwrap();
    assert!(matches!(
        transfer(&mut world, from, apple_slot, to, None),
        Err(InventoryError::NoSpace { .. })
    ));
    assert_eq!(inventory(&world, from).unwrap().count("food.apple"), 1);
    assert!(matches!(
        transfer(&mut world, from, 0, from, None),
        Err(InventoryError::SameInventory)
    ));
    // Failures put both inventories back.
    assert!(world.has::<Inventory>(player) && world.has::<Inventory>(chest));
    assert!(world.has::<Container>(chest));
}

#[test]
fn move_between_inventories_swaps_and_respects_restrictions() {
    let (mut world, player) = world_with_items();
    world
        .insert(player, EquipmentInventory::new(&["neck"]))
        .unwrap();
    let (pack, worn) = (
        InventoryRef::backpack(player),
        InventoryRef::equipment(player),
    );
    give(&mut world, pack, "food.apple", 1);
    give(&mut world, pack, "gear.ring", 1);

    assert!(matches!(
        move_between(&mut world, pack, 0, worn, 0),
        Err(InventoryError::Restricted { .. })
    ));
    assert_eq!(
        move_between(&mut world, pack, 1, worn, 0).unwrap(),
        MoveOutcome::Moved
    );
    let equipment = world.get::<EquipmentInventory>(player).unwrap();
    assert_eq!(
        equipment.equipped("neck").unwrap().item().as_str(),
        "gear.ring"
    );
    assert!(inventory(&world, pack).unwrap().slot(1).unwrap().is_empty());
}

#[test]
fn equipping_prefers_the_equipment_inventory() {
    let (mut world, player) = world_with_items();
    world
        .insert(player, EquipmentInventory::new(&["neck"]))
        .unwrap();
    let mut charm = world
        .resource::<ItemRegistry>()
        .unwrap()
        .create_stack("gear.charm", 1)
        .unwrap();
    let mut rings = world
        .resource::<ItemRegistry>()
        .unwrap()
        .create_stack("gear.ring", 2)
        .unwrap();
    let first = crate::use_item(&mut world, player, &mut charm, None).unwrap();
    assert!(first.returned.is_none());
    let second = crate::use_item(&mut world, player, &mut rings, None).unwrap();
    assert_eq!(second.returned.unwrap().item().as_str(), "gear.charm");
    assert_eq!(
        world
            .get::<EquipmentInventory>(player)
            .unwrap()
            .equipped("neck")
            .unwrap()
            .item()
            .as_str(),
        "gear.ring"
    );
}

#[test]
fn changed_slots_become_one_event_per_inventory() {
    let (mut world, player) = world_with_items();
    give(
        &mut world,
        InventoryRef::backpack(player),
        "resource.gem",
        1,
    );
    give(&mut world, InventoryRef::backpack(player), "food.apple", 1);
    ecs::inventory_changes_system(&mut world).unwrap();
    // Nothing changed since, so nothing more is sent.
    ecs::inventory_changes_system(&mut world).unwrap();
    let mut cursor = EventCursor::<InventoryChanged>::new();
    let events: Vec<_> = world
        .events::<InventoryChanged>()
        .unwrap()
        .read(&mut cursor)
        .cloned()
        .collect();
    assert_eq!(
        events,
        vec![InventoryChanged {
            inventory: InventoryRef::backpack(player),
            slots: vec![0, 1],
        }]
    );
}

#[test]
fn hotbar_selection_wraps_and_ignores_missing_positions() {
    let mut hotbar = Hotbar::first(3);
    hotbar.select_previous();
    assert_eq!(hotbar.active(), 2);
    hotbar.select_next();
    assert_eq!(hotbar.active(), 0);
    hotbar.select(1);
    hotbar.select(7);
    assert_eq!(hotbar.active(), 1);
    assert_eq!(hotbar.active_slot(), Some(1));

    let mut pointing = Hotbar::new(vec![5, 9]);
    pointing.select(1);
    assert_eq!(pointing.active_slot(), Some(9));
}

#[test]
fn using_the_active_item_consumes_one_and_clears_empty_slots() {
    let (mut world, player) = world_with_items();
    world.insert(player, Hotbar::first(2)).unwrap();
    give(&mut world, InventoryRef::backpack(player), "food.apple", 2);

    let result = use_active_item(&mut world, player, None).unwrap();
    assert!(result.consumed);
    assert_eq!(
        inventory(&world, InventoryRef::backpack(player))
            .unwrap()
            .count("food.apple"),
        1
    );
    use_active_item(&mut world, player, None).unwrap();
    assert!(
        inventory(&world, InventoryRef::backpack(player))
            .unwrap()
            .slot(0)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        use_active_item(&mut world, player, None),
        Err(InventoryError::EmptySlot(0))
    ));
}

#[test]
fn using_an_unusable_item_leaves_the_slot_alone() {
    let (mut world, player) = world_with_items();
    world.insert(player, Hotbar::first(1)).unwrap();
    give(
        &mut world,
        InventoryRef::backpack(player),
        "resource.gem",
        2,
    );
    assert!(matches!(
        use_active_item(&mut world, player, None),
        Err(InventoryError::Use(_))
    ));
    assert_eq!(
        inventory(&world, InventoryRef::backpack(player))
            .unwrap()
            .count("resource.gem"),
        2
    );
}

#[test]
fn equipping_from_the_hotbar_puts_the_old_item_back_in_the_slot() {
    let (mut world, player) = world_with_items();
    world
        .insert(player, EquipmentInventory::new(&["neck"]))
        .unwrap();
    world.insert(player, Hotbar::first(1)).unwrap();
    let pack = InventoryRef::backpack(player);
    give(&mut world, pack, "gear.ring", 1);
    use_active_item(&mut world, player, None).unwrap();
    give(&mut world, pack, "gear.charm", 1);
    // The charm is in slot 0 now (the ring's slot was emptied); equip it.
    let result = use_active_item(&mut world, player, None).unwrap();
    assert!(result.returned.is_none());
    let backpack = inventory(&world, pack).unwrap();
    assert_eq!(backpack.get(0).unwrap().item().as_str(), "gear.ring");
}

#[test]
fn held_and_worn_items_appear_and_disappear_as_child_sprites() {
    let (mut world, player) = world_with_items();
    let mut sprites = ItemSprites::new();
    sprites
        .load(
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/")),
            "sprites.toml",
        )
        .unwrap();
    world.insert_resource(sprites);
    world.insert(player, Hotbar::first(1)).unwrap();
    world
        .insert(player, EquipmentInventory::new(&["neck"]))
        .unwrap();
    world
        .insert(
            player,
            ItemVisuals::new().with_equipment("neck", Vec2::new(0.0, 4.0)),
        )
        .unwrap();
    let pack = InventoryRef::backpack(player);

    visuals::item_visuals_system(&mut world).unwrap();
    assert_eq!(world.get::<ItemVisuals>(player).unwrap().shown_count(), 0);

    give(&mut world, pack, "food.apple", 1);
    visuals::item_visuals_system(&mut world).unwrap();
    let held = world
        .get::<ItemVisuals>(player)
        .unwrap()
        .held_entity()
        .unwrap();
    assert!(world.is_alive(held));
    // Running again changes nothing: the same sprite stays.
    visuals::item_visuals_system(&mut world).unwrap();
    assert_eq!(
        world.get::<ItemVisuals>(player).unwrap().held_entity(),
        Some(held)
    );

    // Equip the ring from slot 1: it shows at the neck and the apple stays.
    give(&mut world, pack, "gear.ring", 1);
    move_between(&mut world, pack, 1, InventoryRef::equipment(player), 0).unwrap();
    visuals::item_visuals_system(&mut world).unwrap();
    assert_eq!(world.get::<ItemVisuals>(player).unwrap().shown_count(), 2);

    // Using the apple up removes the held sprite.
    use_active_item(&mut world, player, None).unwrap();
    visuals::item_visuals_system(&mut world).unwrap();
    assert!(!world.is_alive(held));
    assert_eq!(world.get::<ItemVisuals>(player).unwrap().shown_count(), 1);
}

#[test]
fn the_plugin_requires_the_items_plugin() {
    use rust_game_engine::{EngineBuilder, EngineConfig};
    let mut builder = EngineBuilder::new(EngineConfig::default());
    assert!(builder.add_plugin(InventoryPlugin).is_err());
    let mut builder = EngineBuilder::new(EngineConfig::default());
    builder.add_plugin(ItemsPlugin::new(registry())).unwrap();
    builder.add_plugin(InventoryPlugin).unwrap();
}

// ----- UI ------------------------------------------------------------------

use rust_game_engine::{Fonts, MouseButton, Ui, UiEvent, UiInput, WidgetEvent};

struct Rig {
    world: World,
    player: rust_game_engine::Entity,
    chest: rust_game_engine::Entity,
    panels: InventoryUi,
    backpack: PanelId,
    chest_panel: PanelId,
    hotbar: PanelId,
}

impl Rig {
    fn new() -> Self {
        let (mut world, player) = world_with_items();
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/");
        let mut sprites = ItemSprites::new();
        sprites
            .load(std::path::Path::new(root), "sprites.toml")
            .unwrap();
        world.insert_resource(sprites);
        world.insert(player, Hotbar::first(2)).unwrap();
        let chest = spawn_container(&mut world, "Chest", 2).unwrap();
        let font = Fonts::new()
            .load(format!("{root}fonts/PressStart2P-Regular.ttf"))
            .unwrap();
        let mut ui = Ui::new();
        ui.set_screen([400, 300]);
        world.insert_resource(ui);
        world.register_event::<UiEvent>();
        world.register_event::<WidgetEvent>();

        let mut panels = InventoryUi::new(InventoryUiStyle::new(font));
        let backpack = panels
            .add_panel(
                &world,
                PanelSpec::new(InventoryRef::backpack(player))
                    .columns(3)
                    .placement(rust_game_engine::Placement::absolute(10.0, 10.0)),
            )
            .unwrap();
        let chest_panel = panels
            .add_panel(
                &world,
                PanelSpec::new(InventoryRef::backpack(chest))
                    .placement(rust_game_engine::Placement::absolute(200.0, 10.0)),
            )
            .unwrap();
        let hotbar = panels
            .add_panel(
                &world,
                PanelSpec::new(InventoryRef::backpack(player))
                    .hotbar()
                    .placement(rust_game_engine::Placement::absolute(10.0, 200.0)),
            )
            .unwrap();
        let mut rig = Self {
            world,
            player,
            chest,
            panels,
            backpack,
            chest_panel,
            hotbar,
        };
        rig.step(UiInput::default());
        rig
    }

    // Runs one UI frame with this input and forwards the events into the
    // world, like the engine's `ui_system` does.
    fn step(&mut self, input: UiInput) {
        let output = self
            .world
            .resource_mut::<Ui>()
            .unwrap()
            .update(&input, None);
        for event in output.events {
            self.world.send_event(event).unwrap();
        }
        for event in output.widget_events {
            self.world.send_event(event).unwrap();
        }
        self.panels.update(&mut self.world).unwrap();
    }

    fn center(&self, panel: PanelId, index: usize) -> [f32; 2] {
        let node = self.panels.slot_node(panel, index).unwrap();
        let rect = self.world.resource::<Ui>().unwrap().rect(node).unwrap();
        [rect.x + rect.width / 2.0, rect.y + rect.height / 2.0]
    }

    fn pointer(at: [f32; 2]) -> UiInput {
        UiInput {
            pointer: Some(at),
            ..UiInput::default()
        }
    }

    fn click(&mut self, panel: PanelId, index: usize, button: MouseButton) {
        let at = self.center(panel, index);
        self.step(UiInput {
            pressed: vec![button],
            ..Self::pointer(at)
        });
        self.step(UiInput {
            released: vec![button],
            ..Self::pointer(at)
        });
    }

    fn drag(&mut self, from: (PanelId, usize), to: (PanelId, usize)) {
        let start = self.center(from.0, from.1);
        let end = self.center(to.0, to.1);
        self.step(UiInput {
            pressed: vec![MouseButton::Left],
            ..Self::pointer(start)
        });
        self.step(Self::pointer(end));
        self.step(UiInput {
            released: vec![MouseButton::Left],
            ..Self::pointer(end)
        });
    }

    fn give_player(&mut self, id: &str, quantity: u32) {
        give(
            &mut self.world,
            InventoryRef::backpack(self.player),
            id,
            quantity,
        );
    }

    fn count(&self, entity: rust_game_engine::Entity, item: &str) -> u32 {
        inventory(&self.world, InventoryRef::backpack(entity))
            .unwrap()
            .count(item)
    }
}

fn slot_content(
    rig: &Rig,
    panel: PanelId,
    index: usize,
) -> (rust_game_engine::UiContent, rust_game_engine::UiContent) {
    // The slot's icon and quantity label, which are its first two children.
    let ui = rig.world.resource::<Ui>().unwrap();
    let node = rig.panels.slot_node(panel, index).unwrap();
    let children = ui.children(node);
    (
        ui.node(children[0]).unwrap().content.clone(),
        ui.node(children[1]).unwrap().content.clone(),
    )
}

#[test]
fn slots_show_icons_and_quantities_and_only_redraw_on_change() {
    let mut rig = Rig::new();
    let (icon, label) = slot_content(&rig, rig.backpack, 0);
    assert!(matches!(icon, rust_game_engine::UiContent::Empty));
    assert!(matches!(label, rust_game_engine::UiContent::Empty));

    rig.give_player("food.apple", 4);
    rig.give_player("gear.ring", 1);
    rig.step(UiInput::default());
    let (icon, label) = slot_content(&rig, rig.backpack, 0);
    assert!(matches!(icon, rust_game_engine::UiContent::Image(_)));
    match label {
        rust_game_engine::UiContent::Text(text) => assert_eq!(text.content, "4"),
        other => panic!("expected a quantity label, got {other:?}"),
    }
    // A single item shows no number; the hotbar mirrors the backpack slots.
    let (_, label) = slot_content(&rig, rig.backpack, 1);
    assert!(matches!(label, rust_game_engine::UiContent::Empty));
    let (hotbar_icon, _) = slot_content(&rig, rig.hotbar, 0);
    assert!(matches!(hotbar_icon, rust_game_engine::UiContent::Image(_)));

    // Nodes are only rewritten when something changed.
    let node = rig.panels.slot_node(rig.backpack, 0).unwrap();
    let ui_icon = rig.world.resource::<Ui>().unwrap().children(node)[0];
    rig.world
        .resource_mut::<Ui>()
        .unwrap()
        .node_mut(ui_icon)
        .unwrap()
        .content = rust_game_engine::UiContent::Empty;
    rig.step(UiInput::default());
    let (icon, _) = slot_content(&rig, rig.backpack, 0);
    assert!(
        matches!(icon, rust_game_engine::UiContent::Empty),
        "unchanged slots are not redrawn"
    );
}

#[test]
fn clicking_selects_a_slot_and_a_hotbar_click_activates_it() {
    let mut rig = Rig::new();
    assert!(rig.panels.selected().is_none());
    rig.click(rig.backpack, 2, MouseButton::Left);
    assert_eq!(
        rig.panels.selected(),
        Some((InventoryRef::backpack(rig.player), 2))
    );
    rig.click(rig.hotbar, 1, MouseButton::Left);
    assert_eq!(rig.world.get::<Hotbar>(rig.player).unwrap().active(), 1);
}

#[test]
fn right_click_splits_a_stack_into_an_empty_slot() {
    let mut rig = Rig::new();
    rig.give_player("food.apple", 5);
    rig.click(rig.backpack, 0, MouseButton::Right);
    let pack = inventory(&rig.world, InventoryRef::backpack(rig.player)).unwrap();
    assert_eq!(pack.get(0).unwrap().quantity(), 3);
    assert_eq!(pack.get(1).unwrap().quantity(), 2);
}

#[test]
fn dragging_between_panels_moves_merges_and_swaps() {
    let mut rig = Rig::new();
    rig.give_player("resource.gem", 3);
    rig.give_player("food.apple", 2);

    // Into an empty chest slot.
    rig.drag((rig.backpack, 0), (rig.chest_panel, 0));
    assert_eq!(rig.count(rig.chest, "resource.gem"), 3);
    assert_eq!(rig.count(rig.player, "resource.gem"), 0);

    // Onto a different item swaps; back within the backpack it just moves.
    rig.drag((rig.backpack, 1), (rig.chest_panel, 0));
    assert_eq!(rig.count(rig.chest, "food.apple"), 2);
    assert_eq!(rig.count(rig.player, "resource.gem"), 3);
    rig.drag((rig.backpack, 1), (rig.backpack, 2));
    let pack = inventory(&rig.world, InventoryRef::backpack(rig.player)).unwrap();
    assert!(pack.get(1).is_none() && pack.get(2).is_some());

    // The hotbar shows backpack slots, so dragging onto it moves within the backpack.
    rig.drag((rig.backpack, 2), (rig.hotbar, 1));
    let pack = inventory(&rig.world, InventoryRef::backpack(rig.player)).unwrap();
    assert_eq!(pack.get(1).unwrap().item().as_str(), "resource.gem");
}

#[test]
fn drops_onto_restricted_slots_are_refused_quietly() {
    let mut rig = Rig::new();
    rig.world
        .insert(rig.player, EquipmentInventory::new(&["neck"]))
        .unwrap();
    let worn = rig
        .panels
        .add_panel(
            &rig.world,
            PanelSpec::new(InventoryRef::equipment(rig.player))
                .placement(rust_game_engine::Placement::absolute(200.0, 150.0)),
        )
        .unwrap();
    rig.step(UiInput::default());
    rig.give_player("food.apple", 1);
    rig.give_player("gear.ring", 1);

    rig.drag((rig.backpack, 0), (worn, 0));
    let equipment = rig.world.get::<EquipmentInventory>(rig.player).unwrap();
    assert!(
        equipment.equipped("neck").is_none(),
        "an apple does not fit the neck slot"
    );
    assert_eq!(rig.count(rig.player, "food.apple"), 1);

    rig.drag((rig.backpack, 1), (worn, 0));
    let equipment = rig.world.get::<EquipmentInventory>(rig.player).unwrap();
    assert_eq!(
        equipment.equipped("neck").unwrap().item().as_str(),
        "gear.ring"
    );
}

#[test]
fn hidden_panels_can_be_toggled() {
    let rig = Rig::new();
    assert!(rig.panels.is_visible(&rig.world, rig.chest_panel));
    rig.panels
        .set_visible(&rig.world, rig.chest_panel, false)
        .unwrap();
    assert!(!rig.panels.is_visible(&rig.world, rig.chest_panel));
}
