use std::fs;

use rust_game_engine::{
    AssetManager, DataLoader, EventCursor, Prefab, PrefabRegistry, Transform2d, Vec2, World,
};

use super::*;

const SAMPLE: &str = r#"
[[items]]
id = "food.apple"
name = "Apple"
description = "A crunchy apple."
category = "food"
tags = ["edible", "fruit"]
max_stack = 20
sprite = { atlas = "sprites.toml", region = "flower" }
properties = { sell_price = 30, sweetness = 0.5, organic = true, origin = "orchard" }
[items.action]
kind = "consume"
effects = [
    { effect = "modify", stat = "energy", amount = 15.0 },
    { effect = "message", text = "Tasty!" },
]

[[items]]
id = "tool.hoe"
name = "Hoe"
category = "tool"
max_stack = 1
[items.action]
kind = "custom"
name = "till"

[[items]]
id = "gear.charm"
name = "Charm"
category = "equipment"
unique = true
max_stack = 1
[items.action]
kind = "equip"
slot = "neck"
"#;

fn registry() -> ItemRegistry {
    let mut registry = ItemRegistry::new();
    registry.load_toml_str(SAMPLE, "sample").unwrap();
    registry
}

#[test]
fn ids_are_validated_and_stable_text() {
    for good in ["apple", "food.apple", "a_1.b2"] {
        assert_eq!(ItemId::new(good).unwrap().as_str(), good);
    }
    for bad in ["", "Apple", "a b", ".a", "a.", "a..b", "a-b"] {
        assert!(
            matches!(ItemId::new(bad), Err(ItemError::InvalidId(_))),
            "{bad}"
        );
    }
}

#[test]
fn definitions_load_from_toml_with_every_field() {
    let registry = registry();
    assert_eq!(registry.len(), 3);
    let apple = registry.get("food.apple").unwrap();
    assert_eq!(apple.name, "Apple");
    assert_eq!(apple.description, "A crunchy apple.");
    assert_eq!(apple.category, ItemCategory::Food);
    assert!(apple.has_tag("edible") && apple.has_tag("fruit"));
    assert_eq!(apple.max_stack, 20);
    assert_eq!(apple.sprite.as_ref().unwrap().region, "flower");
    assert_eq!(apple.properties["sell_price"].as_int(), Some(30));
    assert_eq!(apple.properties["sweetness"].as_float(), Some(0.5));
    assert_eq!(apple.properties["organic"].as_bool(), Some(true));
    assert_eq!(apple.properties["origin"].as_text(), Some("orchard"));
    assert_eq!(apple.action.as_ref().unwrap().effects().len(), 2);
    // Defaults: stack of 99, Misc category, no action.
    let mut registry = ItemRegistry::new();
    registry
        .load_toml_str("[[items]]\nid = \"rock\"\nname = \"Rock\"", "inline")
        .unwrap();
    let rock = registry.get("rock").unwrap();
    assert_eq!((rock.max_stack, rock.category), (99, ItemCategory::Misc));
    assert!(rock.action.is_none());
}

#[test]
fn registry_can_be_queried_by_category_and_tag() {
    let registry = registry();
    let tools: Vec<_> = registry.in_category(ItemCategory::Tool).collect();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].id.as_str(), "tool.hoe");
    assert_eq!(registry.with_tag("fruit").count(), 1);
    assert!(registry.contains("gear.charm") && !registry.contains("nope"));
}

#[test]
fn invalid_definitions_are_rejected() {
    let ok = || ItemDefinition::new("a", "A").unwrap();
    let cases = [
        ItemDefinition {
            name: " ".into(),
            ..ok()
        },
        ItemDefinition {
            max_stack: 0,
            ..ok()
        },
        ItemDefinition {
            unique: true,
            max_stack: 5,
            ..ok()
        },
        ok().with_tag("Bad Tag"),
        ok().with_property("x", f64::NAN),
        ok().with_action(ItemAction::Place {
            prefab: String::new(),
        }),
        ok().with_action(ItemAction::Equip {
            slot: String::new(),
        }),
        ok().with_action(ItemAction::Custom {
            name: "place".into(),
            effects: vec![],
        }),
        ok().with_action(ItemAction::Consume {
            effects: vec![ItemEffect::Modify {
                stat: "hp".into(),
                amount: f32::INFINITY,
            }],
        }),
    ];
    for case in cases {
        assert!(
            matches!(case.validate(), Err(ItemError::Invalid { .. })),
            "{case:?}"
        );
    }
}

#[test]
fn loading_is_all_or_nothing_and_rejects_duplicates() {
    let mut registry = registry();
    let before = registry.len();
    let text =
        "[[items]]\nid = \"new\"\nname = \"New\"\n[[items]]\nid = \"food.apple\"\nname = \"Again\"";
    assert!(matches!(
        registry.load_toml_str(text, "dup"),
        Err(ItemError::Duplicate(_))
    ));
    assert_eq!(registry.len(), before);
    // Bad id inside a file is a parse error, and unknown keys are caught.
    for text in [
        "[[items]]\nid = \"Bad\"\nname = \"x\"",
        "[[items]]\nid = \"x\"\nname = \"x\"\nbogus = 1",
        "[[items]]\nid = \"x\"\nname = \"\"",
    ] {
        assert!(registry.load_toml_str(text, "bad").is_err(), "{text}");
    }
    assert_eq!(registry.len(), before);
    assert!(matches!(
        registry.register(ItemDefinition::new("tool.hoe", "Again").unwrap()),
        Err(ItemError::Duplicate(_))
    ));
}

#[test]
fn files_load_from_disk_and_missing_files_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("items.toml");
    fs::write(&path, SAMPLE).unwrap();
    let mut registry = ItemRegistry::new();
    assert_eq!(registry.load_file(&path).unwrap(), 3);
    assert!(matches!(
        registry.load_file(dir.path().join("missing.toml")),
        Err(ItemError::Read { .. })
    ));
}

#[test]
fn sprite_and_prefab_references_can_be_validated() {
    let mut registry = registry();
    assert!(registry.validate_sprites(|s| s.region == "flower").is_ok());
    assert!(matches!(
        registry.validate_sprites(|_| false),
        Err(ItemError::UnknownSprite { .. })
    ));
    registry
        .register(
            ItemDefinition::new("pot", "Pot")
                .unwrap()
                .with_action(ItemAction::Place {
                    prefab: "prefabs/pot.toml".into(),
                }),
        )
        .unwrap();
    assert!(
        registry
            .validate_prefabs(|p| p == "prefabs/pot.toml")
            .is_ok()
    );
    assert!(matches!(
        registry.validate_prefabs(|_| false),
        Err(ItemError::UnknownPrefab { .. })
    ));
}

#[test]
fn the_shipped_item_file_is_valid_and_uses_real_regions() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/");
    let mut registry = ItemRegistry::new();
    registry.load_file(format!("{root}items.toml")).unwrap();
    assert!(!registry.is_empty());
    let atlas: toml::Table = fs::read_to_string(format!("{root}sprites.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let regions = atlas["regions"].as_table().unwrap();
    registry
        .validate_sprites(|s| s.atlas == "sprites.toml" && regions.contains_key(&s.region))
        .unwrap();
    registry
        .validate_prefabs(|p| std::path::Path::new(&format!("{root}{p}")).exists())
        .unwrap();
}

#[test]
fn stacks_enforce_quantities_and_unique_ids() {
    let registry = registry();
    let stack = registry.create_stack("food.apple", 5).unwrap();
    assert_eq!((stack.item().as_str(), stack.quantity()), ("food.apple", 5));
    assert!(stack.unique_id().is_none());
    for quantity in [0, 21] {
        assert!(matches!(
            registry.create_stack("food.apple", quantity),
            Err(ItemError::InvalidQuantity { .. })
        ));
    }
    assert!(matches!(
        registry.create_stack("nope", 1),
        Err(ItemError::UnknownItem(_))
    ));
    let a = registry.create_stack("gear.charm", 1).unwrap();
    let b = registry.create_stack("gear.charm", 1).unwrap();
    assert_ne!(a.unique_id(), b.unique_id());
    assert_ne!(a, b);
}

#[test]
fn stacks_merge_up_to_the_limit_and_return_the_rest() {
    let registry = registry();
    let mut a = registry.create_stack("food.apple", 15).unwrap();
    let b = registry.create_stack("food.apple", 10).unwrap();
    assert_eq!(a.space_left(&registry), 5);
    let leftover = a.merge(b, &registry).unwrap().unwrap();
    assert_eq!((a.quantity(), leftover.quantity()), (20, 5));
    let small = registry.create_stack("food.apple", 1).unwrap();
    assert!(a.merge(small, &registry).unwrap().is_some());
}

#[test]
fn stacks_with_different_metadata_or_non_stackable_items_do_not_merge() {
    let registry = registry();
    let plain = registry.create_stack("food.apple", 1).unwrap();
    let mut rotten = registry.create_stack("food.apple", 1).unwrap();
    rotten.set_metadata("rotten", true);
    assert!(!plain.can_stack_with(&rotten, &registry));
    let mut target = plain.clone();
    assert!(matches!(
        target.merge(rotten, &registry),
        Err(ItemError::CannotStack(_))
    ));
    let hoe = registry.create_stack("tool.hoe", 1).unwrap();
    assert!(!hoe.can_stack_with(&hoe.clone(), &registry));
    let charm = registry.create_stack("gear.charm", 1).unwrap();
    assert!(!charm.can_stack_with(&charm.clone(), &registry));
}

#[test]
fn stacks_split_but_unique_items_do_not() {
    let registry = registry();
    let mut stack = registry.create_stack("food.apple", 10).unwrap();
    let part = stack.split(4).unwrap();
    assert_eq!((stack.quantity(), part.quantity()), (6, 4));
    assert!(stack.split(0).is_err() && stack.split(7).is_err());
    let mut charm = registry.create_stack("gear.charm", 1).unwrap();
    assert!(matches!(charm.split(1), Err(ItemError::CannotSplit(_))));
}

#[test]
fn stacks_survive_a_save_round_trip() {
    let registry = registry();
    let mut stack = registry.create_stack("gear.charm", 1).unwrap();
    stack.set_metadata("durability", 80_i64);
    stack.set_metadata("name", "Lucky");
    let text = toml::to_string(&stack).unwrap();
    let back: ItemStack = toml::from_str(&text).unwrap();
    assert_eq!(back, stack);
}

// A world with the item resources and one user entity.
fn world_with(registry: ItemRegistry) -> (World, rust_game_engine::Entity) {
    let mut world = World::new();
    behavior::install(&mut world, registry);
    let user = world.spawn().unwrap();
    (world, user)
}

fn events<E: Clone + 'static>(world: &World) -> Vec<E> {
    let mut cursor = EventCursor::<E>::new();
    world
        .events::<E>()
        .unwrap()
        .read(&mut cursor)
        .cloned()
        .collect()
}

#[test]
fn consumables_apply_effects_and_use_up_one_item() {
    let registry = registry();
    let mut stack = registry.create_stack("food.apple", 2).unwrap();
    let (mut world, user) = world_with(registry);
    let result = use_item(&mut world, user, &mut stack, None).unwrap();
    assert!(result.consumed);
    assert_eq!(stack.quantity(), 1);
    let effects = events::<ItemEffectApplied>(&world);
    assert_eq!(effects.len(), 2);
    assert_eq!(
        effects[0].effect,
        ItemEffect::Modify {
            stat: "energy".into(),
            amount: 15.0
        }
    );
    let used = events::<ItemUsed>(&world);
    assert_eq!(used.len(), 1);
    assert!(used[0].consumed);
}

#[test]
fn invalid_uses_are_refused_without_changing_anything() {
    let registry = registry();
    let mut rock_registry = registry.clone();
    rock_registry
        .register(ItemDefinition::new("rock", "Rock").unwrap())
        .unwrap();
    let mut rock = rock_registry.create_stack("rock", 1).unwrap();
    let mut apple = registry.create_stack("food.apple", 1).unwrap();
    let mut hoe = registry.create_stack("tool.hoe", 1).unwrap();
    let (mut world, user) = world_with(rock_registry);

    assert!(matches!(
        use_item(&mut world, user, &mut rock, None),
        Err(ItemUseError::NotUsable(_))
    ));
    // The hoe's custom action has no handler yet.
    assert!(matches!(
        use_item(&mut world, user, &mut hoe, None),
        Err(ItemUseError::NoHandler(_))
    ));
    let ghost = {
        let entity = world.spawn().unwrap();
        world.despawn(entity).unwrap();
        entity
    };
    assert!(matches!(
        use_item(&mut world, ghost, &mut apple, None),
        Err(ItemUseError::UserMissing(_))
    ));
    let mut empty = apple.split(1).unwrap();
    empty.take_one();
    assert!(matches!(
        use_item(&mut world, user, &mut empty, None),
        Err(ItemUseError::EmptyStack)
    ));
    assert_eq!(rock.quantity(), 1);
    assert!(events::<ItemUsed>(&world).is_empty());
}

#[test]
fn custom_handlers_validate_apply_and_can_keep_the_item() {
    struct Till;
    impl ItemHandler for Till {
        fn validate(&self, request: &UseRequest, _: &World) -> Result<(), ItemUseError> {
            match request.target {
                Some(spot) if spot.x >= 0.0 => Ok(()),
                Some(_) => Err(ItemUseError::Rejected("not farmland".into())),
                None => Err(ItemUseError::TargetRequired),
            }
        }

        fn apply(&self, _: &UseRequest, _: &mut World) -> Result<UseResult, ItemUseError> {
            // A tool is not used up.
            Ok(UseResult::default())
        }
    }

    let registry = registry();
    let mut hoe = registry.create_stack("tool.hoe", 1).unwrap();
    let (mut world, user) = world_with(registry);
    world
        .resource_mut::<ItemBehaviors>()
        .unwrap()
        .register("till", Till)
        .unwrap();
    assert!(matches!(
        world
            .resource_mut::<ItemBehaviors>()
            .unwrap()
            .register("till", Till),
        Err(ItemUseError::DuplicateHandler(_))
    ));

    assert!(matches!(
        use_item(&mut world, user, &mut hoe, None),
        Err(ItemUseError::TargetRequired)
    ));
    let bad = Some(Vec2::new(-1.0, 0.0));
    assert!(matches!(
        can_use_item(&world, user, &hoe, bad),
        Err(ItemUseError::Rejected(_))
    ));
    let good = Some(Vec2::new(1.0, 0.0));
    assert!(can_use_item(&world, user, &hoe, good).is_ok());
    let result = use_item(&mut world, user, &mut hoe, good).unwrap();
    assert!(!result.consumed);
    assert_eq!(hoe.quantity(), 1);
}

#[test]
fn equipping_moves_one_item_and_returns_the_previous_one() {
    let mut registry = registry();
    registry
        .register(
            ItemDefinition::new("gear.ring", "Ring")
                .unwrap()
                .with_action(ItemAction::Equip {
                    slot: "neck".into(),
                }),
        )
        .unwrap();
    let mut charm = registry.create_stack("gear.charm", 1).unwrap();
    let charm_id = charm.unique_id();
    let mut rings = registry.create_stack("gear.ring", 3).unwrap();
    let (mut world, user) = world_with(registry);

    let first = use_item(&mut world, user, &mut charm, None).unwrap();
    assert!(first.consumed && first.returned.is_none());
    assert!(charm.is_empty());
    let worn = world.get::<Equipment>(user).unwrap().get("neck").unwrap();
    assert_eq!(worn.unique_id(), charm_id);

    // Equipping from a stack of three takes one and swaps out the charm.
    let second = use_item(&mut world, user, &mut rings, None).unwrap();
    assert_eq!(rings.quantity(), 2);
    assert_eq!(second.returned.unwrap().unique_id(), charm_id);
    let equipment = world.get::<Equipment>(user).unwrap();
    assert_eq!(equipment.get("neck").unwrap().item().as_str(), "gear.ring");
    assert_eq!(equipment.iter().count(), 1);
    assert_eq!(events::<ItemEquipped>(&world).len(), 2);
    assert!(
        world
            .get_mut::<Equipment>(user)
            .unwrap()
            .unequip("neck")
            .is_some()
    );
}

#[test]
fn placeables_spawn_their_prefab_at_the_target_unless_blocked() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("prefabs")).unwrap();
    fs::write(
        dir.path().join("prefabs/pot.toml"),
        "[components.transform]\nposition = [0.0, 0.0]\n",
    )
    .unwrap();

    let mut registry = registry();
    registry
        .register(
            ItemDefinition::new("pot", "Pot")
                .unwrap()
                .with_action(ItemAction::Place {
                    prefab: "prefabs/pot.toml".into(),
                }),
        )
        .unwrap();
    let mut pots = registry.create_stack("pot", 2).unwrap();
    let (mut world, user) = world_with(registry);
    let mut assets = AssetManager::new(dir.path());
    assets.register_loader(DataLoader::<Prefab>::new());
    world.insert_resource(assets);
    world.insert_resource(PrefabRegistry::with_builtins());

    assert!(matches!(
        use_item(&mut world, user, &mut pots, None),
        Err(ItemUseError::TargetRequired)
    ));

    world
        .resource_mut::<PlacementRules>()
        .unwrap()
        .add(|_, spot| spot.x < 100.0);
    let blocked = Some(Vec2::new(150.0, 0.0));
    assert!(matches!(
        use_item(&mut world, user, &mut pots, blocked),
        Err(ItemUseError::Rejected(_))
    ));
    assert_eq!(pots.quantity(), 2);

    let spot = Some(Vec2::new(32.0, 48.0));
    let before = world.entity_count();
    use_item(&mut world, user, &mut pots, spot).unwrap();
    assert_eq!((pots.quantity(), world.entity_count()), (1, before + 1));
    let placed = events::<ItemPlaced>(&world);
    assert_eq!(placed.len(), 1);
    let transform = world.get::<Transform2d>(placed[0].entity).unwrap();
    assert_eq!(transform.position, Vec2::new(32.0, 48.0));
}
