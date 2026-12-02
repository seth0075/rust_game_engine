use std::time::Instant;

use super::*;
use crate::{
    Application, Component, Grid, GridCoord, RenderScene, Schedule, SystemConfig, Time, Vec2, World,
};

#[test]
fn debug_hook_can_step_a_paused_clock_during_render() {
    let mut builder = crate::EngineBuilder::new(crate::EngineConfig::default());
    builder.add_debug_hook(|world, time, _| {
        let mut console = Console::new();
        console.register_engine_commands()?;
        world.lend_resource(time, |world| console.execute(world, "step"))?;
        Ok(())
    });
    let mut game = builder.build();
    let start = Instant::now();
    let mut time = Time::new(start);
    time.set_paused(true);
    let mut input = crate::Input::new(crate::InputConfig::default()).unwrap();
    game.render_scene(&mut time, &mut input, 0.0, &mut RenderScene::default())
        .unwrap();
    time.begin_frame(
        start + std::time::Duration::from_millis(16),
        std::time::Duration::from_millis(16),
    )
    .unwrap();
    assert_eq!(time.delta(), crate::FIXED_DELTA);
    assert!(time.is_paused());
}

#[test]
fn console_parses_quotes_and_reports_errors_with_history() {
    let mut console = Console::new();
    console
        .register("echo", |_, args| Ok(args.join("|")))
        .unwrap();
    let mut world = World::new();
    assert_eq!(
        console
            .execute(&mut world, r#"echo "two words" '' a\ b"#)
            .unwrap(),
        "two words||a b"
    );
    assert!(console.execute(&mut world, "echo 'unfinished").is_err());
    assert!(console.execute(&mut world, "missing").is_err());
    assert_eq!(console.history().len(), 3);
    assert_eq!(console.output().len(), 3);
    assert_eq!(console.autocomplete("ec"), ["echo"]);
}

#[test]
fn inspector_handles_stale_entities_and_borrowed_resources() {
    #[derive(Debug)]
    struct Health(i32);
    impl Component for Health {}
    let mut world = World::new();
    let entity = world.spawn().unwrap();
    world.insert(entity, Health(4)).unwrap();
    world.insert_resource(3_u32);
    let mut inspector = Inspector::new();
    inspector.register_component::<Health>("health").unwrap();
    inspector
        .register_editor("health", |world, entity, input| {
            let value = input
                .parse::<i32>()
                .map_err(|e| InspectorError::Invalid(e.to_string()))?;
            world
                .get_mut::<Health>(entity)
                .ok_or_else(|| InspectorError::Invalid("missing health".into()))?
                .0 = value;
            Ok(())
        })
        .unwrap();
    inspector.register_resource::<u32>("count").unwrap();
    inspector.select(&world, Some(entity)).unwrap();
    inspector.edit(&mut world, entity, "health", "9").unwrap();
    assert_eq!(world.get::<Health>(entity).unwrap().0, 9);
    assert!(
        inspector
            .component(&world, entity, "health")
            .unwrap()
            .contains('9')
    );
    assert_eq!(world.registry().names_for(entity).len(), 1);
    assert_eq!(world.registry().counts()[0].1, 1);
    let borrowed = world.resource_mut::<u32>().unwrap();
    assert!(inspector.resource(&world, "count").is_err());
    drop(borrowed);
    world.despawn(entity).unwrap();
    assert_eq!(inspector.selected(&world), None);
    assert!(inspector.component(&world, entity, "health").is_err());
}

#[test]
fn debug_shapes_and_profiling_are_opt_in() {
    let mut scene = RenderScene::default();
    let draw = DebugDraw::default();
    let grid = Grid::new(GridCoord::new(0, 0), 2, 2, Vec2::ONE).unwrap();
    draw.tiles(
        &mut scene,
        &grid,
        GridCoord::new(0, 0),
        GridCoord::new(1, 1),
        [1.0; 4],
    )
    .unwrap();
    draw.circle(&mut scene, Vec2::ZERO, 10.0, [1.0; 4]).unwrap();
    assert_ne!(scene, RenderScene::default());
    assert!(draw.circle(&mut scene, Vec2::ZERO, -1.0, [1.0; 4]).is_err());
    let mut schedule = Schedule::new();
    schedule
        .add_system(SystemConfig::new("one", |_: &mut World| Ok(())))
        .unwrap();
    let mut world = World::new();
    schedule.run(&mut world).unwrap();
    assert!(schedule.timings().is_empty());
    schedule.set_profiling(true);
    schedule.run(&mut world).unwrap();
    assert_eq!(schedule.timings()[0].name, "one");
    let time = Time::new(Instant::now());
    let metrics = DebugMetrics::sample(&world, &time, None, None, None, schedule.timings());
    assert_eq!(metrics.entities, 0);
}

#[test]
fn engine_commands_teleport_characters_without_desynchronizing_movement() {
    let mut world = World::new();
    let mut console = Console::new();
    console.register_engine_commands().unwrap();
    let spawned = console.execute(&mut world, "spawn 1 2").unwrap();
    let entity = world.entities().next().unwrap();
    world
        .add_character(entity, crate::MovementConfig::default())
        .unwrap();
    console
        .execute(
            &mut world,
            &format!("teleport {}:{} 10 -3", entity.index(), entity.generation()),
        )
        .unwrap();
    assert_eq!(
        world.get::<crate::Character>(entity).unwrap().position(),
        Vec2::new(10.0, -3.0)
    );
    assert_eq!(
        world
            .get::<crate::Character>(entity)
            .unwrap()
            .interpolated_position(0.5)
            .unwrap(),
        Vec2::new(10.0, -3.0)
    );
    world
        .fixed_update_character(
            entity,
            crate::MovementInput::new(Vec2::ZERO, Vec2::ZERO, false).unwrap(),
            std::time::Duration::from_millis(16),
        )
        .unwrap();
    assert!(spawned.contains("spawned"));
    world.despawn(entity).unwrap();
    assert!(
        console
            .execute(
                &mut world,
                &format!("teleport {}:{} 0 0", entity.index(), entity.generation())
            )
            .is_err()
    );
}
