use std::time::Duration;

use rust_game_engine::{EventCursor, Fonts, Theme, Transform2d, Ui, Vec2, World};

use super::*;
use crate::inventory::{Inventory, InventoryRef, with_inventory, with_registry};
use crate::items::{ItemRegistry, install_for_tests};

const ITEMS: &str = r#"
[[items]]
id = "resource.wood"
name = "Wood"
category = "resource"
max_stack = 20

[[items]]
id = "resource.plank"
name = "Plank"
category = "resource"
max_stack = 20

[[items]]
id = "resource.ore"
name = "Ore"
category = "resource"
max_stack = 20

[[items]]
id = "resource.ingot"
name = "Ingot"
category = "resource"
max_stack = 20

[[items]]
id = "resource.stone"
name = "Stone"
category = "resource"
max_stack = 1
"#;

fn items() -> ItemRegistry {
    let mut registry = ItemRegistry::new();
    registry.load_toml_str(ITEMS, "test items").unwrap();
    registry
}

fn recipes() -> RecipeRegistry {
    let mut registry = RecipeRegistry::new();
    registry
        .register(
            RecipeDefinition::new(
                "planks",
                [Ingredient::new("resource.wood", 2)],
                [RecipeOutput::new("resource.plank", 3)],
            )
            .requiring(&["saw"]),
        )
        .unwrap();
    registry
}

fn world_with_player(slots: usize) -> (World, rust_game_engine::Entity) {
    let mut world = World::new();
    install_for_tests(&mut world, items());
    world.insert_resource(recipes());
    world.insert_resource(ProcessingRegistry::new());
    world.insert_resource(RecipeUnlocks::default());
    world.register_event::<RecipeCrafted>();
    world.register_event::<ProcessingStarted>();
    world.register_event::<ProcessingCompleted>();
    world.register_event::<ProcessingBlocked>();
    world.register_event::<TradeCompleted>();
    world.register_event::<MerchantRestocked>();
    let player = world
        .spawn_object(Transform2d {
            position: Vec2::ZERO,
            ..Transform2d::default()
        })
        .unwrap();
    world.insert(player, Inventory::new(slots)).unwrap();
    world.insert(player, Wallet::new(100)).unwrap();
    (world, player)
}

fn give(world: &mut World, entity: rust_game_engine::Entity, item: &str, quantity: u32) {
    with_registry(world, |world, items| {
        let stack = items.create_stack(item, quantity).unwrap();
        with_inventory(world, InventoryRef::backpack(entity), |inventory| {
            inventory.try_add(items, stack)
        })
        .unwrap()
        .unwrap();
    })
    .unwrap();
}

#[test]
fn recipe_file_loading_is_validated_and_atomic() {
    let text = r#"
[[recipes]]
id = "planks"
ingredients = [{ item = "resource.wood", quantity = 2 }]
outputs = [{ item = "resource.plank", quantity = 3 }]
"#;
    let mut registry = RecipeRegistry::new();
    assert_eq!(registry.load_toml_str(text, "recipes.toml").unwrap(), 1);
    assert!(registry.validate_items(&items()).is_ok());
    assert!(registry.load_toml_str(text, "duplicate.toml").is_err());
    assert_eq!(registry.iter().count(), 1);
    assert!(RecipeId::new("Bad Id").is_err());
}

#[test]
fn crafting_checks_unlocks_ingredients_and_output_capacity() {
    let (mut world, player) = world_with_player(2);
    give(&mut world, player, "resource.wood", 8);
    give(&mut world, player, "resource.stone", 1);
    let items = world.resource::<ItemRegistry>().unwrap();
    let recipe = world
        .resource::<RecipeRegistry>()
        .unwrap()
        .get("planks")
        .unwrap()
        .clone();
    let inventory = world.get::<Inventory>(player).unwrap();
    assert!(matches!(
        recipe_availability(
            inventory,
            &items,
            &world.resource::<RecipeUnlocks>().unwrap(),
            &recipe
        )
        .unwrap(),
        RecipeAvailability::Locked(_)
    ));

    world.resource_mut::<RecipeUnlocks>().unwrap().unlock("saw");
    let unlocks = world.resource::<RecipeUnlocks>().unwrap().clone();
    assert_eq!(
        recipe_availability(inventory, &items, &unlocks, &recipe).unwrap(),
        RecipeAvailability::OutputCapacity
    );
    assert_eq!(inventory.count("resource.wood"), 8);
}

#[test]
fn crafting_quantity_commits_all_inputs_and_outputs_together() {
    let (mut world, player) = world_with_player(3);
    give(&mut world, player, "resource.wood", 8);
    world.resource_mut::<RecipeUnlocks>().unwrap().unlock("saw");
    craft_quantity(&mut world, player, "planks", 2).unwrap();
    let inventory = world.get::<Inventory>(player).unwrap();
    assert_eq!(inventory.count("resource.wood"), 4);
    assert_eq!(inventory.count("resource.plank"), 6);

    let before = inventory.clone();
    assert!(craft_quantity(&mut world, player, "planks", 3).is_err());
    assert_eq!(*world.get::<Inventory>(player).unwrap(), before);
}

fn processing_registry() -> ProcessingRegistry {
    let mut registry = ProcessingRegistry::new();
    registry
        .register(ProcessingRecipe::new(
            "smelt",
            Ingredient::new("resource.ore", 1),
            RecipeOutput::new("resource.ingot", 1),
            Duration::from_secs(5),
        ))
        .unwrap();
    registry
}

#[test]
fn processing_recipes_load_from_toml() {
    let text = r#"
[[recipes]]
id = "smelt.ore"
input = { item = "resource.ore", quantity = 1 }
output = { item = "resource.ingot", quantity = 2 }
duration_ms = 5000
"#;
    let mut registry = ProcessingRegistry::new();
    assert_eq!(registry.load_toml_str(text, "processing.toml").unwrap(), 1);
    assert_eq!(
        registry.get("smelt.ore").unwrap().duration(),
        Duration::from_secs(5)
    );
    assert!(registry.validate_items(&items()).is_ok());
}

#[test]
fn processing_tracks_time_and_retries_blocked_outputs() {
    let (mut world, _) = world_with_player(1);
    world.insert_resource(processing_registry());
    let items = world.resource::<ItemRegistry>().unwrap().clone();
    let station = world.spawn_object(Transform2d::default()).unwrap();
    let mut processor = ProcessingStation::new(2, 1, 2);
    processor
        .input_mut()
        .try_add(&items, items.create_stack("resource.ore", 1).unwrap())
        .unwrap();
    processor
        .output_mut()
        .try_add(&items, items.create_stack("resource.stone", 1).unwrap())
        .unwrap();
    world.insert(station, processor).unwrap();
    queue_processing(&mut world, station, "smelt").unwrap();

    advance_processing(&mut world, Duration::from_secs(2)).unwrap();
    assert_eq!(
        world
            .get::<ProcessingStation>(station)
            .unwrap()
            .progress(&world.resource::<ProcessingRegistry>().unwrap()),
        0.4
    );
    advance_processing(&mut world, Duration::from_secs(3)).unwrap();
    {
        let station_state = world.get::<ProcessingStation>(station).unwrap();
        assert_eq!(
            station_state.progress(&world.resource::<ProcessingRegistry>().unwrap()),
            1.0
        );
        assert_eq!(station_state.input().count("resource.ore"), 0);
        assert_eq!(station_state.output().count("resource.ingot"), 0);
    }

    advance_processing(&mut world, Duration::ZERO).unwrap();
    let blocked: Vec<_> = world
        .events::<ProcessingBlocked>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect();
    assert_eq!(blocked.len(), 1);

    world
        .get_mut::<ProcessingStation>(station)
        .unwrap()
        .output_mut()
        .take(0, None)
        .unwrap();
    advance_processing(&mut world, Duration::ZERO).unwrap();
    let station_state = world.get::<ProcessingStation>(station).unwrap();
    assert_eq!(station_state.output().count("resource.ingot"), 1);
    assert_eq!(station_state.active(), None);
    let completed: Vec<_> = world
        .events::<ProcessingCompleted>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect();
    assert_eq!(completed.len(), 1);
}

fn merchant(world: &mut World) -> rust_game_engine::Entity {
    let items = world.resource::<ItemRegistry>().unwrap().clone();
    let mut merchant = Merchant::new(4, 100);
    merchant.add_offer("resource.wood", 10, 4, 10, 3).unwrap();
    merchant
        .stock_mut()
        .try_add(&items, items.create_stack("resource.wood", 5).unwrap())
        .unwrap();
    let entity = world.spawn_object(Transform2d::default()).unwrap();
    world.insert(entity, merchant).unwrap();
    entity
}

#[test]
fn purchases_and_sales_transfer_items_and_currency_atomically() {
    let (mut world, player) = world_with_player(3);
    let merchant = merchant(&mut world);
    let pricing = PricingRules {
        buy_markup_bps: 15_000,
        sell_rate_bps: 5_000,
    };
    assert_eq!(
        purchase(&mut world, player, merchant, "resource.wood", 2, pricing).unwrap(),
        30
    );
    assert_eq!(world.get::<Wallet>(player).unwrap().balance(), 70);
    assert_eq!(
        world
            .get::<Merchant>(merchant)
            .unwrap()
            .stock()
            .count("resource.wood"),
        3
    );
    assert_eq!(
        sell(
            &mut world,
            player,
            InventoryRef::backpack(player),
            merchant,
            "resource.wood",
            1,
            pricing
        )
        .unwrap(),
        2
    );
    assert_eq!(world.get::<Wallet>(player).unwrap().balance(), 72);
    assert_eq!(
        world
            .get::<Inventory>(player)
            .unwrap()
            .count("resource.wood"),
        1
    );
}

#[test]
fn failed_purchase_and_restock_preserve_state() {
    let (mut world, player) = world_with_player(1);
    give(&mut world, player, "resource.stone", 1);
    let merchant = merchant(&mut world);
    let before_wallet = world.get::<Wallet>(player).unwrap().balance();
    assert!(
        purchase(
            &mut world,
            player,
            merchant,
            "resource.wood",
            2,
            PricingRules::default()
        )
        .is_err()
    );
    assert_eq!(
        world.get::<Wallet>(player).unwrap().balance(),
        before_wallet
    );
    assert_eq!(
        world
            .get::<Merchant>(merchant)
            .unwrap()
            .stock()
            .count("resource.wood"),
        5
    );

    restock_merchant(&mut world, merchant).unwrap();
    assert_eq!(
        world
            .get::<Merchant>(merchant)
            .unwrap()
            .stock()
            .count("resource.wood"),
        8
    );
}

#[test]
fn quantity_selection_is_clamped_and_adjustable() {
    let mut quantity = QuantitySelection::new(5);
    quantity.set(99);
    assert_eq!(quantity.quantity(), 5);
    quantity.decrement();
    assert_eq!(quantity.quantity(), 4);
    quantity.set(0);
    assert_eq!(quantity.quantity(), 1);
}

#[test]
fn menus_build_with_disabled_state_and_expose_quantity() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts/PressStart2P-Regular.ttf");
    let font = Fonts::new().load(root).unwrap();
    let mut ui = Ui::new();
    ui.set_theme(Theme::new(font));
    let inventory = Inventory::new(2);
    let items = items();
    let recipes = recipes();
    let menu = build_crafting_menu(
        &mut ui,
        &recipes,
        &inventory,
        &items,
        &RecipeUnlocks::default(),
    )
    .unwrap();
    assert!(ui.contains(menu.root()));
    assert_eq!(menu.quantity(), 1);

    let mut merchant = Merchant::new(2, 100);
    merchant.add_offer("resource.wood", 5, 2, 10, 3).unwrap();
    let shop = build_shop_menu(
        &mut ui,
        &merchant,
        &inventory,
        Wallet::new(20),
        &items,
        PricingRules::default(),
        5,
    )
    .unwrap();
    assert!(ui.contains(shop.root()));

    let station = ProcessingStation::new(2, 2, 2);
    let processing = build_processing_menu(&mut ui, &station, &processing_registry()).unwrap();
    assert!(ui.contains(processing.root()));
}
