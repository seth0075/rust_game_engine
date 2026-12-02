use rust_game_engine::{Collider, Entity, EventCursor, GridCoord, Transform2d, Vec2, World};

use super::*;
use crate::interaction::{
    InteractionCursor, InteractionEvent, InteractionEventKind, InteractionOption,
};
use crate::inventory::{Hotbar, Inventory, InventoryRef, with_inventory, with_registry};
use crate::items::{ItemRegistry, install_for_tests};

const ITEMS: &str = r#"
[[items]]
id = "furniture.chest"
name = "Chest"
category = "furniture"
max_stack = 5

[[items]]
id = "resource.wood"
name = "Wood"
category = "resource"
max_stack = 20
"#;

fn objects() -> ObjectRegistry {
    let mut registry = ObjectRegistry::new();
    registry
        .register(
            ObjectDefinition::new("chest", "Chest")
                .item("furniture.chest")
                .footprint(2, 1)
                .rotatable()
                .solid()
                .terrain(&["grass"])
                .health(3)
                .drop(ObjectDrop::new("resource.wood", 2, 2))
                .interaction(InteractionOption::new("open", "Open")),
        )
        .unwrap();
    registry
        .register(
            ObjectDefinition::new("lamp", "Lamp")
                .transition(StateTransition::new("toggle", "default", "lit"))
                .transition(StateTransition::new("toggle", "lit", "default")),
        )
        .unwrap();
    registry
}

fn world() -> World {
    let mut world = World::new();
    let mut items = ItemRegistry::new();
    items.load_toml_str(ITEMS, "test").unwrap();
    install_for_tests(&mut world, items);
    world.insert_resource(objects());
    let mut grid = ObjectGrid::default().with_bounds(10, 10);
    // Grass on the left, water on the right.
    grid.set_terrain(|tile| Some(if tile.x < 6 { "grass" } else { "water" }.to_owned()));
    world.insert_resource(grid);
    world.insert_resource(ObjectRng::default());
    world.insert_resource(PlacementConfig::default());
    world.insert_resource(PlacementPreview::default());
    world.insert_resource(InteractionCursor::default());
    world.register_event::<ObjectPlaced>();
    world.register_event::<ObjectRemoved>();
    world.register_event::<ObjectMoved>();
    world.register_event::<ObjectDamaged>();
    world.register_event::<ObjectDestroyed>();
    world.register_event::<ObjectStateChanged>();
    world.register_event::<ItemPickedUp>();
    world.register_event::<PickupBlocked>();
    world.register_event::<PlacementFailed>();
    world
}

fn tile(x: i32, y: i32) -> GridCoord {
    GridCoord::new(x, y)
}

fn player(world: &mut World, slots: usize) -> Entity {
    let player = world
        .spawn_object(Transform2d {
            position: Vec2::new(8.0, 8.0),
            ..Transform2d::default()
        })
        .unwrap();
    world.insert(player, Inventory::new(slots)).unwrap();
    world.insert(player, Hotbar::first(slots)).unwrap();
    world.insert(player, Placer::default()).unwrap();
    world.insert(player, Collector::new(20.0)).unwrap();
    player
}

fn give(world: &mut World, who: Entity, item: &str, quantity: u32) {
    with_registry(world, |world, registry| {
        let stack = registry.create_stack(item, quantity).unwrap();
        with_inventory(world, InventoryRef::backpack(who), |inventory| {
            inventory.add(registry, stack)
        })
        .unwrap()
        .unwrap();
    })
    .unwrap();
}

fn count_pickups(world: &World) -> usize {
    let mut count = 0;
    world.query::<&Pickup>(|_, _| count += 1).unwrap();
    count
}

fn events<E: 'static + Clone>(world: &World) -> Vec<E> {
    world
        .events::<E>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect()
}

#[test]
fn registry_rejects_bad_and_duplicate_definitions() {
    let mut registry = objects();
    assert!(matches!(
        registry.register(ObjectDefinition::new("chest", "Again")),
        Err(WorldObjectError::DuplicateObject(_))
    ));
    assert!(matches!(
        registry.register(ObjectDefinition::new("flat", "Flat").footprint(0, 1)),
        Err(WorldObjectError::InvalidDefinition { .. })
    ));
    assert!(matches!(
        registry.register(ObjectDefinition::new("odd", "Odd").drop(ObjectDrop::new("x", 3, 1))),
        Err(WorldObjectError::InvalidDefinition { .. })
    ));
    assert_eq!(
        registry.for_item("furniture.chest").unwrap().id.as_str(),
        "chest"
    );
}

#[test]
fn placing_covers_the_footprint_and_builds_components() {
    let mut world = world();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    let object = world.get::<WorldObject>(chest).unwrap();
    assert_eq!(object.cells, [tile(1, 1), tile(2, 1)]);
    assert_eq!(object_at(&world, tile(2, 1)), Some(chest));
    assert!(world.get::<Collider>(chest).is_some());
    assert!(world.get::<crate::Interactable>(chest).is_some());
    assert_eq!(world.get::<ObjectHealth>(chest).unwrap().current, 3);
    assert_eq!(events::<ObjectPlaced>(&world).len(), 1);
}

#[test]
fn placement_checks_bounds_occupancy_terrain_and_rotation() {
    let mut world = world();
    place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    let check =
        |world: &World, origin, rotation| check_placement(world, "chest", origin, rotation, None);
    assert!(matches!(
        check(&world, tile(2, 1), 0),
        Err(WorldObjectError::Occupied(_))
    ));
    assert!(matches!(
        check(&world, tile(-1, 0), 0),
        Err(WorldObjectError::OutOfBounds(_))
    ));
    assert!(matches!(
        check(&world, tile(5, 5), 0),
        Err(WorldObjectError::WrongTerrain { .. })
    ));
    assert!(check(&world, tile(3, 3), 1).is_ok());
    assert!(matches!(
        check_placement(&world, "lamp", tile(7, 7), 1, None),
        Err(WorldObjectError::NotRotatable(_))
    ));
    assert!(matches!(
        check_placement(&world, "nothing", tile(0, 0), 0, None),
        Err(WorldObjectError::UnknownObject(_))
    ));
}

#[test]
fn removing_frees_tiles_and_returns_the_item() {
    let mut world = world();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    remove_object(&mut world, chest, true).unwrap();
    assert_eq!(object_at(&world, tile(1, 1)), None);
    assert_eq!(count_pickups(&world), 1);
    assert_eq!(events::<ObjectRemoved>(&world).len(), 1);
    place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
}

#[test]
fn relocating_ignores_itself_and_keeps_the_old_spot_on_failure() {
    let mut world = world();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    relocate_object(&mut world, chest, tile(2, 1), 0).unwrap();
    assert_eq!(object_at(&world, tile(1, 1)), None);
    assert_eq!(object_at(&world, tile(3, 1)), Some(chest));

    let other = place_object(&mut world, "chest", tile(0, 5), 0).unwrap();
    assert!(relocate_object(&mut world, other, tile(2, 1), 0).is_err());
    assert_eq!(world.get::<WorldObject>(other).unwrap().origin, tile(0, 5));
    assert_eq!(object_at(&world, tile(0, 5)), Some(other));
}

#[test]
fn damage_destroys_and_drops_the_table() {
    let mut world = world();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    assert_eq!(
        damage_object(&mut world, chest, 1).unwrap(),
        DamageOutcome::Damaged { remaining: 2 }
    );
    assert_eq!(
        damage_object(&mut world, chest, 5).unwrap(),
        DamageOutcome::Destroyed
    );
    assert!(!world.is_alive(chest));
    assert_eq!(object_at(&world, tile(1, 1)), None);
    assert_eq!(count_pickups(&world), 1);
    assert_eq!(events::<ObjectDestroyed>(&world).len(), 1);
    let lamp = place_object(&mut world, "lamp", tile(7, 7), 0).unwrap();
    assert!(matches!(
        damage_object(&mut world, lamp, 1),
        Err(WorldObjectError::NotDestructible(_))
    ));
}

#[test]
fn states_follow_transitions() {
    let mut world = world();
    let lamp = place_object(&mut world, "lamp", tile(7, 7), 0).unwrap();
    assert!(!trigger_object(&mut world, lamp, "smash").unwrap());
    assert!(trigger_object(&mut world, lamp, "toggle").unwrap());
    assert_eq!(world.get::<WorldObject>(lamp).unwrap().state, "lit");
    assert!(trigger_object(&mut world, lamp, "toggle").unwrap());
    assert_eq!(world.get::<WorldObject>(lamp).unwrap().state, "default");
    assert_eq!(events::<ObjectStateChanged>(&world).len(), 2);
}

#[test]
fn interactions_route_to_objects_by_action_name() {
    let mut world = world();
    let lamp = place_object(&mut world, "lamp", tile(7, 7), 0).unwrap();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    let performed = |target, action: &str| InteractionEvent {
        actor: lamp,
        target: Some(target),
        action: action.into(),
        kind: InteractionEventKind::Performed,
    };
    route_interactions(
        &mut world,
        &[
            performed(lamp, "toggle"),
            performed(chest, "hit"),
            performed(chest, "remove"),
        ],
    )
    .unwrap();
    assert_eq!(world.get::<WorldObject>(lamp).unwrap().state, "lit");
    assert!(!world.is_alive(chest));
}

#[test]
fn objects_survive_a_save_round_trip() {
    let mut world = world();
    let chest = place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    damage_object(&mut world, chest, 1).unwrap();
    let lamp = place_object(&mut world, "lamp", tile(7, 7), 0).unwrap();
    trigger_object(&mut world, lamp, "toggle").unwrap();
    let mut saves = save_objects(&world).unwrap();
    saves.sort_by_key(|save| save.x);

    let mut fresh = self::world();
    restore_objects(&mut fresh, &saves).unwrap();
    let mut again = save_objects(&fresh).unwrap();
    again.sort_by_key(|save| save.x);
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].health, saves[0].health);
    assert_eq!(again[1].state, "lit");
}

#[test]
fn collectors_pick_up_items_in_reach() {
    let mut world = world();
    let who = player(&mut world, 2);
    let stack = with_registry(&mut world, |_, r| {
        r.create_stack("resource.wood", 4).unwrap()
    })
    .unwrap();
    let near = spawn_pickup(&mut world, stack.clone(), Vec2::new(12.0, 8.0)).unwrap();
    let far = spawn_pickup(&mut world, stack, Vec2::new(200.0, 8.0)).unwrap();
    super::pickups::pickup_system(&mut world).unwrap();
    assert!(!world.is_alive(near));
    assert!(world.is_alive(far));
    let picked = events::<ItemPickedUp>(&world);
    assert_eq!((picked[0].collector, picked[0].quantity), (who, 4));
}

#[test]
fn full_inventories_leave_the_remainder_and_warn_once() {
    let mut world = world();
    let who = player(&mut world, 1);
    give(&mut world, who, "resource.wood", 18);
    let stack = with_registry(&mut world, |_, r| {
        r.create_stack("resource.wood", 5).unwrap()
    })
    .unwrap();
    let pickup = spawn_pickup(&mut world, stack, Vec2::new(8.0, 8.0)).unwrap();
    super::pickups::pickup_system(&mut world).unwrap();
    super::pickups::pickup_system(&mut world).unwrap();
    assert_eq!(world.get::<Pickup>(pickup).unwrap().stack.quantity(), 3);
    assert_eq!(events::<PickupBlocked>(&world).len(), 1);
}

#[test]
fn placing_from_the_hotbar_consumes_exactly_one_item() {
    let mut world = world();
    let who = player(&mut world, 2);
    give(&mut world, who, "furniture.chest", 2);
    assert_eq!(selected_placeable(&world, who).unwrap().1.as_str(), "chest");
    place_from_hotbar(&mut world, who, tile(1, 1), 0).unwrap();
    let remaining = world
        .get::<Inventory>(who)
        .unwrap()
        .get(0)
        .unwrap()
        .quantity();
    assert_eq!(remaining, 1);
    // A blocked spot fails before touching the inventory.
    assert!(place_from_hotbar(&mut world, who, tile(2, 1), 0).is_err());
    let remaining = world
        .get::<Inventory>(who)
        .unwrap()
        .get(0)
        .unwrap()
        .quantity();
    assert_eq!(remaining, 1);
}

#[test]
fn the_preview_follows_the_cursor_and_reports_problems() {
    let mut world = world();
    let who = player(&mut world, 2);
    give(&mut world, who, "furniture.chest", 1);
    world.insert_resource(InteractionCursor(Some(Vec2::new(20.0, 20.0))));
    super::placement::preview_system(&mut world).unwrap();
    {
        let preview = world.resource::<PlacementPreview>().unwrap();
        assert_eq!(preview.target(), Some(tile(1, 1)));
        assert!(preview.is_valid());
    }
    place_object(&mut world, "chest", tile(1, 1), 0).unwrap();
    super::placement::preview_system(&mut world).unwrap();
    assert!(!world.resource::<PlacementPreview>().unwrap().is_valid());
}
