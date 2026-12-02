use rust_game_engine::{Console, World};

use crate::{
    GameClock, GameClockConfig, GameState, Inventory, ItemDefinition, ItemRegistry, PersistentId,
    register_gameplay_debug_commands,
};

#[test]
fn commands_grant_atomically_and_inspect_flags() {
    let mut world = World::new();
    let player = world.spawn().unwrap();
    world
        .insert(player, PersistentId::new("player").unwrap())
        .unwrap();
    world.insert(player, Inventory::new(1)).unwrap();
    let mut items = ItemRegistry::new();
    let mut apple = ItemDefinition::new("apple", "Apple").unwrap();
    apple.max_stack = 5;
    items.register(apple).unwrap();
    world.insert_resource(items);
    let mut flags = GameState::default();
    flags.set_flag("opened", true).unwrap();
    world.insert_resource(flags);
    let mut console = Console::new();
    register_gameplay_debug_commands(&mut console).unwrap();
    assert_eq!(
        console.execute(&mut world, "flag opened").unwrap(),
        "opened = true"
    );
    console.execute(&mut world, "grant player apple 4").unwrap();
    assert!(console.execute(&mut world, "grant player apple 2").is_err());
    assert_eq!(world.get::<Inventory>(player).unwrap().count("apple"), 4);
    assert!(
        console
            .execute(&mut world, "grant player missing 1")
            .is_err()
    );
    world.insert_resource(GameClock::new(GameClockConfig::default()).unwrap());
    assert!(console.execute(&mut world, "time_skip 10").is_err());
    assert_eq!(world.resource::<GameClock>().unwrap().total_minutes(), 0);
}
