use std::time::Duration;

use rust_game_engine::{Entity, EventCursor, GridCoord, Transform2d, World};

use super::*;
use crate::inventory::{Inventory, ItemSprites};
use crate::items::{ItemRegistry, install_for_tests};
use crate::world_objects::{
    ObjectDefinition, ObjectId, ObjectRegistry, ObjectStateChanged, StateTransition, WorldObject,
};

const ITEMS: &str = r#"
[[items]]
id = "resource.ore"
name = "Ore"
category = "resource"
max_stack = 20

[[items]]
id = "resource.gem"
name = "Gem"
category = "resource"
max_stack = 20
"#;

fn test_world() -> World {
    let mut world = World::new();
    let mut items = ItemRegistry::new();
    items.load_toml_str(ITEMS, "simulation tests").unwrap();
    install_for_tests(&mut world, items);
    world.insert_resource(GameClock::new(GameClockConfig::default()).unwrap());
    world.insert_resource(GameTimeDelta::default());
    world.insert_resource(WorldSchedule::default());
    world.insert_resource(WorldConditions::default());
    world.insert_resource(MapConditions::default());
    world.insert_resource(WorldRng::new(1));
    world.insert_resource(WeatherTable::default());
    world.insert_resource(DailyResetCursor::default());
    world.insert_resource(super::environment::WeatherCursor::default());
    world.register_event::<GameTimeEvent>();
    world.register_event::<ScheduledWorldEvent>();
    world.register_event::<DailyResetApplied>();
    world.register_event::<WeatherChanged>();
    world.register_event::<LifecycleStageChanged>();
    world.register_event::<ObjectStateChanged>();
    world
}

fn spawned(world: &mut World) -> Entity {
    world.spawn_object(Transform2d::default()).unwrap()
}

#[test]
fn clock_separates_game_time_and_applies_calendar_periods() {
    let calendar = Calendar::new(vec![
        CalendarPeriod::new("Bloom", 2).unwrap(),
        CalendarPeriod::new("Heat", 3).unwrap(),
    ])
    .unwrap();
    let mut clock = GameClock::new(GameClockConfig {
        real_per_game_minute: Duration::from_secs(2),
        calendar,
        start_hour: 23,
        start_minute: 59,
    })
    .unwrap();
    let first = clock.advance(Duration::from_secs(3)).unwrap();
    assert_eq!(first.game_minutes, 1);
    assert_eq!((clock.day(), clock.hour(), clock.minute()), (2, 0, 0));
    assert_eq!(clock.date().period, "Bloom");
    let second = clock.advance_minutes(2 * 24 * 60 - 1).unwrap();
    assert_eq!(clock.date().period, "Heat");
    assert_eq!(clock.date().day_of_period, 1);
    assert!(second.events.iter().any(|event| matches!(
        event,
        GameTimeEvent::PeriodChanged { date } if date.period == "Heat"
    )));
}

#[test]
fn clock_emits_changes_and_skip_time_crosses_day_and_year() {
    let world = test_world();
    let advance = skip_game_time(&world, 18 * 60).unwrap();
    assert_eq!(world.resource::<GameClock>().unwrap().hour(), 0);
    assert!(
        advance
            .events
            .iter()
            .any(|event| matches!(event, GameTimeEvent::DayChanged { day: 2, .. }))
    );
    assert!(
        advance
            .events
            .iter()
            .any(|event| matches!(event, GameTimeEvent::DailyReset { day: 2 }))
    );
    tick_game_clock(&world, Duration::ZERO).unwrap();
    assert_eq!(
        world.resource::<GameTimeDelta>().unwrap().delta,
        Duration::from_secs(18 * 60 * 60)
    );
}

#[test]
fn world_events_repeat_and_fire_after_skipped_time() {
    let world = test_world();
    schedule_event(&world, "hourly", "bell", 5, Some(3)).unwrap();
    skip_game_time(&world, 12).unwrap();
    let mut world = world;
    advance_world_schedule(&mut world).unwrap();
    let events: Vec<_> = world
        .events::<ScheduledWorldEvent>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, "bell");
    assert_eq!(events[0].occurrences, 3);
    assert!(matches!(
        schedule_event(&world, "invalid", "x", 1, Some(0)),
        Err(SimulationError::InvalidSchedule)
    ));
}

#[test]
fn delayed_object_transitions_fire_at_their_due_time() {
    let mut world = test_world();
    let mut objects = ObjectRegistry::new();
    objects
        .register(
            ObjectDefinition::new("gate", "Gate")
                .transition(StateTransition::new("open", "closed", "open")),
        )
        .unwrap();
    world.insert_resource(objects);
    let entity = spawned(&mut world);
    world
        .insert(
            entity,
            WorldObject {
                id: ObjectId::new("gate"),
                origin: GridCoord::new(0, 0),
                rotation: 0,
                state: "closed".to_owned(),
                cells: vec![GridCoord::new(0, 0)],
            },
        )
        .unwrap();
    schedule_object_transition(&world, entity, "open", 5).unwrap();
    skip_game_time(&world, 4).unwrap();
    advance_world_schedule(&mut world).unwrap();
    assert_eq!(world.get::<WorldObject>(entity).unwrap().state, "closed");
    skip_game_time(&world, 1).unwrap();
    advance_world_schedule(&mut world).unwrap();
    assert_eq!(world.get::<WorldObject>(entity).unwrap().state, "open");
}

#[test]
fn daily_resets_restore_world_object_state() {
    let mut world = test_world();
    let entity = spawned(&mut world);
    world
        .insert(
            entity,
            WorldObject {
                id: ObjectId::new("lever"),
                origin: GridCoord::new(0, 0),
                rotation: 0,
                state: "on".to_owned(),
                cells: vec![GridCoord::new(0, 0)],
            },
        )
        .unwrap();
    world
        .insert(
            entity,
            DailyReset {
                state: "off".to_owned(),
            },
        )
        .unwrap();
    skip_game_time(&world, 18 * 60).unwrap();
    advance_world_schedule(&mut world).unwrap();
    assert_eq!(world.get::<WorldObject>(entity).unwrap().state, "off");
    let resets: Vec<_> = world
        .events::<DailyResetApplied>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect();
    assert_eq!(resets.len(), 1);
    assert_eq!(resets[0].entity, entity);
}

#[test]
fn generators_accrue_offline_and_keep_overflow_pending() {
    let mut world = test_world();
    let entity = spawned(&mut world);
    world.insert(entity, Inventory::new(1)).unwrap();
    let items = world.resource::<ItemRegistry>().unwrap().clone();
    let gems = items.create_stack("resource.gem", 20).unwrap();
    world
        .get_mut::<Inventory>(entity)
        .unwrap()
        .try_add(&items, gems)
        .unwrap();
    world
        .insert(
            entity,
            PeriodicResourceGenerator::new("resource.ore", 2, 5).unwrap(),
        )
        .unwrap();
    world.resource_mut::<GameTimeDelta>().unwrap().delta = Duration::from_secs(12 * 60);
    advance_world_schedule(&mut world).unwrap();
    assert_eq!(
        world
            .get::<PeriodicResourceGenerator>(entity)
            .unwrap()
            .pending(),
        4
    );
    world
        .get_mut::<Inventory>(entity)
        .unwrap()
        .take(0, None)
        .unwrap();
    world.resource_mut::<GameTimeDelta>().unwrap().delta = Duration::ZERO;
    advance_world_schedule(&mut world).unwrap();
    assert_eq!(
        world
            .get::<Inventory>(entity)
            .unwrap()
            .count("resource.ore"),
        4
    );
}

#[test]
fn weather_uses_seeded_rules_and_map_overrides() {
    let mut world = test_world();
    let mut table = WeatherTable::default();
    table
        .set(
            "Spring",
            vec![WeatherOption {
                weather: Weather::Rain,
                weight: 1,
            }],
        )
        .unwrap();
    table.set_growth_modifier(Weather::Rain, 0.5).unwrap();
    world.insert_resource(table);
    skip_game_time(&world, 18 * 60).unwrap();
    advance_weather(&world).unwrap();
    assert_eq!(
        world.resource::<WorldConditions>().unwrap().weather,
        Weather::Rain
    );
    assert_eq!(growth_multiplier(&world, None).unwrap(), 0.5);

    world
        .resource_mut::<MapConditions>()
        .unwrap()
        .get_mut("cave")
        .weather = Some(Weather::Clear);
    assert_eq!(weather_for(&world, Some("cave")).unwrap(), Weather::Clear);
    assert_eq!(weather_for(&world, Some("field")).unwrap(), Weather::Rain);

    let mut first = WorldRng::new(27);
    let mut second = WorldRng::new(27);
    assert_eq!(
        (first.next_u64(), first.next_u64()),
        (second.next_u64(), second.next_u64())
    );
}

#[test]
fn headless_world_replay_is_deterministic_across_days() {
    fn replay(seed: u64) -> Vec<(u64, Weather, u64)> {
        let mut world = test_world();
        seed_world_rng(&world, seed).unwrap();
        let mut table = WeatherTable::default();
        table
            .set(
                "Spring",
                vec![
                    WeatherOption {
                        weather: Weather::Clear,
                        weight: 1,
                    },
                    WeatherOption {
                        weather: Weather::Rain,
                        weight: 1,
                    },
                    WeatherOption {
                        weather: Weather::Snow,
                        weight: 1,
                    },
                ],
            )
            .unwrap();
        world.insert_resource(table);
        schedule_event(&world, "daily", "tick", 1440, Some(1440)).unwrap();
        let mut cursor = EventCursor::<ScheduledWorldEvent>::new();
        let mut result = Vec::new();
        for _ in 0..14 {
            skip_game_time(&world, 1440).unwrap();
            advance_weather(&world).unwrap();
            advance_world_schedule(&mut world).unwrap();
            let occurrences: u64 = world
                .events::<ScheduledWorldEvent>()
                .unwrap()
                .read(&mut cursor)
                .map(|event| event.occurrences)
                .sum();
            result.push((
                world.resource::<GameClock>().unwrap().day(),
                world.resource::<WorldConditions>().unwrap().weather,
                occurrences,
            ));
            world.update_events();
        }
        result
    }

    let first = replay(27);
    assert_eq!(first, replay(27));
    assert_ne!(first, replay(81));
    assert_eq!(first.len(), 14);
    assert!(first.iter().all(|(_, _, occurrences)| *occurrences == 1));
}

#[test]
fn lifecycle_growth_uses_environment_and_repeats_renewable_stages() {
    let mut world = test_world();
    let mut definitions = LifecycleRegistry::new();
    definitions
        .register(
            LifecycleDefinition::new(
                "crystal",
                [
                    LifecycleStageDefinition::new("growing", 2).requiring("charged"),
                    LifecycleStageDefinition::new("mature", 3),
                ],
            )
            .renewable(),
        )
        .unwrap();
    world.insert_resource(definitions);
    let entity = spawned(&mut world);
    world
        .insert(entity, Lifecycle::new("crystal").on_map("cave"))
        .unwrap();
    world
        .resource_mut::<WorldConditions>()
        .unwrap()
        .growth_multiplier = 2.0;
    world
        .resource_mut::<WorldConditions>()
        .unwrap()
        .tags
        .insert("charged".to_owned());
    world
        .resource_mut::<MapConditions>()
        .unwrap()
        .get_mut("cave")
        .growth_multiplier = 0.5;

    advance_lifecycles(&mut world, 2.0).unwrap();
    assert_eq!(world.get::<Lifecycle>(entity).unwrap().stage, 1);
    advance_lifecycles(&mut world, 5.0).unwrap();
    assert_eq!(world.get::<Lifecycle>(entity).unwrap().stage, 1);
    let changes: Vec<_> = world
        .events::<LifecycleStageChanged>()
        .unwrap()
        .read(&mut EventCursor::new())
        .cloned()
        .collect();
    assert_eq!(changes.len(), 3);
    assert_eq!(growth_multiplier(&world, Some("cave")).unwrap(), 1.0);
}

#[test]
fn lifecycle_stage_changes_update_sprite_regions() {
    let mut world = test_world();
    let mut definitions = LifecycleRegistry::new();
    definitions
        .register(LifecycleDefinition::new(
            "plant",
            [
                LifecycleStageDefinition::new("seed", 1),
                LifecycleStageDefinition::new("sprout", 1).sprite("sprites.toml", "flower"),
            ],
        ))
        .unwrap();
    world.insert_resource(definitions);
    let asset_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut sprites = ItemSprites::new();
    sprites.load(&asset_root, "sprites.toml").unwrap();
    world.insert_resource(sprites);
    let entity = spawned(&mut world);
    world.insert(entity, Lifecycle::new("plant")).unwrap();
    advance_lifecycles(&mut world, 1.0).unwrap();
    assert!(world.get::<rust_game_engine::Sprite>(entity).is_some());
}

#[test]
fn unloaded_areas_can_calculate_elapsed_time() {
    assert_eq!(unloaded_area_elapsed(25, 50), 25);
    assert_eq!(unloaded_area_elapsed(50, 25), 0);
}
