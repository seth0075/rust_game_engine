use std::time::Duration;

use rust_game_engine::{Direction, Entity, EventCursor, Sprite, Texture, Transform2d, Vec2, World};

use super::execution::{Cooldown, step};
use super::targeting::update_targets;
use super::*;
use crate::inventory::{Hotbar, Inventory, with_inventory, with_registry};
use crate::items::{ItemRegistry, install_for_tests};

const SAMPLE: &str = r#"
[[items]]
id = "tool.hoe"
name = "Hoe"
category = "tool"
tags = ["dig"]
max_stack = 1

[[items]]
id = "food.apple"
name = "Apple"
category = "food"
max_stack = 10
"#;

// A world with the events registered, a player at tile (0, 0) facing right
// and some helpers to read events back.
struct Rig {
    world: World,
    player: Entity,
    events: EventCursor<InteractionEvent>,
}

impl Rig {
    fn new() -> Self {
        let mut world = World::new();
        let mut registry = ItemRegistry::new();
        registry.load_toml_str(SAMPLE, "sample").unwrap();
        install_for_tests(&mut world, registry);
        world.insert_resource(InteractionConfig::default());
        world.insert_resource(InteractionCursor::default());
        world.insert_resource(SightBlockers::new());
        world.register_event::<InteractionRequest>();
        world.register_event::<InteractionCancel>();
        world.register_event::<InteractionEvent>();
        world.register_event::<InteractionAnimation>();
        world.register_event::<InteractionSound>();
        let player = at(&mut world, Vec2::new(8.0, 8.0));
        let mut interactor = Interactor::new();
        interactor.facing = Direction::Right;
        world.insert(player, interactor).unwrap();
        world.insert(player, Inventory::new(3)).unwrap();
        world.insert(player, Hotbar::first(2)).unwrap();
        Self {
            world,
            player,
            events: EventCursor::new(),
        }
    }

    // Spawns an interactable box one tile to the right of the player.
    fn thing(&mut self, interactable: Interactable) -> Entity {
        self.thing_at(Vec2::new(24.0, 8.0), interactable)
    }

    fn thing_at(&mut self, position: Vec2, interactable: Interactable) -> Entity {
        let entity = at(&mut self.world, position);
        self.world.insert(entity, interactable).unwrap();
        entity
    }

    // Runs one step with the given requests and returns new events.
    fn run(&mut self, millis: u64, requests: &[InteractionRequest]) -> Vec<InteractionEvent> {
        self.run_with(millis, requests, &[])
    }

    fn run_with(
        &mut self,
        millis: u64,
        requests: &[InteractionRequest],
        cancels: &[InteractionCancel],
    ) -> Vec<InteractionEvent> {
        update_targets(&mut self.world).unwrap();
        step(
            &mut self.world,
            Duration::from_millis(millis),
            requests,
            cancels,
        )
        .unwrap();
        self.world
            .events::<InteractionEvent>()
            .unwrap()
            .read(&mut self.events)
            .cloned()
            .collect()
    }

    fn ask(&self) -> InteractionRequest {
        InteractionRequest {
            actor: self.player,
            target: None,
        }
    }

    fn hold(&mut self, item: &str) {
        let player = self.player;
        with_registry(&mut self.world, |world, registry| {
            let stack = registry.create_stack(item, 1).unwrap();
            with_inventory(
                world,
                crate::inventory::InventoryRef::backpack(player),
                |inv| inv.add(registry, stack),
            )
            .unwrap()
            .unwrap();
        })
        .unwrap();
    }
}

fn at(world: &mut World, position: Vec2) -> Entity {
    world
        .spawn_object(Transform2d {
            position,
            ..Transform2d::default()
        })
        .unwrap()
}

fn tile() -> Interactable {
    Interactable::new(Vec2::splat(16.0)).option(InteractionOption::new("poke", "Poke"))
}

fn kinds(events: &[InteractionEvent]) -> Vec<&InteractionEventKind> {
    events.iter().map(|event| &event.kind).collect()
}

#[test]
fn facing_tile_follows_the_direction() {
    let mut rig = Rig::new();
    for (direction, expected) in [
        (Direction::Right, (1, 0)),
        (Direction::Left, (-1, 0)),
        (Direction::Up, (0, 1)),
        (Direction::Down, (0, -1)),
    ] {
        rig.world.get_mut::<Interactor>(rig.player).unwrap().facing = direction;
        let tile = facing_tile(&rig.world, rig.player).unwrap();
        assert_eq!((tile.x, tile.y), expected);
    }
}

#[test]
fn facing_mode_targets_only_the_tile_in_front() {
    let mut rig = Rig::new();
    let front = rig.thing(tile());
    rig.thing_at(Vec2::new(-8.0, 8.0), tile());
    assert_eq!(find_target(&rig.world, rig.player).unwrap(), Some(front));
}

#[test]
fn cursor_mode_targets_what_is_under_the_cursor() {
    let mut rig = Rig::new();
    let far = rig.thing_at(Vec2::new(40.0, 8.0), tile());
    rig.world.get_mut::<Interactor>(rig.player).unwrap().mode = TargetMode::Cursor;
    assert_eq!(find_target(&rig.world, rig.player).unwrap(), None);
    rig.world
        .insert_resource(InteractionCursor(Some(Vec2::new(41.0, 9.0))));
    assert_eq!(find_target(&rig.world, rig.player).unwrap(), Some(far));
}

#[test]
fn priority_beats_distance() {
    let mut rig = Rig::new();
    rig.thing(tile());
    let important = rig.thing_at(Vec2::new(26.0, 8.0), tile().priority(5));
    assert_eq!(
        find_target(&rig.world, rig.player).unwrap(),
        Some(important)
    );
}

#[test]
fn nearer_target_wins_at_equal_priority() {
    let mut rig = Rig::new();
    let near = rig.thing(tile());
    rig.thing_at(Vec2::new(30.0, 8.0), tile());
    assert_eq!(find_target(&rig.world, rig.player).unwrap(), Some(near));
}

#[test]
fn instant_interaction_is_performed_at_once() {
    let mut rig = Rig::new();
    let target = rig.thing(tile());
    let events = rig.run(16, &[rig.ask()]);
    assert_eq!(kinds(&events), [&InteractionEventKind::Performed]);
    assert_eq!(events[0].target, Some(target));
    assert_eq!(events[0].action, "poke");
}

#[test]
fn out_of_range_is_denied() {
    let mut rig = Rig::new();
    let target = rig.thing(tile().range(1.0));
    let events = rig.run(16, &[rig.ask()]);
    assert!(matches!(
        kinds(&events)[..],
        [InteractionEventKind::Denied(Denied::OutOfRange { .. })]
    ));
    assert!(matches!(
        check_interaction(&rig.world, rig.player, target),
        Err(Denied::OutOfRange { .. })
    ));
}

#[test]
fn sight_blockers_deny_unless_ignored() {
    let mut rig = Rig::new();
    rig.world
        .resource_mut::<SightBlockers>()
        .unwrap()
        .add(|_, _| true);
    let target = rig.thing(tile());
    assert_eq!(
        check_interaction(&rig.world, rig.player, target),
        Err(Denied::NoLineOfSight)
    );
    let open = rig.thing_at(Vec2::new(24.0, 8.0), tile().ignore_line_of_sight());
    assert_eq!(check_interaction(&rig.world, rig.player, open), Ok(0));
}

#[test]
fn held_item_selects_the_context_option() {
    let mut rig = Rig::new();
    let target = rig.thing(
        Interactable::new(Vec2::splat(16.0))
            .option(
                InteractionOption::new("dig", "Dig")
                    .requires(Requirement::HeldItem("tool.hoe".into())),
            )
            .option(InteractionOption::new("look", "Look")),
    );
    assert_eq!(check_interaction(&rig.world, rig.player, target), Ok(1));
    rig.hold("tool.hoe");
    assert_eq!(check_interaction(&rig.world, rig.player, target), Ok(0));
}

#[test]
fn requirements_can_use_tags_and_categories() {
    let mut rig = Rig::new();
    let by_tag =
        rig.thing(Interactable::new(Vec2::splat(16.0)).option(
            InteractionOption::new("dig", "Dig").requires(Requirement::HeldTag("dig".into())),
        ));
    assert!(matches!(
        check_interaction(&rig.world, rig.player, by_tag),
        Err(Denied::Requirement(_))
    ));
    rig.hold("tool.hoe");
    assert_eq!(check_interaction(&rig.world, rig.player, by_tag), Ok(0));
}

#[test]
fn timed_interaction_completes_after_its_duration() {
    let mut rig = Rig::new();
    rig.thing(
        Interactable::new(Vec2::splat(16.0)).option(
            InteractionOption::new("open", "Open")
                .timed(Duration::from_millis(100))
                .animation("wave")
                .sound("creak"),
        ),
    );
    let started = rig.run(16, &[rig.ask()]);
    assert_eq!(kinds(&started), [&InteractionEventKind::Started]);
    assert!(interaction_progress(&rig.world, rig.player).is_some());
    // A second request while busy is refused.
    let busy = rig.run(16, &[rig.ask()]);
    assert_eq!(kinds(&busy), [&InteractionEventKind::Denied(Denied::Busy)]);
    let done = rig.run(100, &[]);
    assert_eq!(kinds(&done), [&InteractionEventKind::Performed]);
    assert_eq!(interaction_progress(&rig.world, rig.player), None);

    let animations: Vec<_> = rig
        .world
        .events::<InteractionAnimation>()
        .unwrap()
        .read(&mut EventCursor::new())
        .map(|event| event.name.clone())
        .collect();
    assert_eq!(animations, ["wave"]);
    let sounds: Vec<_> = rig
        .world
        .events::<InteractionSound>()
        .unwrap()
        .read(&mut EventCursor::new())
        .map(|event| event.name.clone())
        .collect();
    assert_eq!(sounds, ["creak"]);
}

fn timed() -> Interactable {
    Interactable::new(Vec2::splat(16.0))
        .option(InteractionOption::new("open", "Open").timed(Duration::from_millis(500)))
}

#[test]
fn cancelling_interrupts_a_timed_interaction() {
    let mut rig = Rig::new();
    rig.thing(timed());
    rig.run(16, &[rig.ask()]);
    let events = rig.run_with(16, &[], &[InteractionCancel { actor: rig.player }]);
    assert_eq!(
        kinds(&events),
        [&InteractionEventKind::Interrupted(
            InterruptReason::Cancelled
        )]
    );
    assert_eq!(interaction_progress(&rig.world, rig.player), None);
}

#[test]
fn walking_away_interrupts_but_not_uninterruptible_ones() {
    let mut rig = Rig::new();
    rig.thing(timed());
    rig.run(16, &[rig.ask()]);
    rig.world
        .set_transform(
            rig.player,
            Transform2d {
                position: Vec2::new(8.0, 12.0),
                ..Transform2d::default()
            },
        )
        .unwrap();
    let events = rig.run(16, &[]);
    assert_eq!(
        kinds(&events),
        [&InteractionEventKind::Interrupted(InterruptReason::Moved)]
    );

    let mut rig = Rig::new();
    rig.thing(
        Interactable::new(Vec2::splat(16.0)).option(
            InteractionOption::new("open", "Open")
                .timed(Duration::from_millis(500))
                .uninterruptible(),
        ),
    );
    rig.run(16, &[rig.ask()]);
    rig.run_with(16, &[], &[InteractionCancel { actor: rig.player }]);
    assert!(interaction_progress(&rig.world, rig.player).is_some());
}

#[test]
fn cooldown_blocks_reuse_until_it_expires() {
    let mut rig = Rig::new();
    let target = rig.thing(tile().cooldown(Duration::from_millis(200)));
    rig.run(16, &[rig.ask()]);
    assert!(rig.world.get::<Cooldown>(target).is_some());
    let events = rig.run(16, &[rig.ask()]);
    assert!(matches!(
        kinds(&events)[..],
        [InteractionEventKind::Denied(Denied::Cooldown(_))]
    ));
    rig.run(300, &[]);
    let events = rig.run(16, &[rig.ask()]);
    assert_eq!(kinds(&events), [&InteractionEventKind::Performed]);
}

#[test]
fn requests_without_a_target_are_denied() {
    let mut rig = Rig::new();
    let events = rig.run(16, &[rig.ask()]);
    assert_eq!(
        kinds(&events),
        [&InteractionEventKind::Denied(Denied::NoTarget)]
    );
}

#[test]
fn highlight_tints_the_target_and_restores_it() {
    let mut rig = Rig::new();
    let texture = Texture::load_png(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/sprites.png"
    ))
    .unwrap();
    let target = rig.thing(tile());
    rig.world.set_sprite(target, Sprite::new(texture)).unwrap();
    let original = rig.world.get::<Sprite>(target).unwrap().tint;
    rig.world.insert_resource(InteractionFeedback::new());
    rig.run(16, &[]);

    feedback_once(&mut rig.world);
    let tinted = rig.world.get::<Sprite>(target).unwrap().tint;
    assert_ne!(tinted, original);
    assert_eq!(
        rig.world
            .resource::<InteractionFeedback>()
            .unwrap()
            .highlighted(),
        Some(target)
    );

    // Moving away clears the target and restores the sprite.
    rig.world
        .set_transform(
            rig.player,
            Transform2d {
                position: Vec2::new(-100.0, 8.0),
                ..Transform2d::default()
            },
        )
        .unwrap();
    rig.run(16, &[]);
    feedback_once(&mut rig.world);
    assert_eq!(rig.world.get::<Sprite>(target).unwrap().tint, original);
}

fn feedback_once(world: &mut World) {
    super::feedback::feedback_system(world).unwrap();
}
