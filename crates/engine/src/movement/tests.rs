use std::collections::BTreeMap;

use super::*;
use crate::{InputConfig, InputContext, KeyCode};

fn spawn(config: MovementConfig) -> (World, Entity) {
    let mut world = World::new();
    let id = world.spawn_object(Transform2d::default()).unwrap();
    world.add_character(id, config).unwrap();
    (world, id)
}

fn step(world: &mut World, id: Entity, input: MovementInput, delta: Duration) {
    world.fixed_update_character(id, input, delta).unwrap();
}

fn player(world: &World, id: Entity) -> &Character {
    world.get::<Character>(id).unwrap()
}

fn controls(direction: Vec2, pressed: Vec2, running: bool) -> MovementInput {
    MovementInput::new(direction, pressed, running).unwrap()
}

fn near(actual: Vec2, expected: Vec2) {
    assert!(
        actual.abs_diff_eq(expected, 0.0001),
        "{actual:?} != {expected:?}"
    );
}

fn game_input() -> Input {
    let actions = BTreeMap::from([
        ("up".into(), vec![KeyCode::KeyW]),
        ("down".into(), vec![KeyCode::KeyS]),
        ("left".into(), vec![KeyCode::KeyA]),
        ("right".into(), vec![KeyCode::KeyD]),
        ("run".into(), vec![KeyCode::ShiftLeft]),
    ]);
    let config = InputConfig {
        contexts: BTreeMap::from([(
            "game".into(),
            InputContext {
                actions,
                ..InputContext::default()
            },
        )]),
        active_contexts: vec!["game".into()],
    };
    Input::new(config).unwrap()
}

#[test]
fn named_actions_read_held_pressed_and_running_in_fixed_updates() {
    let mut input = game_input();
    input.set_focused(true);
    input.key_event(KeyCode::KeyW, true, false);
    input.key_event(KeyCode::KeyD, true, false);
    input.key_event(KeyCode::ShiftLeft, true, false);
    input.begin_fixed(true);
    let movement = MovementInput::from_actions(&input, "game").unwrap();
    assert_eq!(movement.direction, Vec2::ONE);
    assert_eq!(movement.pressed, Vec2::ONE);
    assert!(movement.running);
    input.end_fixed();
    input.key_event(KeyCode::KeyA, true, false);
    input.begin_fixed(true);
    assert_eq!(
        MovementInput::from_actions(&input, "game")
            .unwrap()
            .direction,
        Vec2::Y
    );
    assert!(MovementInput::from_actions(&input, "missing").is_err());
}

#[test]
fn continuous_movement_normalizes_accelerates_and_runs() {
    let (mut world, id) = spawn(MovementConfig {
        walk_speed: 10.0,
        run_speed: 20.0,
        acceleration: 10.0,
    });
    step(
        &mut world,
        id,
        controls(Vec2::ONE, Vec2::ZERO, false),
        Duration::from_secs(1),
    );
    let p = player(&world, id);
    assert!((p.velocity().length() - 10.0).abs() < 0.0001);
    near(p.position(), Vec2::splat(10.0 / 2.0_f32.sqrt()));
    assert_eq!(p.facing(), Direction::UpRight);
    assert_eq!(p.state(), MovementState::Walking);
    near(p.interpolated_position(0.5).unwrap(), p.position() * 0.5);
    // The transform component holds the same position the character reports.
    near(world.get::<Transform2d>(id).unwrap().position, p.position());
    step(
        &mut world,
        id,
        controls(Vec2::ONE, Vec2::ZERO, true),
        Duration::from_secs(1),
    );
    let p = player(&world, id);
    assert!((p.velocity().length() - 20.0).abs() < 0.0001);
    assert_eq!(p.state(), MovementState::Running);
    let before_release = p.position();
    step(
        &mut world,
        id,
        controls(Vec2::ZERO, Vec2::ZERO, false),
        Duration::from_millis(16),
    );
    let p = player(&world, id);
    near(p.velocity(), Vec2::ZERO);
    near(p.position(), before_release);
    near(p.interpolated_position(0.5).unwrap(), before_release);
    assert_eq!(p.state(), MovementState::Idle);
    assert_eq!(p.facing(), Direction::UpRight);
    assert!(p.interpolated_position(1.1).is_err());
}

#[test]
fn continuous_movement_starts_turning_on_the_next_fixed_step() {
    let (mut world, id) = spawn(MovementConfig::default());
    let delta = Duration::from_millis(16);
    step(&mut world, id, controls(Vec2::X, Vec2::X, false), delta);
    let before_turn = player(&world, id).position();
    step(&mut world, id, controls(Vec2::Y, Vec2::Y, false), delta);
    assert!(player(&world, id).position().y > before_turn.y);
    assert_eq!(player(&world, id).facing(), Direction::Up);
}

#[test]
fn released_taps_do_not_move_a_character() {
    let mut input = game_input();
    let (mut world, id) = spawn(MovementConfig {
        walk_speed: 10.0,
        run_speed: 10.0,
        acceleration: 100.0,
    });
    let delta = Duration::from_millis(100);
    input.set_focused(true);
    input.key_event(KeyCode::KeyD, true, false);
    input.begin_frame(false);
    input.key_event(KeyCode::KeyD, false, false);
    input.begin_frame(false);
    input.begin_fixed(true);
    let movement = MovementInput::from_actions(&input, "game").unwrap();
    assert_eq!(movement.direction(), Vec2::ZERO);
    assert_eq!(movement.pressed(), Vec2::X);
    step(&mut world, id, movement, delta);
    near(player(&world, id).position(), Vec2::ZERO);
    input.end_fixed();
    input.begin_fixed(false);
    step(
        &mut world,
        id,
        MovementInput::from_actions(&input, "game").unwrap(),
        delta,
    );
    near(player(&world, id).position(), Vec2::ZERO);
    input.end_fixed();

    input.key_event(KeyCode::KeyW, true, false);
    input.key_event(KeyCode::KeyD, true, false);
    input.key_event(KeyCode::KeyD, false, false);
    input.begin_fixed(true);
    step(
        &mut world,
        id,
        MovementInput::from_actions(&input, "game").unwrap(),
        delta,
    );
    near(player(&world, id).position(), Vec2::Y);
    input.end_fixed();
}

#[test]
fn released_or_reversed_axis_stops_without_drifting() {
    let (mut world, id) = spawn(MovementConfig::default());
    let delta = Duration::from_millis(16);
    for _ in 0..10 {
        step(
            &mut world,
            id,
            controls(Vec2::ONE, Vec2::ZERO, false),
            delta,
        );
    }
    let before = player(&world, id).position();
    step(&mut world, id, controls(Vec2::Y, Vec2::ZERO, false), delta);
    let p = player(&world, id);
    assert_eq!(p.position().x, before.x);
    assert!(p.position().y > before.y);
    assert_eq!(p.velocity().x, 0.0);

    step(&mut world, id, controls(Vec2::X, Vec2::ZERO, false), delta);
    let before = player(&world, id).position();
    step(&mut world, id, controls(-Vec2::X, Vec2::ZERO, false), delta);
    let p = player(&world, id);
    assert!(p.position().x < before.x);
    assert_eq!(p.position().y, before.y);
}

#[test]
fn continuous_movement_keeps_opposite_held_actions_cancelled() {
    let mut input = game_input();
    input.set_focused(true);
    input.key_event(KeyCode::KeyW, true, false);
    input.begin_fixed(true);
    input.end_fixed();
    input.key_event(KeyCode::KeyS, true, false);
    input.begin_fixed(true);
    let movement = MovementInput::from_actions(&input, "game").unwrap();
    let (mut world, id) = spawn(MovementConfig::default());
    step(&mut world, id, movement, Duration::from_millis(100));
    near(player(&world, id).position(), Vec2::ZERO);
}

#[test]
fn character_errors_cover_parenting_stale_handles_and_outside_edits() {
    let (mut world, id) = spawn(MovementConfig::default());
    let input = controls(Vec2::X, Vec2::ZERO, false);
    let delta = Duration::from_millis(16);

    // Moving the transform without the controller is detected.
    world
        .set_transform(
            id,
            Transform2d {
                position: Vec2::splat(5.0),
                ..Transform2d::default()
            },
        )
        .unwrap();
    assert!(matches!(
        world.fixed_update_character(id, input, delta),
        Err(MovementError::OutOfSync)
    ));

    let parent = world.spawn_object(Transform2d::default()).unwrap();
    let child = world.spawn_object(Transform2d::default()).unwrap();
    world.set_parent(child, Some(parent)).unwrap();
    assert!(matches!(
        world.add_character(child, MovementConfig::default()),
        Err(MovementError::Parented)
    ));

    // Without a Character component there is nothing to update.
    assert!(matches!(
        world.fixed_update_character(parent, input, delta),
        Err(MovementError::MissingComponent(_))
    ));
    // Tile movement needs a collider.
    world.destroy(parent).unwrap();
    assert!(matches!(
        world.fixed_update_character(parent, input, delta),
        Err(MovementError::Ecs(EcsError::InvalidEntity(_)))
    ));
}
