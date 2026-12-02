use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use super::*;
use engine_gameplay::{
    DialogueRegistry, GameState, InteractionEvent, InteractionEventKind, ItemAction, ItemBehaviors,
    ItemDefinition, ItemRegistry, ItemsPlugin, RecipeRegistry, use_item,
};
use engine_save::{SaveData, SaveMetadata};
use rust_game_engine::{EngineBuilder, EngineConfig, EventCursor};

fn pack(root: &Path, id: &str, extra: &str) {
    let path = root.join(id);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("pack.toml"), format!(
        "id = \"{id}\"\nversion = \"1.0.0\"\nschema_version = 1\nscript_api_version = 1\n{extra}\n"
    )).unwrap();
}

fn discover(root: &Path) -> PackSet {
    PackSet::discover(root, &ModSettings::default()).unwrap()
}

#[test]
fn dependencies_are_ordered_and_disabled_or_incompatible_packs_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    pack(dir.path(), "z_base", "");
    pack(dir.path(), "a_addon", "[dependencies]\nz_base = \"^1.0\"");
    let set = discover(dir.path());
    assert_eq!(
        set.packs()
            .iter()
            .map(|pack| pack.manifest.id.as_str())
            .collect::<Vec<_>>(),
        ["z_base", "a_addon"]
    );
    let mut settings = ModSettings::default();
    settings.set_enabled("z_base", false).unwrap();
    assert!(
        PackSet::discover(dir.path(), &settings)
            .unwrap_err()
            .to_string()
            .contains("missing or disabled")
    );
    let settings_path = dir.path().join("settings.toml");
    settings.save(&settings_path).unwrap();
    settings.set_enabled("z_base", true).unwrap();
    settings.save(&settings_path).unwrap();
    assert!(
        !ModSettings::load(&settings_path)
            .unwrap()
            .disabled
            .contains("z_base")
    );
    settings.set_enabled("z_base", false).unwrap();
    settings.save(&settings_path).unwrap();
    assert!(
        ModSettings::load(settings_path)
            .unwrap()
            .disabled
            .contains("z_base")
    );

    pack(dir.path(), "z_base", "");
    pack(dir.path(), "a_addon", "[dependencies]\nz_base = '>=2.0.0'");
    assert!(
        PackSet::discover(dir.path(), &ModSettings::default())
            .unwrap_err()
            .to_string()
            .contains("requires z_base")
    );
    pack(dir.path(), "a_addon", "[dependencies]\nz_base = '^1.0'");
    pack(dir.path(), "z_base", "[dependencies]\na_addon = \"^1.0\"");
    assert!(
        PackSet::discover(dir.path(), &ModSettings::default())
            .unwrap_err()
            .to_string()
            .contains("cyclic")
    );
}

#[test]
fn pack_definitions_and_dependent_patches_are_validated() {
    let dir = tempfile::tempdir().unwrap();
    pack(
        dir.path(),
        "basepack",
        "[content]\nitems = ['items.toml']\ndialogues = ['dialogue.toml']",
    );
    std::fs::write(
        dir.path().join("basepack").join("items.toml"),
        "[[items]]\nid = 'basepack.apple'\nname = 'Apple'\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("basepack").join("dialogue.toml"), "[[dialogues]]\nid = 'basepack.hello'\nstart = 'greeting'\nnodes = [{ id = 'greeting', text = 'Hello', condition = false }]\n").unwrap();
    pack(
        dir.path(),
        "addon",
        "[dependencies]\nbasepack = '^1.0'\n[content]\npatches = ['patch.toml']",
    );
    std::fs::write(dir.path().join("addon").join("patch.toml"), "[[patches]]\nkind = 'item'\ntarget = 'basepack.apple'\npath = 'name'\nop = 'set'\nvalue = 'Red apple'\n").unwrap();
    let mut items = ItemRegistry::new();
    let mut recipes = RecipeRegistry::new();
    let mut dialogues = DialogueRegistry::new();
    assert!(
        load_pack_content(
            &discover(dir.path()),
            &mut items,
            &mut recipes,
            &mut dialogues
        )
        .is_err()
    );
    assert!(items.is_empty());
    std::fs::write(dir.path().join("basepack").join("dialogue.toml"), "[[dialogues]]\nid = 'basepack.hello'\nstart = 'greeting'\nnodes = [{ id = 'greeting', text = 'Hello' }]\n").unwrap();
    load_pack_content(
        &discover(dir.path()),
        &mut items,
        &mut recipes,
        &mut dialogues,
    )
    .unwrap();
    assert_eq!(items.get("basepack.apple").unwrap().name, "Red apple");
    assert!(dialogues.get("basepack.hello").is_some());
}

#[test]
fn pack_paths_and_ids_are_confined() {
    let dir = tempfile::tempdir().unwrap();
    pack(dir.path(), "safe", "");
    std::fs::write(dir.path().join("outside.txt"), "outside").unwrap();
    let set = discover(dir.path());
    assert!(set.packs()[0].file("../outside.txt").is_err());
    assert!(ContentId::parse("safe.apple").is_ok());
    assert!(ContentId::parse("apple").is_err());
    assert!(ContentId::parse("safe..apple").is_err());
}

#[test]
fn content_loading_and_patches_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    pack(
        dir.path(),
        "orchard",
        "[content]\nitems = [\"items.toml\"]\nrecipes = [\"recipes.toml\"]\npatches = [\"patches.toml\"]",
    );
    let root = dir.path().join("orchard");
    std::fs::write(
        root.join("items.toml"),
        "[[items]]\nid = 'orchard.apple'\nname = 'Apple'\n",
    )
    .unwrap();
    std::fs::write(root.join("recipes.toml"), "[[recipes]]\nid = 'orchard.snack'\ningredients = [{ item = 'orchard.apple', quantity = 1 }]\noutputs = [{ item = 'orchard.apple', quantity = 1 }]\n").unwrap();
    std::fs::write(root.join("patches.toml"), "[[patches]]\nkind = 'item'\ntarget = 'base.seed'\npath = 'name'\nop = 'set'\nvalue = 'New seed'\n").unwrap();
    let set = discover(dir.path());
    let mut items = ItemRegistry::new();
    items
        .register(ItemDefinition::new("base.seed", "Seed").unwrap())
        .unwrap();
    let mut recipes = RecipeRegistry::new();
    let mut dialogues = DialogueRegistry::new();
    load_pack_content(&set, &mut items, &mut recipes, &mut dialogues).unwrap();
    assert_eq!(items.get("base.seed").unwrap().name, "New seed");
    assert!(items.contains("orchard.apple"));
    assert!(recipes.get("orchard.snack").is_some());

    std::fs::write(
        root.join("items.toml"),
        "[[items]]\nid = 'orchard.bad'\nname = ''\n",
    )
    .unwrap();
    let mut items = ItemRegistry::new();
    items
        .register(ItemDefinition::new("base.seed", "Seed").unwrap())
        .unwrap();
    let mut recipes = RecipeRegistry::new();
    assert!(load_pack_content(&set, &mut items, &mut recipes, &mut dialogues).is_err());
    assert_eq!(items.get("base.seed").unwrap().name, "Seed");
    assert!(!items.contains("orchard.bad"));
    assert!(recipes.get("orchard.snack").is_none());
}

#[test]
fn overlapping_patches_from_two_packs_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    for id in ["first", "second"] {
        pack(dir.path(), id, "[content]\npatches = ['patch.toml']");
        std::fs::write(dir.path().join(id).join("patch.toml"), "[[patches]]\nkind = 'item'\ntarget = 'base.seed'\npath = 'name'\nop = 'set'\nvalue = 'changed'\n").unwrap();
    }
    let mut items = ItemRegistry::new();
    items
        .register(ItemDefinition::new("base.seed", "Seed").unwrap())
        .unwrap();
    let result = load_pack_content(
        &discover(dir.path()),
        &mut items,
        &mut RecipeRegistry::new(),
        &mut DialogueRegistry::new(),
    );
    assert!(result.unwrap_err().to_string().contains("patch conflict"));
    assert_eq!(items.get("base.seed").unwrap().name, "Seed");
}

#[test]
fn scripts_are_limited_and_return_transactional_actions() {
    let dir = tempfile::tempdir().unwrap();
    pack(
        dir.path(),
        "orchard",
        "[content]\nscripts = ['actions.rhai']",
    );
    let script_path = dir.path().join("orchard").join("actions.rhai");
    std::fs::write(
        &script_path,
        r#"
        fn on_event(event, context) {
            if event == "use" {
                [#{ type: "set_flag", name: "orchard.used", value: true },
                 #{ type: "emit", name: context.notice }]
            } else { [] }
        }
    "#,
    )
    .unwrap();
    let set = discover(dir.path());
    let mut runtime = ScriptRuntime::load(&set).unwrap();
    runtime
        .subscribe("use", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    let actions = runtime
        .dispatch(
            "use",
            &BTreeMap::from([("notice".into(), "sparkle".into())]),
        )
        .unwrap();
    let mut state = GameState::default();
    assert_eq!(
        apply_script_actions(&mut state, &actions).unwrap(),
        ["sparkle"]
    );
    assert!(state.flag("orchard.used"));
    let before = state.clone();
    assert!(
        apply_script_actions(
            &mut state,
            &[ScriptAction::SetFlag {
                name: "".into(),
                value: true
            }]
        )
        .is_err()
    );
    assert_eq!(state, before);

    std::fs::write(&script_path, "fn on_event(event, context) { loop { } }").unwrap();
    let mut runtime = ScriptRuntime::load(&set).unwrap();
    runtime
        .subscribe("use", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    assert!(
        runtime
            .dispatch("use", &BTreeMap::new())
            .unwrap_err()
            .to_string()
            .contains("operations")
    );

    std::fs::write(
        &script_path,
        "import \"outside\"; fn on_event(event, context) { [] }",
    )
    .unwrap();
    assert!(ScriptRuntime::load(&set).is_err());
    std::fs::write(
        &script_path,
        "fn on_event(event, context) { eval(\"42\"); [] }",
    )
    .unwrap();
    assert!(ScriptRuntime::load(&set).is_err());
    std::fs::write(
        &script_path,
        "fn on_event(event, context) { Fn(\"eval\").call(\"42\"); [] }",
    )
    .unwrap();
    let mut indirect = ScriptRuntime::load(&set).unwrap();
    indirect
        .subscribe("use", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    assert!(indirect.dispatch("use", &BTreeMap::new()).is_err());
    std::fs::write(&script_path, "fn on_event(event, context) { sleep(1); [] }").unwrap();
    let mut runtime = ScriptRuntime::load(&set).unwrap();
    runtime
        .subscribe("use", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    assert!(runtime.dispatch("use", &BTreeMap::new()).is_err());
}

#[test]
fn scripted_item_and_interaction_use_the_gameplay_hooks() {
    let dir = tempfile::tempdir().unwrap();
    pack(
        dir.path(),
        "orchard",
        "[content]\nscripts = ['actions.rhai']",
    );
    std::fs::write(
        dir.path().join("orchard").join("actions.rhai"),
        r#"
        fn on_event(event, context) {
            [#{ type: "set_flag", name: "orchard.used", value: true },
             #{ type: "emit", name: "orchard.notice" }]
        }
    "#,
    )
    .unwrap();
    let mut runtime = ScriptRuntime::load(&discover(dir.path())).unwrap();
    runtime
        .subscribe("item_use", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    runtime
        .subscribe("interaction", ContentId::parse("orchard.actions").unwrap())
        .unwrap();
    let runtime = Arc::new(runtime);
    let mut registry = ItemRegistry::new();
    registry
        .register(
            ItemDefinition::new("orchard.apple", "Apple")
                .unwrap()
                .with_action(ItemAction::Custom {
                    name: "scripted".into(),
                    effects: Vec::new(),
                }),
        )
        .unwrap();
    let mut stack = registry.create_stack("orchard.apple", 2).unwrap();
    let mut builder = EngineBuilder::new(EngineConfig::default());
    builder.add_plugin(ItemsPlugin::new(registry)).unwrap();
    let mut game = builder.build();
    let world = game.world_mut();
    world.insert_resource(GameState::default());
    world
        .resource_mut::<ItemBehaviors>()
        .unwrap()
        .register(
            "scripted",
            ScriptItemHandler::new(runtime.clone(), "item_use", true).unwrap(),
        )
        .unwrap();
    let user = world.spawn().unwrap();
    // Missing event registration refuses use before changing flags or the stack.
    assert!(use_item(world, user, &mut stack, None).is_err());
    assert_eq!(stack.quantity(), 2);
    assert!(!world.resource::<GameState>().unwrap().flag("orchard.used"));
    world.register_event::<ScriptMessage>();
    use_item(world, user, &mut stack, None).unwrap();
    assert_eq!(stack.quantity(), 1);
    assert!(world.resource::<GameState>().unwrap().flag("orchard.used"));
    let mut cursor = EventCursor::<ScriptMessage>::new();
    let messages: Vec<_> = world
        .events::<ScriptMessage>()
        .unwrap()
        .read(&mut cursor)
        .cloned()
        .collect();
    assert_eq!(messages[0].name, "orchard.notice");

    let interaction = InteractionEvent {
        actor: user,
        target: None,
        action: "examine".into(),
        kind: InteractionEventKind::Performed,
    };
    assert_eq!(
        dispatch_script_interaction(&runtime, &interaction)
            .unwrap()
            .len(),
        2
    );
    let denied = InteractionEvent {
        kind: InteractionEventKind::Started,
        ..interaction
    };
    assert!(
        dispatch_script_interaction(&runtime, &denied)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn save_compatibility_reports_missing_packs_without_changing_the_save() {
    let dir = tempfile::tempdir().unwrap();
    pack(dir.path(), "orchard", "");
    let set = discover(dir.path());
    let mut save = SaveData::new(SaveMetadata {
        name: "Test".into(),
        saved_at_unix: 0,
        play_seconds: 0,
        location: "home".into(),
    });
    assert!(set.check_save(&save).unwrap().is_none());
    set.record_in_save(&mut save).unwrap();
    assert!(set.check_save(&save).unwrap().unwrap().is_empty());
    let before = save.clone();
    assert_eq!(
        PackSet::default().check_save(&save).unwrap().unwrap().len(),
        1
    );
    assert_eq!(save, before);
}
