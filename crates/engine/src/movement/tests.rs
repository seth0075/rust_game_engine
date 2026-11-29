use std::collections::BTreeMap;

use super::*;
use crate::{GameObject, InputConfig, InputContext, KeyCode};

fn object(world: &mut ObjectWorld) -> ObjectId {
    world.create(GameObject::new()).unwrap()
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
    let mut world = ObjectWorld::new();
    let id = object(&mut world);
    let config = MovementConfig {
        walk_speed: 10.0,
        run_speed: 20.0,
        acceleration: 10.0,
    };
    let mut player = Character::new(&world, id, config).unwrap();
    player
        .fixed_update(
            &mut world,
            controls(Vec2::ONE, Vec2::ZERO, false),
            Duration::from_secs(1),
        )
        .unwrap();
    assert!((player.velocity().length() - 10.0).abs() < 0.0001);
    near(player.position(), Vec2::splat(10.0 / 2.0_f32.sqrt()));
    assert_eq!(player.facing(), Direction::UpRight);
    assert_eq!(player.state(), MovementState::Walking);
    near(
        player.interpolated_position(0.5).unwrap(),
        player.position() * 0.5,
    );
    player
        .fixed_update(
            &mut world,
            controls(Vec2::ONE, Vec2::ZERO, true),
            Duration::from_secs(1),
        )
        .unwrap();
    assert!((player.velocity().length() - 20.0).abs() < 0.0001);
    assert_eq!(player.state(), MovementState::Running);
    let before_release = player.position();
    player
        .fixed_update(
            &mut world,
            controls(Vec2::ZERO, Vec2::ZERO, false),
            Duration::from_millis(16),
        )
        .unwrap();
    near(player.velocity(), Vec2::ZERO);
    near(player.position(), before_release);
    near(player.interpolated_position(0.5).unwrap(), before_release);
    assert_eq!(player.state(), MovementState::Idle);
    assert_eq!(player.facing(), Direction::UpRight);
    assert!(player.interpolated_position(1.1).is_err());
}

#[test]
fn continuous_movement_starts_turning_on_the_next_fixed_step() {
    let mut world = ObjectWorld::new();
    let id = object(&mut world);
    let mut player = Character::new(&world, id, MovementConfig::default()).unwrap();
    let step = Duration::from_millis(16);
    player
        .fixed_update(&mut world, controls(Vec2::X, Vec2::X, false), step)
        .unwrap();
    let before_turn = player.position();
    player
        .fixed_update(&mut world, controls(Vec2::Y, Vec2::Y, false), step)
        .unwrap();
    assert!(player.position().y > before_turn.y);
    assert_eq!(player.facing(), Direction::Up);
}

#[test]
fn released_taps_do_not_move_a_character() {
    let mut input = game_input();
    let mut world = ObjectWorld::new();
    let id = object(&mut world);
    let mut player = Character::new(
        &world,
        id,
        MovementConfig {
            walk_speed: 10.0,
            run_speed: 10.0,
            acceleration: 100.0,
        },
    )
    .unwrap();
    let step = Duration::from_millis(100);
    input.set_focused(true);
    input.key_event(KeyCode::KeyD, true, false);
    input.begin_frame(false);
    input.key_event(KeyCode::KeyD, false, false);
    input.begin_frame(false);
    input.begin_fixed(true);
    let movement = MovementInput::from_actions(&input, "game").unwrap();
    assert_eq!(movement.direction(), Vec2::ZERO);
    assert_eq!(movement.pressed(), Vec2::X);
    player.fixed_update(&mut world, movement, step).unwrap();
    near(player.position(), Vec2::ZERO);
    input.end_fixed();
    input.begin_fixed(false);
    player
        .fixed_update(
            &mut world,
            MovementInput::from_actions(&input, "game").unwrap(),
            step,
        )
        .unwrap();
    near(player.position(), Vec2::ZERO);
    input.end_fixed();

    input.key_event(KeyCode::KeyW, true, false);
    input.key_event(KeyCode::KeyD, true, false);
    input.key_event(KeyCode::KeyD, false, false);
    input.begin_fixed(true);
    player
        .fixed_update(
            &mut world,
            MovementInput::from_actions(&input, "game").unwrap(),
            step,
        )
        .unwrap();
    near(player.position(), Vec2::Y);
    input.end_fixed();
}

#[test]
fn released_or_reversed_axis_stops_without_drifting() {
    let mut world = ObjectWorld::new();
    let id = object(&mut world);
    let mut player = Character::new(&world, id, MovementConfig::default()).unwrap();
    let step = Duration::from_millis(16);
    for _ in 0..10 {
        player
            .fixed_update(&mut world, controls(Vec2::ONE, Vec2::ZERO, false), step)
            .unwrap();
    }
    let before = player.position();
    player
        .fixed_update(&mut world, controls(Vec2::Y, Vec2::ZERO, false), step)
        .unwrap();
    assert_eq!(player.position().x, before.x);
    assert!(player.position().y > before.y);
    assert_eq!(player.velocity().x, 0.0);

    player
        .fixed_update(&mut world, controls(Vec2::X, Vec2::ZERO, false), step)
        .unwrap();
    let before = player.position();
    player
        .fixed_update(&mut world, controls(-Vec2::X, Vec2::ZERO, false), step)
        .unwrap();
    assert!(player.position().x < before.x);
    assert_eq!(player.position().y, before.y);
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
    let mut world = ObjectWorld::new();
    let id = object(&mut world);
    let mut player = Character::new(&world, id, MovementConfig::default()).unwrap();
    player
        .fixed_update(&mut world, movement, Duration::from_millis(100))
        .unwrap();
    near(player.position(), Vec2::ZERO);
}
