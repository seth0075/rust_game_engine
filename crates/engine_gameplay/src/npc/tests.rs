use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use rust_game_engine::{
    AnimationClip, AnimationFrame, AnimationSet, AnimationState, Character, Collider, Direction,
    EventCursor, Grid, GridCoord, MovementConfig, Texture, TextureRegion, Tilemap, Tileset, Vec2,
    World,
};

use super::*;
use crate::{
    GameClock, GameClockConfig, InteractionCancel, InteractionRequest, MapConditions, NavGrid,
    Weather, WorldConditions, WorldRng,
};

fn context(minute: u16) -> AiContext {
    AiContext {
        minute_of_day: minute,
        weather: Weather::Clear,
        tags: BTreeSet::new(),
        target: None,
    }
}

fn definition() -> NpcDefinition {
    let texture = Texture::from_rgba8([1, 1], vec![255; 4]).unwrap();
    let frame = AnimationFrame::new(
        TextureRegion {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        Duration::from_secs(1),
    );
    let clip = AnimationClip::new(vec![frame], true).unwrap();
    let mut set = AnimationSet::new(texture);
    set.add_state(
        "idle",
        AnimationState::new(0).with_clip(Direction::Down, clip),
    )
    .unwrap();
    NpcDefinition {
        id: "npc.mira".into(),
        name: "Mira".into(),
        animations: Arc::new(set),
        size: Vec2::ONE,
        movement: MovementConfig {
            walk_speed: 1.0,
            run_speed: 1.0,
            acceleration: 100.0,
        },
        collider: None,
        default_behavior: Behavior::Idle,
        schedule: NpcSchedule::default(),
        ai: AiParameters {
            arrival_radius: 0.06,
            ..AiParameters::default()
        },
    }
}

fn setup(definition: NpcDefinition) -> (World, NpcRegistry, rust_game_engine::Entity, NavGrid) {
    let mut registry = NpcRegistry::new();
    registry.register(definition).unwrap();
    let mut world = World::new();
    world.register_event::<InteractionRequest>();
    world.register_event::<InteractionCancel>();
    let entity = spawn_npc(
        &mut world,
        &registry,
        "npc.mira",
        "farm",
        Vec2::new(0.5, 0.5),
    )
    .unwrap();
    let grid = Grid::new(GridCoord::new(0, 0), 5, 5, Vec2::ONE).unwrap();
    (world, registry, entity, NavGrid::new(grid))
}

fn tick(
    world: &mut World,
    entity: rust_game_engine::Entity,
    nav: &NavGrid,
    context: &AiContext,
    observer: Option<Vec2>,
    rng: &mut WorldRng,
    delta: Duration,
) -> NpcTick {
    update_npc(
        world,
        entity,
        NpcUpdate {
            navigation: nav,
            tiles: None,
            context,
            observer,
            dynamic_obstacles: &[],
            delta,
            rng,
        },
    )
    .unwrap()
}

#[test]
fn instantiate_and_restore_persistent_data() {
    let (mut world, registry, entity, _) = setup(definition());
    world
        .get_mut::<Npc>(entity)
        .unwrap()
        .data
        .insert("friendship".into(), "7".into());
    let saved = save_npc(&world, entity).unwrap();
    let serialized = toml::to_string(&saved).unwrap();
    let saved: NpcSave = toml::from_str(&serialized).unwrap();
    assert!(matches!(
        restore_npc(&mut world, &registry, &saved),
        Err(NpcError::AlreadySpawned(_))
    ));
    world.despawn(entity).unwrap();
    let restored = restore_npc(&mut world, &registry, &saved).unwrap();
    assert_eq!(save_npc(&world, restored).unwrap(), saved);
    assert!(
        world
            .get::<rust_game_engine::CompositeAnimator>(restored)
            .is_some()
    );
}

#[test]
fn schedule_conditions_priorities_midnight_and_world_context() {
    let mut schedule = NpcSchedule::default();
    let entry = |start, behavior, condition, priority| NpcScheduleEntry {
        start_minute: start,
        behavior,
        condition,
        priority,
    };
    schedule
        .add(entry(480, Behavior::Idle, BehaviorCondition::Always, 0))
        .unwrap();
    schedule
        .add(entry(
            1200,
            Behavior::Wander { radius: 2 },
            BehaviorCondition::Always,
            0,
        ))
        .unwrap();
    schedule
        .add(entry(
            600,
            Behavior::Wander { radius: 3 },
            BehaviorCondition::Weather(Weather::Rain),
            1,
        ))
        .unwrap();
    schedule
        .add(entry(
            600,
            Behavior::Wander { radius: 4 },
            BehaviorCondition::Tag("festival".into()),
            2,
        ))
        .unwrap();
    assert_eq!(
        schedule.select(&context(60)).unwrap().unwrap().start_minute,
        1200
    );
    let mut world = World::new();
    world.insert_resource(GameClock::new(GameClockConfig::default()).unwrap());
    let mut conditions = WorldConditions {
        weather: Weather::Rain,
        ..WorldConditions::default()
    };
    conditions.tags.insert("festival".into());
    world.insert_resource(conditions);
    world.insert_resource(MapConditions::default());
    let now = AiContext::from_world(&world, "farm", None).unwrap();
    assert_eq!(now.minute_of_day, 360);
    assert_eq!(
        schedule.select(&now).unwrap().unwrap().behavior,
        Behavior::Wander { radius: 4 }
    );
}

#[test]
fn behavior_tree_and_target_selection() {
    let mut world = World::new();
    let first = world.spawn().unwrap();
    let second = world.spawn().unwrap();
    let targets = [
        NpcTarget {
            entity: first,
            position: Vec2::new(8.0, 0.0),
        },
        NpcTarget {
            entity: second,
            position: Vec2::new(2.0, 0.0),
        },
    ];
    let target = choose_target(Vec2::ZERO, 4.0, &targets).unwrap().unwrap();
    assert_eq!(target.entity, second);
    let mut ctx = context(0);
    ctx.target = Some(target);
    let tree = BehaviorNode::Selector(vec![
        BehaviorNode::Sequence(vec![
            BehaviorNode::Condition(BehaviorCondition::TargetVisible),
            BehaviorNode::Action(Behavior::Interact { target: second }),
        ]),
        BehaviorNode::Action(Behavior::Idle),
    ]);
    assert_eq!(
        evaluate_tree(&tree, &ctx),
        TreeOutcome::Success(Some(Behavior::Interact { target: second }))
    );
    ctx.target = None;
    assert_eq!(
        evaluate_tree(&tree, &ctx),
        TreeOutcome::Success(Some(Behavior::Idle))
    );
}

#[test]
fn destination_movement_interruptions_resume_and_throttle() {
    let mut def = definition();
    let destination = Behavior::Destination {
        map: "farm".into(),
        tile: GridCoord::new(3, 0),
        activity: "work".into(),
    };
    def.schedule
        .add(NpcScheduleEntry {
            start_minute: 0,
            behavior: destination.clone(),
            condition: BehaviorCondition::Always,
            priority: 0,
        })
        .unwrap();
    let (mut world, _, entity, nav) = setup(def);
    let mut rng = WorldRng::new(1);
    let ctx = context(360);
    let first = tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        None,
        &mut rng,
        Duration::from_millis(50),
    );
    assert!(first.decision_updated);
    assert_eq!(first.behavior, destination);
    assert!(
        !tick(
            &mut world,
            entity,
            &nav,
            &ctx,
            None,
            &mut rng,
            Duration::from_millis(50)
        )
        .decision_updated
    );
    let brain = world.get_mut::<NpcBrain>(entity).unwrap();
    assert!(brain.interrupt(10, Behavior::Idle).unwrap());
    assert!(!brain.interrupt(5, Behavior::Wander { radius: 1 }).unwrap());
    assert_eq!(
        tick(
            &mut world,
            entity,
            &nav,
            &ctx,
            None,
            &mut rng,
            Duration::from_millis(50)
        )
        .behavior,
        Behavior::Idle
    );
    world.get_mut::<NpcBrain>(entity).unwrap().resume();
    assert_eq!(
        tick(
            &mut world,
            entity,
            &nav,
            &ctx,
            None,
            &mut rng,
            Duration::from_millis(50)
        )
        .behavior,
        destination
    );
    for _ in 0..100 {
        let result = tick(
            &mut world,
            entity,
            &nav,
            &ctx,
            None,
            &mut rng,
            Duration::from_millis(50),
        );
        if result.path == Some(crate::PathStatus::Arrived) {
            break;
        }
    }
    assert!((world.get::<Character>(entity).unwrap().position().x - 3.5).abs() <= 0.06);
}

#[test]
fn transitions_interactions_and_cross_map_requests() {
    let (mut world, _, entity, nav) = setup(definition());
    let target = world.spawn().unwrap();
    world
        .get_mut::<NpcBrain>(entity)
        .unwrap()
        .add_transition(BehaviorTransition {
            from: Behavior::Idle,
            to: Behavior::Interact { target },
            condition: BehaviorCondition::TargetVisible,
            priority: 1,
        })
        .unwrap();
    let mut ctx = context(0);
    ctx.target = Some(NpcTarget {
        entity: target,
        position: Vec2::ONE,
    });
    let mut rng = WorldRng::new(2);
    tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        Some(Vec2::ZERO),
        &mut rng,
        Duration::from_millis(50),
    );
    assert_eq!(
        world
            .events::<InteractionRequest>()
            .unwrap()
            .read(&mut EventCursor::new())
            .count(),
        1
    );
    tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        Some(Vec2::ZERO),
        &mut rng,
        Duration::from_millis(50),
    );
    assert_eq!(
        world
            .events::<InteractionRequest>()
            .unwrap()
            .read(&mut EventCursor::new())
            .count(),
        1
    );
    world
        .get_mut::<NpcBrain>(entity)
        .unwrap()
        .interrupt(
            2,
            Behavior::Destination {
                map: "town".into(),
                tile: GridCoord::new(0, 0),
                activity: "visit".into(),
            },
        )
        .unwrap();
    let result = tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        Some(Vec2::ZERO),
        &mut rng,
        Duration::from_millis(50),
    );
    assert_eq!(result.required_map.as_deref(), Some("town"));
    assert_eq!(
        world
            .events::<InteractionCancel>()
            .unwrap()
            .read(&mut EventCursor::new())
            .count(),
        1
    );
}

#[test]
fn tree_reacts_to_perceived_target_and_reverts_when_it_leaves() {
    let (mut world, _, entity, nav) = setup(definition());
    let target = world.spawn().unwrap();
    let candidates = [NpcTarget {
        entity: target,
        position: Vec2::new(1.0, 0.5),
    }];
    let brain = world.get_mut::<NpcBrain>(entity).unwrap();
    let perceived = brain.perceive(Vec2::new(0.5, 0.5), &candidates).unwrap();
    brain.set_tree(Some(BehaviorNode::InteractWithTarget));
    let mut ctx = context(0);
    ctx.target = perceived;
    let mut rng = WorldRng::new(5);
    let result = tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        Some(Vec2::ZERO),
        &mut rng,
        Duration::from_millis(100),
    );
    assert_eq!(result.behavior, Behavior::Interact { target });
    ctx.target = None;
    let result = tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        Some(Vec2::ZERO),
        &mut rng,
        Duration::from_millis(100),
    );
    assert_eq!(result.behavior, Behavior::Idle);
    assert_eq!(
        world
            .events::<InteractionCancel>()
            .unwrap()
            .read(&mut EventCursor::new())
            .count(),
        1
    );
}

#[test]
fn wandering_moves_and_tile_collision_has_a_collider() {
    let mut def = definition();
    def.default_behavior = Behavior::Wander { radius: 2 };
    def.collider = Some(Collider::new(Vec2::ZERO, Vec2::splat(0.2)).unwrap());
    let (mut world, _, entity, nav) = setup(def);
    let map = Tilemap::new(nav.grid().clone(), Tileset::default());
    let mut rng = WorldRng::new(42);
    for _ in 0..15 {
        update_npc(
            &mut world,
            entity,
            NpcUpdate {
                navigation: &nav,
                tiles: Some(&map),
                context: &context(0),
                observer: Some(Vec2::ZERO),
                dynamic_obstacles: &[],
                delta: Duration::from_millis(50),
                rng: &mut rng,
            },
        )
        .unwrap();
    }
    assert_ne!(
        world.get::<Character>(entity).unwrap().position(),
        Vec2::new(0.5, 0.5)
    );
}

#[test]
fn interruption_resumes_new_schedule() {
    let mut def = definition();
    def.schedule
        .add(NpcScheduleEntry {
            start_minute: 0,
            behavior: Behavior::Idle,
            condition: BehaviorCondition::Always,
            priority: 0,
        })
        .unwrap();
    def.schedule
        .add(NpcScheduleEntry {
            start_minute: 0,
            behavior: Behavior::Wander { radius: 2 },
            condition: BehaviorCondition::Tag("festival".into()),
            priority: 1,
        })
        .unwrap();
    let (mut world, _, entity, nav) = setup(def);
    let mut rng = WorldRng::new(4);
    let mut ctx = context(0);
    tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        None,
        &mut rng,
        Duration::from_millis(50),
    );
    world
        .get_mut::<NpcBrain>(entity)
        .unwrap()
        .interrupt(10, Behavior::Idle)
        .unwrap();
    ctx.tags.insert("festival".into());
    tick(
        &mut world,
        entity,
        &nav,
        &ctx,
        None,
        &mut rng,
        Duration::from_millis(50),
    );
    world.get_mut::<NpcBrain>(entity).unwrap().resume();
    assert_eq!(
        tick(
            &mut world,
            entity,
            &nav,
            &ctx,
            None,
            &mut rng,
            Duration::from_millis(50)
        )
        .behavior,
        Behavior::Wander { radius: 2 }
    );
}

#[test]
fn finite_state_transitions_choose_highest_priority() {
    let (mut world, _, entity, nav) = setup(definition());
    let brain = world.get_mut::<NpcBrain>(entity).unwrap();
    for (priority, radius) in [(1, 1), (10, 3), (10, 4)] {
        brain
            .add_transition(BehaviorTransition {
                from: Behavior::Idle,
                to: Behavior::Wander { radius },
                condition: BehaviorCondition::Always,
                priority,
            })
            .unwrap();
    }
    let mut rng = WorldRng::new(1);
    let result = tick(
        &mut world,
        entity,
        &nav,
        &context(0),
        None,
        &mut rng,
        Duration::from_millis(50),
    );
    assert_eq!(result.behavior, Behavior::Wander { radius: 3 });
}
