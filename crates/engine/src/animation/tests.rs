use super::*;
use crate::{Direction, MovementState, RenderLayer, Sprite, Texture, Transform2d, World};
use crate::{TextureRegion, sprite::TextureData};
use std::sync::Arc;
use std::time::Duration;

fn texture() -> Texture {
    Texture {
        data: Arc::new(TextureData {
            size: [64, 64],
            pixels: vec![255; 64 * 64 * 4],
        }),
    }
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn region(column: u32, row: u32) -> TextureRegion {
    TextureRegion {
        x: column * 8,
        y: row * 8,
        width: 8,
        height: 8,
    }
}

// A clip of `count` 100 ms frames taken from one row of the texture.
fn clip(count: u32, row: u32, looping: bool) -> AnimationClip {
    let frames = (0..count)
        .map(|column| AnimationFrame::new(region(column, row), ms(100)))
        .collect();
    AnimationClip::new(frames, looping).unwrap()
}

fn arc(clip: AnimationClip) -> Arc<AnimationClip> {
    Arc::new(clip)
}

#[test]
fn clips_reject_empty_and_zero_duration_frames() {
    assert!(matches!(
        AnimationClip::new(Vec::new(), true),
        Err(AnimationError::EmptyClip)
    ));
    let frame = AnimationFrame::new(region(0, 0), Duration::ZERO);
    assert!(matches!(
        AnimationClip::new(vec![frame], true),
        Err(AnimationError::InvalidDuration)
    ));
}

#[test]
fn looping_clips_advance_and_wrap() {
    let mut animator = Animator::new(arc(clip(3, 0, true)));
    assert!(animator.update(ms(250)).is_empty());
    assert_eq!(animator.frame_index(), 2);
    assert_eq!(animator.update(ms(100)), vec![AnimationEvent::Looped]);
    assert_eq!(animator.frame_index(), 0);
    assert!(!animator.finished());
    // A huge delta must neither hang nor leave the animator out of range.
    animator.update(Duration::from_secs(1_000_000));
    assert!(animator.frame_index() < 3);
}

#[test]
fn non_looping_clips_finish_once_and_hold_the_last_frame() {
    let mut animator = Animator::new(arc(clip(2, 0, false)));
    assert_eq!(animator.update(ms(500)), vec![AnimationEvent::Finished]);
    assert!(animator.finished());
    assert_eq!(animator.frame_index(), 1);
    assert!(animator.update(ms(500)).is_empty());
    assert_eq!(animator.normalized_time(), 1.0);
    animator.restart();
    assert!(!animator.finished());
    assert_eq!(animator.frame_index(), 0);
}

#[test]
fn frame_events_fire_when_a_frame_begins() {
    let mut first = AnimationFrame::new(region(0, 0), ms(100));
    first.events.push("start".to_owned());
    let mut second = AnimationFrame::new(region(1, 0), ms(100));
    second.events.push("step".to_owned());
    let mut animator = Animator::new(arc(AnimationClip::new(vec![first, second], false).unwrap()));
    let event = |frame, name: &str| AnimationEvent::Frame {
        frame,
        name: name.to_owned(),
    };
    assert_eq!(animator.update(ms(10)), vec![event(0, "start")]);
    assert_eq!(animator.update(ms(100)), vec![event(1, "step")]);
    assert_eq!(animator.update(ms(100)), vec![AnimationEvent::Finished]);
}

#[test]
fn playback_speed_scales_time_and_rejects_invalid_values() {
    let mut animator = Animator::new(arc(clip(4, 0, true)));
    animator.set_speed(2.0).unwrap();
    animator.update(ms(100));
    assert_eq!(animator.frame_index(), 2);
    animator.set_speed(0.0).unwrap();
    animator.update(ms(1000));
    assert_eq!(animator.frame_index(), 2);
    assert!(animator.set_speed(-1.0).is_err());
    assert!(animator.set_speed(f32::NAN).is_err());
}

#[test]
fn changing_clip_can_preserve_progress() {
    let mut animator = Animator::new(arc(clip(4, 0, true)));
    animator.update(ms(200));
    animator.set_clip(arc(clip(2, 1, true)), true);
    assert_eq!(animator.frame_index(), 1);
    animator.set_clip(arc(clip(4, 0, true)), false);
    assert_eq!(animator.frame_index(), 0);
}

fn character_set() -> Arc<AnimationSet> {
    let mut set = AnimationSet::new(texture());
    set.add_state(
        "idle",
        AnimationState::new(0)
            .with_clip(Direction::Down, clip(1, 0, true))
            .with_clip(Direction::Left, clip(1, 1, true)),
    )
    .unwrap();
    set.add_state(
        "walk",
        AnimationState::new(1)
            .with_clip(Direction::Down, clip(4, 2, true))
            .with_clip(Direction::Left, clip(4, 3, true))
            .with_clip(Direction::Up, clip(4, 4, true)),
    )
    .unwrap();
    set.add_state(
        "wave",
        AnimationState::new(5)
            .with_clip(Direction::Down, clip(2, 5, false))
            .with_next("idle"),
    )
    .unwrap();
    Arc::new(set)
}

#[test]
fn directions_fall_back_to_mirrors_and_cardinals() {
    let set = character_set();
    let walk = set.state("walk").unwrap();
    let rows = |direction| {
        let (clip, flip) = walk.resolve(direction).unwrap();
        (clip.frames()[0].region.y / 8, flip)
    };
    assert_eq!(rows(Direction::Left), (3, false));
    // No Right clip exists, so the Left clip is mirrored.
    assert_eq!(rows(Direction::Right), (3, true));
    assert_eq!(rows(Direction::UpRight), (3, true));
    assert_eq!(rows(Direction::UpLeft), (3, false));
    assert_eq!(rows(Direction::Up), (4, false));
    // Idle has no Up clip at all, so any clip is used.
    assert!(set.state("idle").unwrap().resolve(Direction::Up).is_some());
}

#[test]
fn sets_validate_states() {
    let mut set = AnimationSet::new(texture());
    assert!(matches!(
        set.add_state("empty", AnimationState::new(0)),
        Err(AnimationError::EmptyState(_))
    ));
    let outside = AnimationFrame::new(region(20, 0), ms(100));
    let bad = AnimationState::new(0).with_clip(
        Direction::Down,
        AnimationClip::new(vec![outside], true).unwrap(),
    );
    assert!(matches!(
        set.add_state("bad", bad),
        Err(AnimationError::Sprite(_))
    ));
    set.add_state(
        "a",
        AnimationState::new(0)
            .with_clip(Direction::Down, clip(1, 0, true))
            .with_next("missing"),
    )
    .unwrap();
    assert!(matches!(
        set.validate(),
        Err(AnimationError::UnknownNext { .. })
    ));
}

#[test]
fn movement_selects_states_and_keeps_facing_while_idle() {
    let mut controller =
        AnimationController::new(character_set(), "idle", Direction::Down).unwrap();
    assert!(
        controller
            .play_movement(MovementState::Walking, Direction::Left)
            .unwrap()
    );
    assert_eq!(controller.state(), "walk");
    assert_eq!(controller.direction(), Direction::Left);
    // There is no "run" state, so running walks.
    assert!(
        !controller
            .play_movement(MovementState::Running, Direction::Left)
            .unwrap()
    );
    controller
        .play_movement(MovementState::Idle, Direction::Left)
        .unwrap();
    assert_eq!(controller.state(), "idle");
    assert_eq!(controller.direction(), Direction::Left);
    assert!(!controller.flip_x());
}

#[test]
fn turning_while_walking_keeps_the_cycle_position() {
    let mut controller =
        AnimationController::new(character_set(), "walk", Direction::Down).unwrap();
    controller.update(ms(250)).unwrap();
    let frame = controller.animator().frame_index();
    controller.play("walk", Direction::Left).unwrap();
    assert_eq!(controller.animator().frame_index(), frame);
    assert_eq!(controller.region().y, 24);
}

#[test]
fn higher_priority_states_finish_before_lower_ones_start() {
    let mut controller =
        AnimationController::new(character_set(), "idle", Direction::Down).unwrap();
    assert!(controller.play("wave", Direction::Down).unwrap());
    assert!(!controller.play("walk", Direction::Down).unwrap());
    assert_eq!(controller.state(), "wave");

    // Finishing the wave hands over to its `next` state, even though it has lower priority.
    controller.update(ms(500)).unwrap();
    assert_eq!(controller.state(), "idle");
    assert!(controller.play("walk", Direction::Down).unwrap());

    controller.play("wave", Direction::Down).unwrap();
    assert!(controller.force("walk", Direction::Down).unwrap());
    assert_eq!(controller.state(), "walk");
    assert!(matches!(
        controller.play("nope", Direction::Down),
        Err(AnimationError::UnknownState(_))
    ));
}

#[test]
fn controller_speed_combines_with_state_speed() {
    let mut set = AnimationSet::new(texture());
    let mut state = AnimationState::new(0).with_clip(Direction::Down, clip(4, 0, true));
    state.speed = 2.0;
    set.add_state("walk", state).unwrap();
    let mut controller = AnimationController::new(Arc::new(set), "walk", Direction::Down).unwrap();
    controller.set_speed(0.5).unwrap();
    assert_eq!(controller.animator().speed(), 1.0);
    assert!(controller.set_speed(-1.0).is_err());
}

#[test]
fn controller_applies_frames_to_sprites() {
    let mut controller =
        AnimationController::new(character_set(), "walk", Direction::Right).unwrap();
    let mut sprite = Sprite::new(texture());
    controller.update(ms(100)).unwrap();
    controller.apply_to_sprite(&mut sprite);
    assert_eq!(sprite.region, region(1, 3));
    assert!(sprite.flip_x);
}

fn hat_set() -> Arc<AnimationSet> {
    // Two frames per walk cycle instead of four: layers may have different frame counts.
    let mut set = AnimationSet::new(texture());
    set.add_state(
        "idle",
        AnimationState::new(0).with_clip(Direction::Down, clip(1, 6, true)),
    )
    .unwrap();
    set.add_state(
        "walk",
        AnimationState::new(1).with_clip(Direction::Down, clip(2, 7, true)),
    )
    .unwrap();
    Arc::new(set)
}

#[test]
fn layers_stay_synchronized_with_the_base() {
    let base = AnimationController::new(character_set(), "walk", Direction::Down).unwrap();
    let mut composite = CompositeAnimator::new(base);
    composite
        .add_layer(SpriteLayer::new("hat", hat_set(), 0))
        .unwrap();
    assert!(matches!(
        composite.add_layer(SpriteLayer::new("hat", hat_set(), 0)),
        Err(AnimationError::DuplicateLayer(_))
    ));

    composite.update(ms(250)).unwrap(); // base frame 2 of 4 => half-way through
    let frame = composite.layer_frame("hat").unwrap().unwrap();
    assert_eq!(frame.region, region(1, 7));

    composite.set_layer_enabled("hat", false).unwrap();
    assert!(composite.layer_frame("hat").unwrap().is_none());
    assert!(matches!(
        composite.layer_frame("cape"),
        Err(AnimationError::UnknownLayer(_))
    ));
}

#[test]
fn layer_objects_follow_the_animation() {
    let base = AnimationController::new(character_set(), "walk", Direction::Down).unwrap();
    let mut composite = CompositeAnimator::new(base);
    composite
        .add_layer(SpriteLayer::new("hat", hat_set(), 3))
        .unwrap();
    let mut world = World::new();
    let parent = world.spawn_object(Transform2d::default()).unwrap();
    world.set_sprite(parent, Sprite::new(texture())).unwrap();
    world.insert(parent, composite).unwrap();
    let ids = world
        .spawn_animation_layers(parent, &Sprite::new(texture()))
        .unwrap();
    assert_eq!(world.parent(ids[0]), Some(parent));
    assert_eq!(world.get::<RenderLayer>(ids[0]).unwrap().0, 3);

    let events = world.update_animations(ms(250)).unwrap();
    assert!(events.iter().all(|(entity, _)| *entity == parent));
    assert_eq!(world.get::<Sprite>(ids[0]).unwrap().region, region(1, 7));
    assert!(world.world_visible(ids[0]).unwrap());
    // The base sprite on the owner is updated by the same system.
    assert_eq!(
        world.get::<Sprite>(parent).unwrap().region,
        world
            .get::<CompositeAnimator>(parent)
            .unwrap()
            .base()
            .animator()
            .region()
    );

    world
        .get_mut::<CompositeAnimator>(parent)
        .unwrap()
        .set_layer_enabled("hat", false)
        .unwrap();
    world.update_animations(ms(0)).unwrap();
    assert!(!world.world_visible(ids[0]).unwrap());

    // Adding a layer without spawning an entity for it is reported.
    world
        .get_mut::<CompositeAnimator>(parent)
        .unwrap()
        .add_layer(SpriteLayer::new("cape", hat_set(), 2))
        .unwrap();
    assert!(matches!(
        world.update_animations(ms(0)),
        Err(AnimationError::LayerObjectMismatch { .. })
    ));
}

#[test]
fn controller_only_entities_are_animated_and_stale_owners_are_rejected() {
    let mut world = World::new();
    let entity = world.spawn_object(Transform2d::default()).unwrap();
    world.set_sprite(entity, Sprite::new(texture())).unwrap();
    world
        .insert(
            entity,
            AnimationController::new(character_set(), "walk", Direction::Down).unwrap(),
        )
        .unwrap();
    world.update_animations(ms(250)).unwrap();
    assert_ne!(world.get::<Sprite>(entity).unwrap().region, region(0, 0));

    world.destroy(entity).unwrap();
    assert!(matches!(
        world.spawn_animation_layers(entity, &Sprite::new(texture())),
        Err(AnimationError::MissingAnimator(_))
    ));
}

fn write_sheet(dir: &std::path::Path) {
    image::RgbaImage::new(32, 16)
        .save(dir.join("sheet.png"))
        .unwrap();
}

#[test]
fn loads_animation_sets_from_files() {
    let dir = tempfile::tempdir().unwrap();
    write_sheet(dir.path());
    let path = dir.path().join("anim.toml");
    std::fs::write(
        &path,
        r#"
image = "sheet.png"
frame_size = [8, 8]

[states.walk]
priority = 1
frame_duration = 0.2

[states.walk.directions]
down = [[0, 0], { cell = [1, 0], duration = 0.5, events = ["footstep"] }]
up_left = [[2, 1]]

[states.wave]
looping = false
next = "walk"
speed = 2.0

[states.wave.directions]
down = [[3, 1]]
"#,
    )
    .unwrap();
    let set = AnimationSet::load(&path).unwrap();
    assert_eq!(set.state_names().collect::<Vec<_>>(), ["walk", "wave"]);
    let walk = set.state("walk").unwrap();
    assert_eq!(walk.priority, 1);
    let (down, _) = walk.resolve(Direction::Down).unwrap();
    let close = |a: Duration, b: Duration| a.abs_diff(b) < Duration::from_micros(10);
    assert!(close(down.frames()[0].duration, ms(200)));
    assert!(close(down.frames()[1].duration, ms(500)));
    assert_eq!(down.frames()[1].events, ["footstep"]);
    assert_eq!(down.frames()[1].region, region(1, 0));
    let wave = set.state("wave").unwrap();
    assert!(!wave.resolve(Direction::Down).unwrap().0.looping());
    assert_eq!(wave.speed, 2.0);
    assert_eq!(wave.next.as_deref(), Some("walk"));
}

#[test]
fn rejects_bad_animation_files() {
    let dir = tempfile::tempdir().unwrap();
    write_sheet(dir.path());
    let path = dir.path().join("anim.toml");
    let header = "image = \"sheet.png\"\nframe_size = [8, 8]\n";
    let cases = [
        // Cell outside the 32x16 image.
        "[states.a.directions]\ndown = [[9, 9]]",
        // Unknown next state.
        "[states.a]\nnext = \"zzz\"\n[states.a.directions]\ndown = [[0, 0]]",
        // Empty frame list.
        "[states.a.directions]\ndown = []",
        // Negative duration.
        "[states.a]\nframe_duration = -1.0\n[states.a.directions]\ndown = [[0, 0]]",
        // Unknown field and unknown direction.
        "[states.a]\nbogus = 1\n[states.a.directions]\ndown = [[0, 0]]",
        "[states.a.directions]\nsideways = [[0, 0]]",
    ];
    for body in cases {
        std::fs::write(&path, format!("{header}{body}")).unwrap();
        assert!(AnimationSet::load(&path).is_err(), "accepted: {body}");
    }
    assert!(matches!(
        AnimationSet::load(dir.path().join("missing.toml")),
        Err(AnimationError::Read { .. })
    ));
}
