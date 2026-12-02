use std::collections::BTreeSet;
use std::time::Duration;

use super::*;
use crate::{GameState, Inventory, ItemRegistry};

fn items() -> ItemRegistry {
    let mut items = ItemRegistry::new();
    items
        .load_toml_str(
            r#"
        [[items]]
        id = "apple"
        name = "Apple"
        category = "food"
        max_stack = 2
    "#,
            "test",
        )
        .unwrap();
    items
}

fn actor() -> GameplayProgress {
    let mut actor = GameplayProgress::default();
    actor
        .statistics
        .define("energy", Stat::new(10.0, 0.0, 100.0).unwrap())
        .unwrap();
    actor
        .skills
        .define("craft", Skill::new(vec![10, 30, 60]).unwrap())
        .unwrap();
    actor
}

#[test]
fn temporary_modifiers_emit_changes_and_expire() {
    let mut stats = actor().statistics;
    stats
        .add_modifier(
            "energy",
            StatModifier {
                id: "boost".into(),
                additive: 5.0,
                multiplier: 2.0,
                remaining: Some(Duration::from_secs(2)),
            },
        )
        .unwrap();
    assert_eq!(stats.get("energy").unwrap().value(), 30.0);
    stats.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(stats.get("energy").unwrap().value(), 30.0);
    stats.advance(Duration::from_secs(1)).unwrap();
    assert_eq!(stats.get("energy").unwrap().value(), 10.0);
    let events = stats.drain_changes();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].effective, (10.0, 30.0));
    assert_eq!(events[1].effective, (30.0, 10.0));
}

#[test]
fn stat_overflow_does_not_commit() {
    let mut stats = actor().statistics;
    let modifier = StatModifier {
        id: "overflow".into(),
        additive: f64::MAX,
        multiplier: 2.0,
        remaining: None,
    };
    assert!(matches!(
        stats.add_modifier("energy", modifier),
        Err(ProgressError::Overflow)
    ));
    assert_eq!(stats.get("energy").unwrap().value(), 10.0);
    assert!(stats.drain_changes().is_empty());
}

#[test]
fn skills_emit_each_level_and_reject_overflow() {
    let mut skills = actor().skills;
    skills.add_experience("craft", 65).unwrap();
    assert_eq!(skills.get("craft").unwrap().level(), 4);
    assert_eq!(
        skills
            .drain_events()
            .iter()
            .map(|event| event.level)
            .collect::<Vec<_>>(),
        vec![2, 3, 4]
    );
    assert!(matches!(
        skills.add_experience("craft", u64::MAX),
        Err(ProgressError::Overflow)
    ));
    assert_eq!(skills.get("craft").unwrap().experience(), 65);
}

#[test]
fn actions_are_atomic_and_obey_cooldowns() {
    let mut actor = actor();
    let mut target = actor.clone();
    let mut action = ActionDefinition {
        id: "hit".into(),
        target: ActionTarget::Other,
        requirements: vec![],
        costs: vec![ActionCost {
            stat: "energy".into(),
            amount: 3.0,
        }],
        effects: vec![
            ActionEffect::Damage {
                recipient: ActionRecipient::Target,
                stat: "energy".into(),
                amount: 4.0,
            },
            ActionEffect::Heal {
                recipient: ActionRecipient::Actor,
                stat: "missing".into(),
                amount: 1.0,
            },
        ],
        cooldown: Duration::from_secs(2),
    };
    let state = GameState::default();
    assert!(execute_action(&mut actor, Some(&mut target), &action, &state).is_err());
    assert_eq!(actor.statistics.get("energy").unwrap().current(), 10.0);
    assert_eq!(target.statistics.get("energy").unwrap().current(), 10.0);
    action.effects.pop();
    execute_action(&mut actor, Some(&mut target), &action, &state).unwrap();
    assert_eq!(actor.statistics.get("energy").unwrap().current(), 7.0);
    assert_eq!(target.statistics.get("energy").unwrap().current(), 6.0);
    assert!(matches!(
        execute_action(&mut actor, Some(&mut target), &action, &state),
        Err(ProgressError::Cooldown)
    ));
    actor.advance(Duration::from_secs(2)).unwrap();
    execute_action(&mut actor, Some(&mut target), &action, &state).unwrap();
}

#[test]
fn quests_track_events_and_rollback_failed_rewards() {
    let items = items();
    let mut inventory = Inventory::new(2);
    let mut state = GameState::default();
    let mut actor = actor();
    actor
        .quests
        .register(QuestDefinition {
            id: "gather".into(),
            title: "Gather".into(),
            prerequisites: vec![],
            objectives: vec![
                Objective::Collect {
                    item: "apple".into(),
                    quantity: 2,
                },
                Objective::Interact {
                    action: "talk".into(),
                    count: 1,
                },
                Objective::Location {
                    map: "town".into(),
                    location: "square".into(),
                },
                Objective::Custom {
                    event: "celebrate".into(),
                    count: 2,
                },
            ],
            rewards: vec![
                Reward::Flag {
                    name: "won".into(),
                    value: true,
                },
                Reward::Experience {
                    skill: "craft".into(),
                    amount: 10,
                },
                Reward::Item {
                    id: "apple".into(),
                    quantity: 3,
                },
            ],
        })
        .unwrap();
    actor.start_quest("gather", &state).unwrap();
    actor
        .quests
        .observe(&ObjectiveEvent::InventoryCount {
            item: "apple".into(),
            count: 2,
        })
        .unwrap();
    actor
        .quests
        .observe(&ObjectiveEvent::Interaction {
            action: "talk".into(),
        })
        .unwrap();
    actor
        .quests
        .observe(&ObjectiveEvent::Location {
            map: "town".into(),
            location: "square".into(),
        })
        .unwrap();
    actor
        .quests
        .observe(&ObjectiveEvent::Custom {
            event: "celebrate".into(),
            count: 2,
        })
        .unwrap();
    assert_eq!(actor.quests.state("gather").unwrap(), QuestState::Ready);
    // A stale event cannot satisfy a held-item objective at claim time.
    assert!(matches!(
        actor.complete_quest("gather", &mut state, &mut inventory, &items),
        Err(ProgressError::NotReady)
    ));
    inventory
        .try_add(&items, items.create_stack("apple", 2).unwrap())
        .unwrap();
    actor
        .quests
        .observe(&ObjectiveEvent::InventoryCount {
            item: "apple".into(),
            count: 1,
        })
        .unwrap();
    assert_eq!(actor.quests.state("gather").unwrap(), QuestState::Active);
    actor.quests.sync_inventory(&inventory);
    assert!(
        actor
            .complete_quest("gather", &mut state, &mut inventory, &items)
            .is_err()
    );
    assert!(!state.flag("won"));
    assert_eq!(actor.skills.get("craft").unwrap().experience(), 0);
    assert_eq!(inventory.count("apple"), 2);
    assert_eq!(actor.quests.state("gather").unwrap(), QuestState::Ready);
    inventory.expand(1);
    actor
        .complete_quest("gather", &mut state, &mut inventory, &items)
        .unwrap();
    assert!(state.flag("won"));
    assert_eq!(inventory.count("apple"), 5);
    assert_eq!(actor.quests.state("gather").unwrap(), QuestState::Completed);
    assert!(
        actor
            .complete_quest("gather", &mut state, &mut inventory, &items)
            .is_err()
    );
}

#[test]
fn progression_views_build_with_quest_and_collection_data() {
    let mut actor = actor();
    actor
        .quests
        .register(QuestDefinition {
            id: "visit".into(),
            title: "Visit".into(),
            prerequisites: vec![],
            objectives: vec![Objective::Location {
                map: "town".into(),
                location: "square".into(),
            }],
            rewards: vec![],
        })
        .unwrap();
    actor.start_quest("visit", &GameState::default()).unwrap();
    actor
        .collections
        .register(CollectionDefinition {
            id: "nature".into(),
            title: "Nature".into(),
            entries: BTreeSet::from(["tree".into()]),
            rewards: vec![],
        })
        .unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("PressStart2P-Regular.ttf");
    let font = rust_game_engine::Fonts::new().load(path).unwrap();
    let mut ui = rust_game_engine::Ui::new();
    ui.set_theme(rust_game_engine::Theme::new(font));
    let quests = build_quest_view(&mut ui, &actor.quests).unwrap();
    let collections = build_collection_view(&mut ui, &actor.collections).unwrap();
    assert!(ui.contains(quests));
    assert!(ui.contains(collections));
}

#[test]
fn relationships_unlocks_and_collections() {
    let items = items();
    let mut inventory = Inventory::new(1);
    let mut state = GameState::default();
    let mut actor = actor();
    actor
        .collections
        .define_relationship("alex", Relationship::new(0, -10, 10).unwrap())
        .unwrap();
    let requirement = ProgressRequirement::RelationshipAtLeast {
        character: "alex".into(),
        value: 5,
    };
    assert!(
        !actor
            .can_interact(std::slice::from_ref(&requirement), &state)
            .unwrap()
    );
    actor
        .collections
        .adjust_relationship("alex", i64::MAX)
        .unwrap();
    assert_eq!(actor.collections.relationship("alex").unwrap().value(), 10);
    let unlock = UnlockDefinition {
        id: "friendship".into(),
        requirements: vec![requirement],
    };
    assert!(unlock.unlock(&mut actor, &state).unwrap());
    actor.collections.adjust_relationship("alex", -10).unwrap();
    assert!(!unlock.unlock(&mut actor, &state).unwrap());
    actor
        .collections
        .register(CollectionDefinition {
            id: "forage".into(),
            title: "Forage".into(),
            entries: BTreeSet::from(["apple".into(), "tree".into()]),
            rewards: vec![Reward::Item {
                id: "apple".into(),
                quantity: 2,
            }],
        })
        .unwrap();
    assert!(actor.collections.discover("forage", "apple").unwrap());
    assert!(!actor.collections.discover("forage", "apple").unwrap());
    assert!(
        actor
            .claim_collection("forage", &mut state, &mut inventory, &items)
            .is_err()
    );
    actor.collections.discover("forage", "tree").unwrap();
    assert!(actor.collections.complete("forage").unwrap());
    actor
        .claim_collection("forage", &mut state, &mut inventory, &items)
        .unwrap();
    assert!(actor.collections.claimed("forage").unwrap());
    assert!(
        actor
            .claim_collection("forage", &mut state, &mut inventory, &items)
            .is_err()
    );
    assert_eq!(inventory.count("apple"), 2);
}
