use super::*;
use crate::{
    Collider, CollisionEvent, CollisionEventKind, CollisionWorld, Time, Transform2d, World,
};
use glam::Vec2;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

type Log = Rc<RefCell<Vec<&'static str>>>;

// Builds a system that appends `name` to a shared log when it runs.
fn logger(log: &Log, name: &'static str) -> impl FnMut(&mut World) -> SystemResult + 'static {
    let log = Rc::clone(log);
    move |_| {
        log.borrow_mut().push(name);
        Ok(())
    }
}

fn new_log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

#[test]
fn stages_run_in_order_regardless_of_registration_order() {
    let log = new_log();
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("last", logger(&log, "last")).stage(Stage::Last))
        .unwrap()
        .add_system(SystemConfig::new("update", logger(&log, "update")))
        .unwrap()
        .add_system(SystemConfig::new("first", logger(&log, "first")).stage(Stage::First))
        .unwrap()
        .add_system(SystemConfig::new("second", logger(&log, "second")))
        .unwrap();
    schedule.run(&mut World::new()).unwrap();
    assert_eq!(*log.borrow(), ["first", "update", "second", "last"]);
    assert_eq!(schedule.len(), 4);
}

#[test]
fn before_and_after_constraints_reorder_systems_in_a_stage() {
    let log = new_log();
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("c", logger(&log, "c")).after("b"))
        .unwrap()
        .add_system(SystemConfig::new("b", logger(&log, "b")).after("a"))
        .unwrap()
        .add_system(SystemConfig::new("a", logger(&log, "a")))
        .unwrap()
        .add_system(SystemConfig::new("z", logger(&log, "z")).before("a"))
        .unwrap();
    assert_eq!(schedule.execution_order().unwrap(), ["z", "a", "b", "c"]);
    schedule.run(&mut World::new()).unwrap();
    assert_eq!(*log.borrow(), ["z", "a", "b", "c"]);
}

#[test]
fn bad_constraints_are_reported_before_anything_runs() {
    let log = new_log();
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("a", logger(&log, "a")).after("b"))
        .unwrap();
    schedule
        .add_system(SystemConfig::new("b", logger(&log, "b")).after("a"))
        .unwrap();
    assert!(matches!(
        schedule.run(&mut World::new()),
        Err(ScheduleError::Cycle(_))
    ));

    let mut schedule = Schedule::new();
    assert!(matches!(
        schedule
            .add_system(SystemConfig::new("a", logger(&log, "a")))
            .unwrap()
            .add_system(SystemConfig::new("a", logger(&log, "a"))),
        Err(ScheduleError::DuplicateSystem(_))
    ));

    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("a", logger(&log, "a")).after("ghost"))
        .unwrap();
    assert!(matches!(
        schedule.run(&mut World::new()),
        Err(ScheduleError::UnknownSystem { .. })
    ));

    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("late", logger(&log, "late")).stage(Stage::Last))
        .unwrap()
        .add_system(
            SystemConfig::new("early", logger(&log, "early"))
                .stage(Stage::First)
                .after("late"),
        )
        .unwrap();
    assert!(matches!(
        schedule.run(&mut World::new()),
        Err(ScheduleError::StageConflict { .. })
    ));
    assert!(log.borrow().is_empty());
}

#[test]
fn conditions_skip_systems_without_stopping_the_schedule() {
    let log = new_log();
    let mut world = World::new();
    let mut schedule = Schedule::new();
    schedule
        .add_system(
            SystemConfig::new("needs_score", logger(&log, "needs_score"))
                .run_if(resource_exists::<u32>()),
        )
        .unwrap()
        .add_system(SystemConfig::new("always", logger(&log, "always")))
        .unwrap();
    schedule.run(&mut world).unwrap();
    assert_eq!(*log.borrow(), ["always"]);
    world.insert_resource(1_u32);
    schedule.run(&mut world).unwrap();
    assert_eq!(*log.borrow(), ["always", "needs_score", "always"]);
}

#[test]
fn system_errors_stop_the_run_and_name_the_system() {
    let log = new_log();
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("bad", |_: &mut World| -> SystemResult {
            Err("boom".into())
        }))
        .unwrap()
        .add_system(SystemConfig::new("after", logger(&log, "after")).after("bad"))
        .unwrap();
    let error = schedule.run(&mut World::new()).unwrap_err();
    assert!(matches!(&error, ScheduleError::System { name, .. } if name == "bad"));
    assert!(error.to_string().contains("boom"));
    assert!(log.borrow().is_empty());
}

#[test]
fn commands_queued_by_a_system_apply_before_the_next_stage() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut schedule = Schedule::new();
    schedule
        .add_system(
            SystemConfig::new("spawner", |world: &mut World| -> SystemResult {
                world.commands()?.spawn();
                world.commands()?.spawn();
                // Nothing has happened yet within the same stage.
                assert_eq!(world.entity_count(), 0);
                Ok(())
            })
            .stage(Stage::PreUpdate),
        )
        .unwrap();
    let observer = Rc::clone(&seen);
    schedule
        .add_system(SystemConfig::new(
            "observer",
            move |world: &mut World| -> SystemResult {
                observer.borrow_mut().push(world.entity_count());
                Ok(())
            },
        ))
        .unwrap();
    schedule.run(&mut World::new()).unwrap();
    assert_eq!(*seen.borrow(), [2]);
}

#[test]
fn only_the_schedule_that_owns_events_advances_them() {
    #[derive(Debug, PartialEq)]
    struct Ping;
    let mut world = World::new();
    world.register_event::<Ping>();
    world.send_event(Ping).unwrap();

    let mut passive = Schedule::new();
    for _ in 0..3 {
        passive.run(&mut world).unwrap();
    }
    assert_eq!(world.events::<Ping>().unwrap().len(), 1);

    let mut owner = Schedule::new().updates_events(true);
    owner.run(&mut world).unwrap();
    owner.run(&mut world).unwrap();
    assert!(world.events::<Ping>().unwrap().is_empty());
}

#[test]
fn collision_system_turns_overlaps_into_events() {
    let mut world = World::new();
    world.register_event::<CollisionEvent>();
    world.insert_resource(CollisionWorld::new(2.0).unwrap());
    let mut spawn = |x: f32| {
        let entity = world
            .spawn_object(Transform2d {
                position: Vec2::new(x, 0.0),
                ..Transform2d::default()
            })
            .unwrap();
        world
            .set_collider(entity, Collider::new(Vec2::ZERO, Vec2::ONE).unwrap())
            .unwrap();
        entity
    };
    let (a, b) = (spawn(0.0), spawn(0.5));

    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("collisions", collision_system))
        .unwrap();
    schedule.run(&mut world).unwrap();
    let events: Vec<_> = world
        .events::<CollisionEvent>()
        .unwrap()
        .iter()
        .copied()
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, CollisionEventKind::Enter);
    assert_eq!([events[0].a, events[0].b], [a.min(b), a.max(b)]);

    // Running again without movement produces nothing new.
    schedule.run(&mut world).unwrap();
    assert_eq!(world.events::<CollisionEvent>().unwrap().len(), 1);
}

#[test]
fn builtin_systems_report_missing_resources() {
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("animate", animation_system))
        .unwrap();
    let mut world = World::new();
    assert!(matches!(
        schedule.run(&mut world),
        Err(ScheduleError::System { .. })
    ));

    // With a clock and an event queue, an empty world animates fine.
    let mut time = Time::new(Instant::now());
    time.begin_frame(Instant::now(), Duration::from_millis(16))
        .unwrap();
    world.insert_resource(time);
    world.register_event::<EntityAnimationEvent>();
    schedule.run(&mut world).unwrap();
}

#[test]
fn asset_system_installs_background_loads_and_reports_events() {
    let mut world = World::new();
    world.register_event::<crate::AssetEvent>();
    let mut assets = crate::AssetManager::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets"));
    let handle = assets.load_async::<crate::Texture>("sprites.png").unwrap();
    world.insert_resource(assets);

    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("assets", asset_system))
        .unwrap();
    // The worker thread finishes on its own time, so keep running until the event shows up.
    let deadline = Instant::now() + Duration::from_secs(5);
    while world.events::<crate::AssetEvent>().unwrap().is_empty() && Instant::now() < deadline {
        schedule.run(&mut world).unwrap();
    }
    let events: Vec<_> = world
        .events::<crate::AssetEvent>()
        .unwrap()
        .iter()
        .cloned()
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, crate::AssetEventKind::Loaded);
    assert_eq!(events[0].id, *handle.id());
}
