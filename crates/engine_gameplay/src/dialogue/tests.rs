use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rust_game_engine::{
    DefaultPlugins, EngineBuilder, EngineConfig, Fonts, Screens, Theme, Time, Ui, UiContent,
    WidgetEvent, WidgetEventKind, World,
};

use super::*;
use crate::{
    GameClock, GameClockConfig, Inventory, ItemRegistry, MapConditions, Npc, Weather,
    WorldConditions,
};

fn graph() -> DialogueGraph {
    DialogueGraph {
        id: "greeting".into(),
        start: "hello".into(),
        nodes: vec![
            DialogueNode {
                id: "hello".into(),
                speaker: Some("Mira".into()),
                portrait: Some("mira".into()),
                text: "Hé!".into(),
                actions: vec![DialogueAction::SetFlag {
                    name: "met".into(),
                    value: true,
                }],
                choices: vec![DialogueChoice {
                    text: "Yes".into(),
                    condition: DialogueCondition::Flag {
                        name: "met".into(),
                        value: true,
                    },
                    target: Some("end".into()),
                    actions: vec![DialogueAction::AddVariable {
                        name: "friendship".into(),
                        value: 1,
                    }],
                }],
                transitions: vec![],
            },
            DialogueNode {
                id: "end".into(),
                speaker: None,
                portrait: None,
                text: "Bye".into(),
                actions: vec![DialogueAction::Emit {
                    name: "gift".into(),
                }],
                choices: vec![],
                transitions: vec![],
            },
        ],
    }
}

#[test]
fn typewriter_choices_actions_and_ending() {
    let graph = graph();
    let world = World::new();
    let env = DialogueEnvironment {
        world: &world,
        inventory: None,
        map: None,
    };
    let mut screens = Screens::new();
    let mut state = GameState::default();
    let mut session = DialogueSession::start(&graph, &mut state, &mut screens, None, 2.0).unwrap();
    assert!(state.flag("met"));
    session.tick(Duration::from_secs(1));
    assert_eq!(session.visible_text(), "Hé");
    assert!(session.choices(&env, &state).unwrap().is_empty());
    assert_eq!(
        session.advance(&env, &mut state, &mut screens).unwrap(),
        DialogueStep::Revealed
    );
    assert_eq!(session.choices(&env, &state).unwrap().len(), 1);
    assert_eq!(
        session.choose(0, &env, &mut state, &mut screens).unwrap(),
        DialogueStep::Advanced
    );
    assert_eq!(state.variable("friendship"), 1);
    assert_eq!(session.take_actions(), vec!["gift"]);
    assert_eq!(
        session.advance(&env, &mut state, &mut screens).unwrap(),
        DialogueStep::Revealed
    );
    assert_eq!(
        session.advance(&env, &mut state, &mut screens).unwrap(),
        DialogueStep::Ended
    );
    assert!(session.is_finished());
}

#[test]
fn condition_queries_and_serialized_state() {
    let mut world = World::new();
    world.insert_resource(GameClock::new(GameClockConfig::default()).unwrap());
    let mut conditions = WorldConditions {
        weather: Weather::Rain,
        ..WorldConditions::default()
    };
    conditions.tags.insert("festival".into());
    world.insert_resource(conditions);
    world.insert_resource(MapConditions::default());
    let entity = world.spawn().unwrap();
    world
        .insert(
            entity,
            Npc {
                id: "mira".into(),
                name: "Mira".into(),
                map: "farm".into(),
                data: BTreeMap::from([("rank".into(), "friend".into())]),
            },
        )
        .unwrap();
    let mut state = GameState::default();
    state.set_variable("rank", 3).unwrap();
    let state: GameState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
    let inventory = Inventory::new(1);
    let context = DialogueContext {
        world: &world,
        state: &state,
        inventory: Some(&inventory),
        map: Some("farm"),
    };
    let condition = DialogueCondition::All {
        conditions: vec![
            DialogueCondition::Variable {
                name: "rank".into(),
                comparison: Comparison::AtLeast,
                value: 3,
            },
            DialogueCondition::Weather {
                value: "rain".into(),
            },
            DialogueCondition::Time {
                start: 1300,
                end: 400,
            },
            DialogueCondition::WorldTag {
                name: "festival".into(),
            },
            DialogueCondition::CharacterData {
                id: "mira".into(),
                key: "rank".into(),
                value: "friend".into(),
            },
            DialogueCondition::Not {
                condition: Box::new(DialogueCondition::Inventory {
                    item: "wood".into(),
                    quantity: 1,
                }),
            },
        ],
    };
    assert!(condition.evaluate(&context).unwrap());
    assert!(
        DialogueCondition::CharacterData {
            id: "missing".into(),
            key: "rank".into(),
            value: "x".into()
        }
        .evaluate(&context)
        .is_err()
    );
}

#[test]
fn inventory_condition_checks_real_stacks() {
    let mut items = ItemRegistry::new();
    items
        .load_toml_str(
            "[[items]]\nid = 'wood'\nname = 'Wood'\ncategory = 'resource'\nmax_stack = 20\n",
            "test",
        )
        .unwrap();
    let mut inventory = Inventory::new(2);
    inventory
        .try_add(&items, items.create_stack("wood", 3).unwrap())
        .unwrap();
    let world = World::new();
    let state = GameState::default();
    let context = DialogueContext {
        world: &world,
        state: &state,
        inventory: Some(&inventory),
        map: None,
    };
    assert!(
        DialogueCondition::Inventory {
            item: "wood".into(),
            quantity: 3
        }
        .evaluate(&context)
        .unwrap()
    );
    assert!(
        !DialogueCondition::Inventory {
            item: "wood".into(),
            quantity: 4
        }
        .evaluate(&context)
        .unwrap()
    );
}

#[test]
fn unavailable_choices_fall_back_to_conditional_transition() {
    let mut graph = graph();
    graph.nodes[0].transitions.push(DialogueTransition {
        condition: DialogueCondition::Always,
        target: Some("end".into()),
    });
    let world = World::new();
    let env = DialogueEnvironment {
        world: &world,
        inventory: None,
        map: None,
    };
    let mut state = GameState::default();
    let mut screens = Screens::new();
    let mut session = DialogueSession::start(&graph, &mut state, &mut screens, None, 1.0).unwrap();
    state.set_flag("met", false).unwrap();
    session.advance(&env, &mut state, &mut screens).unwrap();
    assert!(session.choices(&env, &state).unwrap().is_empty());
    assert_eq!(
        session.advance(&env, &mut state, &mut screens).unwrap(),
        DialogueStep::Advanced
    );
    assert_eq!(session.node().unwrap().id, "end");
}

#[test]
fn graph_loading_is_atomic_and_rejects_bad_targets() {
    let text = toml::to_string(
        &toml::Value::try_from(BTreeMap::from([("dialogues", vec![graph()])])).unwrap(),
    )
    .unwrap();
    let mut registry = DialogueRegistry::new();
    assert_eq!(registry.load_toml_str(&text, "test").unwrap(), 1);
    let mut bad = graph();
    bad.id = "bad".into();
    bad.start = "missing".into();
    let batch = toml::to_string(
        &toml::Value::try_from(BTreeMap::from([("dialogues", vec![bad])])).unwrap(),
    )
    .unwrap();
    assert!(registry.load_toml_str(&batch, "bad").is_err());
    assert!(registry.get("bad").is_none());
    assert!(registry.get("greeting").is_some());
}

#[test]
fn example_dialogue_file_loads() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("dialogue.toml");
    let mut registry = DialogueRegistry::new();
    assert_eq!(registry.load_file(path).unwrap(), 1);
    assert!(registry.get("mira.greeting").is_some());
}

#[derive(Default)]
struct Host {
    next: u64,
    active: BTreeMap<u64, Duration>,
    started: Vec<String>,
    finished: Vec<u64>,
    cancelled: Vec<u64>,
    ended: Vec<bool>,
}

impl CutsceneHost for Host {
    fn begin(&mut self) -> Result<(), DialogueError> {
        Ok(())
    }
    fn start(&mut self, command: &CutsceneCommand) -> Result<u64, DialogueError> {
        self.next += 1;
        self.started.push(format!("{command:?}"));
        self.active.insert(self.next, Duration::from_secs(2));
        Ok(self.next)
    }
    fn advance(&mut self, handle: u64, delta: Duration) -> Result<CutsceneProgress, DialogueError> {
        let remaining = self.active.get_mut(&handle).unwrap();
        if delta >= *remaining {
            Ok(CutsceneProgress::Finished(delta - *remaining))
        } else {
            *remaining -= delta;
            Ok(CutsceneProgress::Running)
        }
    }
    fn finish(&mut self, handle: u64) -> Result<(), DialogueError> {
        self.active.remove(&handle);
        self.finished.push(handle);
        Ok(())
    }
    fn cancel(&mut self, handle: u64) -> Result<(), DialogueError> {
        self.active.remove(&handle);
        self.cancelled.push(handle);
        Ok(())
    }
    fn end(&mut self, skipped: bool) -> Result<(), DialogueError> {
        self.ended.push(skipped);
        Ok(())
    }
}

#[test]
fn parallel_cutscene_uses_slowest_branch_and_carries_remaining_time() {
    let mut host = Host::default();
    let mut scene = Cutscene::start(
        vec![
            CutsceneCommand::Parallel {
                commands: vec![
                    CutsceneCommand::Wait { millis: 1000 },
                    CutsceneCommand::Animate {
                        character: "mira".into(),
                        animation: "wave".into(),
                    },
                ],
            },
            CutsceneCommand::Wait { millis: 500 },
        ],
        &mut host,
    )
    .unwrap();
    assert_eq!(
        scene.tick(Duration::from_millis(2200), &mut host).unwrap(),
        CutsceneStatus::Running
    );
    assert_eq!(host.finished.len(), 1);
    assert_eq!(
        scene.tick(Duration::from_millis(300), &mut host).unwrap(),
        CutsceneStatus::Completed
    );
    assert_eq!(host.ended, vec![false]);
}

#[test]
fn skip_cancels_active_branches_and_does_not_run_future_actions() {
    let mut host = Host::default();
    let mut scene = Cutscene::start(
        vec![
            CutsceneCommand::Parallel {
                commands: vec![
                    CutsceneCommand::Dialogue { id: "hello".into() },
                    CutsceneCommand::Move {
                        character: "mira".into(),
                        map: "farm".into(),
                        x: 1,
                        y: 1,
                    },
                ],
            },
            CutsceneCommand::Spawn {
                id: "chest".into(),
                x: 0,
                y: 0,
                rotation: 0,
            },
        ],
        &mut host,
    )
    .unwrap();
    scene.tick(Duration::from_millis(100), &mut host).unwrap();
    assert_eq!(scene.skip(&mut host).unwrap(), CutsceneStatus::Skipped);
    assert_eq!(host.cancelled.len(), 2);
    assert_eq!(host.started.len(), 2);
    assert!(host.active.is_empty());
    assert_eq!(host.ended, vec![true]);
}

#[test]
fn choice_actions_are_atomic_on_overflow() {
    let mut graph = graph();
    graph.nodes[0].choices[0].actions = vec![
        DialogueAction::SetVariable {
            name: "value".into(),
            value: i64::MAX,
        },
        DialogueAction::AddVariable {
            name: "value".into(),
            value: 1,
        },
    ];
    let world = World::new();
    let env = DialogueEnvironment {
        world: &world,
        inventory: None,
        map: None,
    };
    let mut state = GameState::default();
    let mut screens = Screens::new();
    let mut session = DialogueSession::start(&graph, &mut state, &mut screens, None, 1.0).unwrap();
    session.advance(&env, &mut state, &mut screens).unwrap();
    assert!(matches!(
        session.choose(0, &env, &mut state, &mut screens),
        Err(DialogueError::Overflow)
    ));
    assert_eq!(state.variable("value"), 0);
    assert_eq!(session.node().unwrap().id, "hello");
    assert!(session.take_actions().is_empty());
}

#[test]
fn dialogue_view_shows_text_and_maps_choice_buttons() {
    let mut fonts = Fonts::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("PressStart2P-Regular.ttf");
    let font = fonts.load(path).unwrap();
    let mut ui = Ui::new();
    ui.set_theme(Theme::new(font));
    let world = World::new();
    let env = DialogueEnvironment {
        world: &world,
        inventory: None,
        map: None,
    };
    let mut screens = Screens::new();
    let mut state = GameState::default();
    let mut session =
        DialogueSession::start(&graph(), &mut state, &mut screens, None, 2.0).unwrap();
    let mut view = DialogueView::new(&mut ui, None).unwrap();
    session.tick(Duration::from_secs(1));
    view.sync(&mut ui, &session, &env, &state).unwrap();
    let children = ui.children(view.root());
    assert!(children.iter().any(
        |id| matches!(&ui.node(*id).unwrap().content, UiContent::Text(text) if text.content == "Hé")
    ));
    session.advance(&env, &mut state, &mut screens).unwrap();
    view.sync(&mut ui, &session, &env, &state).unwrap();
    let choice = ui.children(view.root()).iter().copied().find(|id|
        matches!(&ui.node(*id).unwrap().content, UiContent::Text(text) if text.content == "Yes")).unwrap();
    assert_eq!(
        view.handle_events(&[WidgetEvent {
            widget: choice,
            kind: WidgetEventKind::Pressed
        }]),
        vec![DialogueInput::Choice(0)]
    );
}

#[test]
fn invalid_host_progress_requires_cleanup() {
    struct BadHost(Host);
    impl CutsceneHost for BadHost {
        fn begin(&mut self) -> Result<(), DialogueError> {
            self.0.begin()
        }

        fn start(&mut self, command: &CutsceneCommand) -> Result<u64, DialogueError> {
            self.0.start(command)
        }
        fn advance(&mut self, _: u64, delta: Duration) -> Result<CutsceneProgress, DialogueError> {
            Ok(CutsceneProgress::Finished(delta + Duration::from_secs(1)))
        }
        fn finish(&mut self, handle: u64) -> Result<(), DialogueError> {
            self.0.finish(handle)
        }
        fn cancel(&mut self, handle: u64) -> Result<(), DialogueError> {
            self.0.cancel(handle)
        }
        fn end(&mut self, skipped: bool) -> Result<(), DialogueError> {
            self.0.end(skipped)
        }
    }
    let mut host = BadHost(Host::default());
    let mut scene = Cutscene::start(
        vec![CutsceneCommand::Dialogue { id: "hello".into() }],
        &mut host,
    )
    .unwrap();
    assert!(scene.tick(Duration::from_secs(1), &mut host).is_err());
    assert_eq!(scene.status(), CutsceneStatus::Failed);
    assert!(scene.tick(Duration::ZERO, &mut host).is_err());
    assert_eq!(scene.skip(&mut host).unwrap(), CutsceneStatus::Skipped);
    assert_eq!(host.0.cancelled.len(), 1);
    assert_eq!(host.0.ended, vec![true]);
}

#[test]
fn modal_screen_captures_and_restores_input_after_cancel() {
    let mut builder = EngineBuilder::new(EngineConfig::default());
    builder
        .add_plugin(DefaultPlugins {
            collision_cell_size: 16.0,
        })
        .unwrap();
    let mut game = builder.build();
    let mut state = GameState::default();
    let mut session = {
        let mut screens = game.world().resource_mut::<Screens>().unwrap();
        register_dialogue_screen(&mut screens, "dialogue.test").unwrap();
        DialogueSession::start(
            &graph(),
            &mut state,
            &mut screens,
            Some("dialogue.test"),
            10.0,
        )
        .unwrap()
    };
    let mut now = Instant::now();
    let mut time = Time::new(now);
    now += Duration::from_millis(16);
    time.begin_frame(now, Duration::from_millis(16)).unwrap();
    game.run_frame_with_time(&mut time).unwrap();
    assert!(game.world().resource::<Screens>().unwrap().has_modal());
    session.cancel(&mut game.world().resource_mut::<Screens>().unwrap());
    now += Duration::from_millis(16);
    time.begin_frame(now, Duration::from_millis(16)).unwrap();
    game.run_frame_with_time(&mut time).unwrap();
    assert!(!game.world().resource::<Screens>().unwrap().has_modal());

    let mut simple = graph();
    simple.nodes[0].choices.clear();
    let mut session = DialogueSession::start(
        &simple,
        &mut state,
        &mut game.world().resource_mut::<Screens>().unwrap(),
        Some("dialogue.test"),
        10.0,
    )
    .unwrap();
    now += Duration::from_millis(16);
    time.begin_frame(now, Duration::from_millis(16)).unwrap();
    game.run_frame_with_time(&mut time).unwrap();
    assert!(game.world().resource::<Screens>().unwrap().has_modal());
    {
        let env = DialogueEnvironment {
            world: game.world(),
            inventory: None,
            map: None,
        };
        let mut screens = game.world().resource_mut::<Screens>().unwrap();
        session.advance(&env, &mut state, &mut screens).unwrap();
        assert_eq!(
            session.advance(&env, &mut state, &mut screens).unwrap(),
            DialogueStep::Ended
        );
    }
    now += Duration::from_millis(16);
    time.begin_frame(now, Duration::from_millis(16)).unwrap();
    game.run_frame_with_time(&mut time).unwrap();
    assert!(!game.world().resource::<Screens>().unwrap().has_modal());
}
