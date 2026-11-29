use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Position(i32);
#[derive(Debug, Clone, Copy, PartialEq)]
struct Velocity(i32);
#[derive(Debug, PartialEq)]
struct Name(&'static str);
struct Frozen;
struct Unused;
impl Component for Unused {}

impl Component for Position {}
impl Component for Velocity {}
impl Component for Name {}
impl Component for Frozen {}

#[test]
fn entities_recycle_indices_with_new_generations() {
    let mut world = World::new();
    let first = world.spawn().unwrap();
    let second = world.spawn().unwrap();
    assert_ne!(first, second);
    world.despawn(first).unwrap();
    assert!(!world.is_alive(first));
    assert!(world.is_alive(second));

    let reused = world.spawn().unwrap();
    assert_eq!(reused.index(), first.index());
    assert_eq!(reused.generation(), first.generation() + 1);
    assert_ne!(reused, first);
    assert_eq!(world.entity_count(), 2);
}

#[test]
fn stale_handles_are_detected_and_never_reach_new_entities() {
    let mut world = World::new();
    let old = world.spawn().unwrap();
    world.insert(old, Position(1)).unwrap();
    world.despawn(old).unwrap();
    let new = world.spawn().unwrap();
    world.insert(new, Position(2)).unwrap();

    assert!(world.get::<Position>(old).is_none());
    assert!(!world.has::<Position>(old));
    assert_eq!(world.get::<Position>(new), Some(&Position(2)));
    assert!(matches!(
        world.insert(old, Position(3)),
        Err(EcsError::InvalidEntity(e)) if e == old
    ));
    assert!(matches!(
        world.remove::<Position>(old),
        Err(EcsError::InvalidEntity(_))
    ));
    assert!(matches!(
        world.despawn(old),
        Err(EcsError::InvalidEntity(_))
    ));
    assert_eq!(world.get::<Position>(new), Some(&Position(2)));
}

#[test]
fn a_slot_with_an_exhausted_generation_is_retired() {
    let mut entities = Entities::new();
    let mut entity = entities.allocate().unwrap();
    entities.slots[0].generation = u32::MAX;
    entity.generation = u32::MAX;
    assert!(entities.free(entity));
    assert!(!entities.is_alive(entity));
    // The retired slot is not reused, so a new entity gets a new index.
    assert_eq!(entities.allocate().unwrap().index(), 1);
}

#[test]
fn components_can_be_inserted_replaced_read_and_removed() {
    let mut world = World::new();
    let entity = world.spawn().unwrap();
    assert_eq!(world.insert(entity, Position(1)).unwrap(), None);
    assert_eq!(
        world.insert(entity, Position(2)).unwrap(),
        Some(Position(1))
    );
    world.get_mut::<Position>(entity).unwrap().0 += 5;
    assert_eq!(world.get::<Position>(entity), Some(&Position(7)));
    assert!(world.has::<Position>(entity));
    assert_eq!(world.remove::<Position>(entity).unwrap(), Some(Position(7)));
    assert_eq!(world.remove::<Position>(entity).unwrap(), None);
    assert_eq!(world.remove::<Velocity>(entity).unwrap(), None);
    assert!(!world.has::<Position>(entity));
}

#[test]
fn despawning_removes_components_from_every_storage() {
    let mut world = World::new();
    let a = world.spawn().unwrap();
    let b = world.spawn().unwrap();
    for entity in [a, b] {
        world.insert(entity, Position(1)).unwrap();
        world.insert(entity, Velocity(1)).unwrap();
    }
    world.despawn(a).unwrap();
    assert_eq!(world.count::<Position>(), 1);
    assert_eq!(world.count::<Velocity>(), 1);
    // The survivor must still be reachable after the swap-remove.
    assert_eq!(world.get::<Velocity>(b), Some(&Velocity(1)));
}

#[test]
fn registry_tracks_types_and_erased_storage_reports_lengths() {
    let mut world = World::new();
    assert!(!world.registry().is_registered::<Position>());
    world.register::<Velocity>();
    let entity = world.spawn().unwrap();
    world.insert(entity, Position(0)).unwrap();
    assert!(world.registry().is_registered::<Position>());
    assert!(world.registry().is_registered::<Velocity>());
    assert_eq!(world.registry().names().len(), 2);
    assert_eq!(world.count::<Velocity>(), 0);
}

#[test]
fn sparse_set_keeps_indices_consistent_through_removals() {
    let mut world = World::new();
    let entities: Vec<_> = (0..5).map(|_| world.spawn().unwrap()).collect();
    for (i, entity) in entities.iter().enumerate() {
        world.insert(*entity, Position(i as i32)).unwrap();
    }
    world.remove::<Position>(entities[1]).unwrap();
    world.remove::<Position>(entities[4]).unwrap();
    world.remove::<Position>(entities[0]).unwrap();
    for (i, entity) in entities.iter().enumerate() {
        let expected = matches!(i, 2 | 3).then_some(Position(i as i32));
        assert_eq!(world.get::<Position>(*entity).copied(), expected);
    }
    assert_eq!(world.count::<Position>(), 2);
}

fn sample_world() -> (World, [Entity; 4]) {
    let mut world = World::new();
    let e = [(); 4].map(|_| world.spawn().unwrap());
    world.insert(e[0], Position(0)).unwrap();
    world.insert(e[0], Velocity(10)).unwrap();
    world.insert(e[1], Position(1)).unwrap();
    world.insert(e[2], Position(2)).unwrap();
    world.insert(e[2], Velocity(20)).unwrap();
    world.insert(e[2], Frozen).unwrap();
    world.insert(e[3], Name("bystander")).unwrap();
    (world, e)
}

#[test]
fn queries_match_one_or_several_components() {
    let (world, e) = sample_world();
    let mut single = Vec::new();
    world
        .query::<&Position>(|entity, position| single.push((entity, position.0)))
        .unwrap();
    single.sort();
    assert_eq!(single, [(e[0], 0), (e[1], 1), (e[2], 2)]);

    let mut both = Vec::new();
    world
        .query::<(&Position, &Velocity)>(|entity, (p, v)| both.push((entity, p.0 + v.0)))
        .unwrap();
    both.sort();
    assert_eq!(both, [(e[0], 10), (e[2], 22)]);

    // A type that was never registered matches nothing instead of failing.
    let mut none = 0;
    world.query::<&Unused>(|_, _| none += 1).unwrap();
    assert_eq!(none, 0);
}

#[test]
fn mutable_queries_edit_components() {
    let (mut world, e) = sample_world();
    world
        .query_mut::<(&mut Position, &Velocity)>(|_, (position, velocity)| {
            position.0 += velocity.0;
        })
        .unwrap();
    assert_eq!(world.get::<Position>(e[0]), Some(&Position(10)));
    assert_eq!(world.get::<Position>(e[1]), Some(&Position(1)));
    assert_eq!(world.get::<Position>(e[2]), Some(&Position(22)));

    // Two different components may both be written at once.
    world
        .query_mut::<(&mut Position, &mut Velocity)>(|_, (p, v)| {
            std::mem::swap(&mut p.0, &mut v.0);
        })
        .unwrap();
    assert_eq!(world.get::<Velocity>(e[0]), Some(&Velocity(10)));
    assert_eq!(world.get::<Position>(e[0]), Some(&Position(10)));
}

#[test]
fn optional_components_and_filters() {
    let (mut world, e) = sample_world();
    let mut seen = Vec::new();
    world
        .query::<(&Position, Option<&Velocity>)>(|entity, (_, velocity)| {
            seen.push((entity, velocity.map(|v| v.0)));
        })
        .unwrap();
    seen.sort();
    assert_eq!(seen, [(e[0], Some(10)), (e[1], None), (e[2], Some(20))]);

    let mut unfrozen = Vec::new();
    world
        .query::<(&Position, Without<Frozen>)>(|entity, _| unfrozen.push(entity))
        .unwrap();
    unfrozen.sort();
    assert_eq!(unfrozen, [e[0], e[1]]);

    let mut frozen = Vec::new();
    world
        .query::<(With<Frozen>, &Velocity)>(|entity, _| frozen.push(entity))
        .unwrap();
    assert_eq!(frozen, [e[2]]);

    // Optional mutable access edits only entities that have the component.
    world
        .query_mut::<(&Position, Option<&mut Velocity>)>(|_, (_, velocity)| {
            if let Some(velocity) = velocity {
                velocity.0 += 1;
            }
        })
        .unwrap();
    assert_eq!(world.get::<Velocity>(e[0]), Some(&Velocity(11)));
    assert_eq!(world.get::<Position>(e[1]), Some(&Position(1)));

    // A query of only optional parts visits every living entity.
    let mut all = 0;
    world.query::<Option<&Name>>(|_, _| all += 1).unwrap();
    assert_eq!(all, 4);
}

#[test]
fn conflicting_access_is_rejected_before_running() {
    let (mut world, _) = sample_world();
    let mut ran = false;
    assert!(matches!(
        world.query_mut::<(&mut Position, &Position)>(|_, _| ran = true),
        Err(EcsError::QueryConflict(_))
    ));
    assert!(matches!(
        world.query_mut::<(&mut Position, &mut Position)>(|_, _| ran = true),
        Err(EcsError::QueryConflict(_))
    ));
    assert!(matches!(
        world.query_mut::<(&mut Position, With<Position>)>(|_, _| ran = true),
        Err(EcsError::QueryConflict(_))
    ));
    assert!(!ran);
    // Reading the same component twice is harmless.
    world
        .query_mut::<(&Position, &Position)>(|_, _| ran = true)
        .unwrap();
    assert!(ran);
}

#[test]
fn single_entity_queries_report_missing_components_and_stale_handles() {
    let (mut world, e) = sample_world();
    let sum = world
        .query_one::<(&Position, &Velocity), _>(e[0], |(p, v)| p.0 + v.0)
        .unwrap();
    assert_eq!(sum, Some(10));
    let missing = world
        .query_one::<(&Position, &Velocity), _>(e[1], |_| ())
        .unwrap();
    assert_eq!(missing, None);
    world
        .query_one_mut::<&mut Position, _>(e[1], |p| p.0 = 99)
        .unwrap();
    assert_eq!(world.get::<Position>(e[1]), Some(&Position(99)));

    world.despawn(e[1]).unwrap();
    assert!(matches!(
        world.query_one::<&Position, _>(e[1], |_| ()),
        Err(EcsError::InvalidEntity(_))
    ));
}
