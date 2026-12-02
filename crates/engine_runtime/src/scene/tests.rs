use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use super::*;
use crate::{
    AssetManager, BodyKind, Collider, DataLoader, Entity, Sprite, Time, Transform2d, Vec2, World,
};

// ---- Worlds ----

#[test]
fn worlds_are_independent_and_ids_are_not_reused() {
    let mut worlds = Worlds::new();
    let main = worlds.default_world();
    let cave = worlds.create("cave").unwrap();
    assert!(matches!(
        worlds.create("cave"),
        Err(SceneError::DuplicateWorld(_))
    ));
    assert_eq!(worlds.id_of("cave"), Some(cave));

    let in_main = worlds.spawn(main).unwrap();
    let in_cave = worlds.spawn(cave).unwrap();
    assert!(worlds.is_alive(in_main) && worlds.is_alive(in_cave));
    // The same entity value means nothing in another world.
    let mislabeled = WorldEntity {
        world: cave,
        entity: in_main.entity,
    };
    assert_eq!(
        worlds.is_alive(mislabeled),
        in_main.entity == in_cave.entity
    );

    worlds.despawn(in_cave).unwrap();
    assert!(!worlds.is_alive(in_cave));
    assert!(worlds.is_alive(in_main));

    worlds.destroy(cave).unwrap();
    assert!(matches!(worlds.get(cave), Err(SceneError::UnknownWorld(_))));
    assert!(!worlds.is_alive(in_cave));
    assert!(matches!(
        worlds.destroy(main),
        Err(SceneError::DefaultWorld)
    ));
    let again = worlds.create("cave").unwrap();
    assert_ne!(again, cave);
}

#[test]
fn temporary_cleanup_keeps_persistent_entities_even_under_temporary_parents() {
    let mut world = World::new();
    let keep = world.spawn_object(Transform2d::default()).unwrap();
    world.mark_persistent(keep).unwrap();
    let temp_parent = world.spawn_object(Transform2d::default()).unwrap();
    let temp_child = world.spawn_object(Transform2d::default()).unwrap();
    let kept_child = world.spawn_object(Transform2d::default()).unwrap();
    world.mark_persistent(kept_child).unwrap();
    world.set_parent(temp_child, Some(temp_parent)).unwrap();
    world.set_parent(kept_child, Some(temp_parent)).unwrap();

    assert_eq!(world.despawn_temporary().unwrap(), 2);
    assert!(world.is_alive(keep) && world.is_alive(kept_child));
    assert!(!world.is_alive(temp_parent) && !world.is_alive(temp_child));
    assert_eq!(world.parent(kept_child), None);
}

// ---- Fixtures ----

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn asset_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    image::RgbaImage::new(4, 2)
        .save(root.join("sheet.png"))
        .unwrap();
    write(
        root,
        "atlas.toml",
        "image = 'sheet.png'\n[regions.a]\nx = 0\ny = 0\nwidth = 2\nheight = 2\n",
    );
    write(
        root,
        "prefabs/flower.toml",
        "[components]\nlayer = 3\n\
         [components.transform]\nposition = [1.0, 2.0]\n\
         [components.sprite]\natlas = 'atlas.toml'\nregion = 'a'\n",
    );
    write(
        root,
        "prefabs/cluster.toml",
        "[[children]]\nprefab = 'prefabs/flower.toml'\n\
         [[children]]\nprefab = 'prefabs/flower.toml'\n\
         [children.components.transform]\nposition = [9.0, 9.0]\n",
    );
    write(root, "loop_a.toml", "prefab = 'loop_b.toml'\n");
    write(root, "loop_b.toml", "prefab = 'loop_a.toml'\n");
    write(
        root,
        "scenes/a.toml",
        "[[entities]]\nprefab = 'prefabs/flower.toml'\n",
    );
    write(
        root,
        "scenes/b.toml",
        "[[entities]]\nprefab = 'prefabs/cluster.toml'\n[[entities]]\nprefab = 'prefabs/cluster.toml'\n",
    );
    write(
        root,
        "scenes/bad.toml",
        "[[entities]]\n[entities.components.nope]\nx = 1\n",
    );
    dir
}

fn scene_world(dir: &Path) -> World {
    let mut world = World::new();
    let mut assets = AssetManager::new(dir);
    assets.register_loader(DataLoader::<Prefab>::new());
    assets.register_loader(DataLoader::<SceneDef>::new());
    world.insert_resource(assets);
    world.insert_resource(PrefabRegistry::with_builtins());
    world.insert_resource(SceneManager::new());
    world.register_event::<SceneChanged>();
    world
}

fn instantiate(
    world: &mut World,
    path: &str,
    overrides: &toml::Table,
) -> Result<Entity, SceneError> {
    world
        .resource_scope::<PrefabRegistry, _>(|world, prefabs| {
            world.resource_scope::<AssetManager, _>(|world, assets| {
                prefabs.instantiate_path(world, assets, path, overrides)
            })
        })
        .unwrap()
        .unwrap()
}

// ---- Prefabs ----

#[test]
fn prefabs_apply_components_and_property_overrides() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let plain = instantiate(&mut world, "prefabs/flower.toml", &toml::Table::new()).unwrap();
    assert_eq!(
        world.get::<Transform2d>(plain).unwrap().position,
        Vec2::new(1.0, 2.0)
    );
    assert!(world.has::<Sprite>(plain));
    assert_eq!(world.get::<crate::RenderLayer>(plain).unwrap().0, 3);

    // Overrides merge key by key: only the position changes, the layer stays.
    let overrides: toml::Table = toml::from_str("[transform]\nposition = [5.0, 6.0]").unwrap();
    let moved = instantiate(&mut world, "prefabs/flower.toml", &overrides).unwrap();
    assert_eq!(
        world.get::<Transform2d>(moved).unwrap().position,
        Vec2::new(5.0, 6.0)
    );
    assert_eq!(world.get::<crate::RenderLayer>(moved).unwrap().0, 3);
}

#[test]
fn nested_prefabs_create_child_entities() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let root = instantiate(&mut world, "prefabs/cluster.toml", &toml::Table::new()).unwrap();
    let children = world.children(root).to_vec();
    assert_eq!(children.len(), 2);
    assert_eq!(world.entity_count(), 3);
    assert_eq!(
        world.get::<Transform2d>(children[0]).unwrap().position,
        Vec2::new(1.0, 2.0)
    );
    assert_eq!(
        world.get::<Transform2d>(children[1]).unwrap().position,
        Vec2::new(9.0, 9.0)
    );
}

#[test]
fn bad_prefabs_fail_cleanly_and_roll_back() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let none = toml::Table::new();
    assert!(matches!(
        instantiate(&mut world, "loop_a.toml", &none),
        Err(SceneError::PrefabCycle(_))
    ));
    assert!(matches!(
        instantiate(&mut world, "missing.toml", &none),
        Err(SceneError::Asset(_))
    ));
    // A child with an unknown component fails after the parent was spawned.
    let overrides: toml::Table = toml::from_str("[nope]\nx = 1").unwrap();
    assert!(matches!(
        instantiate(&mut world, "prefabs/cluster.toml", &overrides),
        Err(SceneError::UnknownComponent(_))
    ));
    let overrides: toml::Table = toml::from_str("[collider]\nsize = [0.0, 1.0]").unwrap();
    assert!(instantiate(&mut world, "prefabs/flower.toml", &overrides).is_err());
    assert_eq!(world.entity_count(), 0);
}

#[test]
fn captured_prefabs_round_trip_through_toml() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let parent = world
        .spawn_object(Transform2d {
            position: Vec2::new(4.0, 5.0),
            rotation: 0.5,
            scale: Vec2::splat(2.0),
        })
        .unwrap();
    let child = world.spawn_object(Transform2d::default()).unwrap();
    world.set_parent(child, Some(parent)).unwrap();
    let mut collider = Collider::new(Vec2::new(0.0, 1.0), Vec2::new(2.0, 3.0)).unwrap();
    collider.body = BodyKind::Static;
    collider.trigger = true;
    world.set_collider(parent, collider).unwrap();
    world.set_layer(child, -2).unwrap();
    world.mark_persistent(parent).unwrap();

    let text = world
        .resource::<PrefabRegistry>()
        .unwrap()
        .capture(&world, parent)
        .unwrap()
        .to_toml()
        .unwrap();
    let prefab = Prefab::from_toml(&text).unwrap();
    let copy = world
        .resource_scope::<PrefabRegistry, _>(|world, prefabs| {
            world.resource_scope::<AssetManager, _>(|world, assets| {
                prefabs.instantiate(world, assets, &prefab)
            })
        })
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        world.get::<Transform2d>(copy),
        world.get::<Transform2d>(parent)
    );
    assert_eq!(world.get::<Collider>(copy), Some(&collider));
    assert!(world.has::<Persistent>(copy));
    let copied_child = world.children(copy)[0];
    assert_eq!(world.get::<crate::RenderLayer>(copied_child).unwrap().0, -2);
}

#[test]
fn games_can_register_their_own_components() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Health(u32);
    impl crate::Component for Health {}

    let mut registry = PrefabRegistry::with_builtins();
    registry.register::<Health>("health");
    assert!(registry.contains("health"));

    let dir = asset_dir();
    let mut world = World::new();
    let mut assets = AssetManager::new(dir.path());
    let prefab = Prefab::from_toml("[components]\nhealth = 7\n").unwrap();
    let entity = registry
        .instantiate(&mut world, &mut assets, &prefab)
        .unwrap();
    assert_eq!(world.get::<Health>(entity), Some(&Health(7)));
    let captured = registry.capture(&world, entity).unwrap();
    assert_eq!(captured.components["health"], toml::Value::Integer(7));
}

#[test]
fn validation_reports_problems_without_touching_the_world() {
    let dir = asset_dir();
    let registry = PrefabRegistry::with_builtins();
    let mut assets = AssetManager::new(dir.path());
    assets.register_loader(DataLoader::<Prefab>::new());
    registry
        .validate(&mut assets, &Prefab::from_path("prefabs/cluster.toml"))
        .unwrap();
    assert!(
        registry
            .validate(&mut assets, &Prefab::from_path("loop_a.toml"))
            .is_err()
    );
    assert!(Prefab::from_toml("typo = 1").is_err());
}

// ---- Scenes ----

#[derive(Debug, PartialEq)]
struct Scoped(&'static str);
struct Kept;

struct Hooks {
    log: Rc<RefCell<Vec<String>>>,
    name: &'static str,
}

impl Scene for Hooks {
    fn enter(&mut self, context: &mut SceneContext) -> Result<(), SceneError> {
        self.log.borrow_mut().push(format!("enter {}", self.name));
        context.insert_scoped_resource(Scoped(self.name));
        context.insert_scoped_resource(Kept);
        Ok(())
    }

    fn exit(&mut self, _: &mut SceneContext) -> Result<(), SceneError> {
        self.log.borrow_mut().push(format!("exit {}", self.name));
        Ok(())
    }
}

fn manager_with_scenes(world: &mut World, log: &Rc<RefCell<Vec<String>>>) {
    let mut manager = world.resource_mut::<SceneManager>().unwrap();
    for (id, file, name) in [("a", "scenes/a.toml", "a"), ("b", "scenes/b.toml", "b")] {
        let hooks = Hooks {
            log: Rc::clone(log),
            name,
        };
        manager
            .register(id, SceneDescriptor::file(file).with_scene(hooks))
            .unwrap();
    }
    manager
        .register("bad", SceneDescriptor::file("scenes/bad.toml"))
        .unwrap();
    manager.preserve_resource::<Kept>();
}

fn switch(world: &mut World, id: &str) -> Result<(), SceneError> {
    world
        .resource_scope::<SceneManager, _>(|world, manager| manager.switch_now(world, id))
        .unwrap()
}

#[test]
fn switching_scenes_runs_hooks_in_order_and_cleans_up() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let log = Rc::new(RefCell::new(Vec::new()));
    manager_with_scenes(&mut world, &log);
    let player = world.spawn_object(Transform2d::default()).unwrap();
    world.mark_persistent(player).unwrap();

    switch(&mut world, "a").unwrap();
    assert_eq!(world.entity_count(), 2);
    assert_eq!(world.resource::<Scoped>().unwrap().0, "a");

    switch(&mut world, "b").unwrap();
    assert_eq!(*log.borrow(), ["enter a", "exit a", "enter b"]);
    // Scene a's flower is gone; scene b has two clusters of three, plus the player.
    assert_eq!(world.entity_count(), 7);
    assert!(world.is_alive(player));
    assert_eq!(world.resource::<Scoped>().unwrap().0, "b");
    assert_eq!(
        world
            .resource::<SceneManager>()
            .unwrap()
            .current()
            .unwrap()
            .as_str(),
        "b"
    );
    let events = world.events::<SceneChanged>().unwrap();
    assert_eq!(events.len(), 2);
}

#[test]
fn a_broken_scene_file_leaves_the_current_scene_alone() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let log = Rc::new(RefCell::new(Vec::new()));
    manager_with_scenes(&mut world, &log);
    switch(&mut world, "a").unwrap();
    assert!(matches!(
        switch(&mut world, "bad"),
        Err(SceneError::UnknownComponent(_))
    ));
    assert!(matches!(
        switch(&mut world, "nowhere"),
        Err(SceneError::UnknownScene(_))
    ));
    assert_eq!(world.entity_count(), 1);
    assert_eq!(log.borrow().len(), 1);
    assert_eq!(
        world
            .resource::<SceneManager>()
            .unwrap()
            .current()
            .unwrap()
            .as_str(),
        "a"
    );
}

#[test]
fn scoped_resources_disappear_unless_preserved() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let log = Rc::new(RefCell::new(Vec::new()));
    manager_with_scenes(&mut world, &log);
    switch(&mut world, "a").unwrap();
    // Switching to a code-only scene shows what survives the cleanup.
    world
        .resource_mut::<SceneManager>()
        .unwrap()
        .register("empty", SceneDescriptor::default())
        .unwrap();
    switch(&mut world, "empty").unwrap();
    assert!(!world.has_resource::<Scoped>());
    assert!(world.has_resource::<Kept>());
}

struct Chain;

impl Scene for Chain {
    fn enter(&mut self, context: &mut SceneContext) -> Result<(), SceneError> {
        context.switch_to("chain");
        Ok(())
    }
}

#[test]
fn chained_switches_are_capped() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    world
        .resource_mut::<SceneManager>()
        .unwrap()
        .register("chain", SceneDescriptor::code(Chain))
        .unwrap();
    assert!(matches!(
        switch(&mut world, "chain"),
        Err(SceneError::TooManySwitches(_))
    ));
}

#[test]
fn fades_switch_at_full_cover_and_then_clear() {
    let dir = asset_dir();
    let mut world = scene_world(dir.path());
    let log = Rc::new(RefCell::new(Vec::new()));
    manager_with_scenes(&mut world, &log);
    world
        .resource_mut::<SceneManager>()
        .unwrap()
        .request(
            "a",
            Transition::Fade {
                out: Duration::from_millis(100),
                into: Duration::from_millis(100),
                color: [0.0; 3],
            },
        )
        .unwrap();

    let start = std::time::Instant::now();
    let mut time = Time::new(start);
    let step = |world: &mut World, millis: u64, time: &mut Time, at: u64| {
        time.begin_frame(
            start + Duration::from_millis(at),
            Duration::from_millis(millis),
        )
        .unwrap();
        world.lend_resource(time, |world| crate::scene_system(world).unwrap());
    };
    step(&mut world, 50, &mut time, 50);
    let alpha = world
        .resource::<SceneManager>()
        .unwrap()
        .fade_color()
        .unwrap()[3];
    assert!((alpha - 0.5).abs() < 0.01, "alpha was {alpha}");
    assert_eq!(world.entity_count(), 0);

    step(&mut world, 50, &mut time, 100);
    assert_eq!(world.entity_count(), 1);
    assert_eq!(
        world
            .resource::<SceneManager>()
            .unwrap()
            .fade_color()
            .unwrap()[3],
        1.0
    );

    step(&mut world, 100, &mut time, 200);
    assert!(
        world
            .resource::<SceneManager>()
            .unwrap()
            .fade_color()
            .is_none()
    );
    assert!(!world.resource::<SceneManager>().unwrap().is_transitioning());
}
