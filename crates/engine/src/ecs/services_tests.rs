//! Tests for resources, events, and deferred commands.

use super::*;

#[derive(Debug, Clone, PartialEq)]
struct Score(u32);
#[derive(Debug, PartialEq)]
struct Gravity(f32);
#[derive(Debug, Clone, Copy, PartialEq)]
struct Health(i32);
impl Component for Health {}
impl Component for Score {}

#[derive(Debug, PartialEq)]
struct Hit(u32);

#[test]
fn resources_are_typed_and_replaceable() {
    let mut world = World::new();
    assert!(!world.has_resource::<Score>());
    assert_eq!(
        world.resource::<Score>().unwrap_err(),
        ResourceError::Missing(std::any::type_name::<Score>())
    );
    assert_eq!(world.insert_resource(Score(1)), None);
    world.insert_resource(Gravity(9.8));
    assert_eq!(world.insert_resource(Score(2)), Some(Score(1)));
    world.resource_mut::<Score>().unwrap().0 += 5;
    assert_eq!(*world.resource::<Score>().unwrap(), Score(7));
    assert_eq!(world.remove_resource::<Score>(), Some(Score(7)));
    assert!(!world.has_resource::<Score>());
    assert!(world.has_resource::<Gravity>());
}

#[test]
fn conflicting_resource_borrows_are_errors_not_panics() {
    let mut world = World::new();
    world.insert_resource(Score(0));
    world.insert_resource(Gravity(1.0));
    let first = world.resource::<Score>().unwrap();
    let second = world.resource::<Score>().unwrap();
    assert!(matches!(
        world.resource_mut::<Score>(),
        Err(ResourceError::Borrowed(_))
    ));
    // A different resource is independent.
    world.resource_mut::<Gravity>().unwrap().0 = 2.0;
    drop((first, second));
    let writer = world.resource_mut::<Score>().unwrap();
    assert!(matches!(
        world.resource::<Score>(),
        Err(ResourceError::Borrowed(_))
    ));
    drop(writer);
    assert!(world.resource::<Score>().is_ok());
}

#[test]
fn resource_scope_gives_exclusive_access_to_the_world_too() {
    let mut world = World::new();
    world.insert_resource(Score(0));
    let entity = world.spawn().unwrap();
    world
        .resource_scope::<Score, _>(|world, score| {
            score.0 = 10;
            world.insert(entity, Health(3)).unwrap();
            // The resource is out of the world while the scope runs.
            assert!(!world.has_resource::<Score>());
        })
        .unwrap();
    assert_eq!(world.resource::<Score>().unwrap().0, 10);
    assert_eq!(world.get::<Health>(entity), Some(&Health(3)));
    assert!(matches!(
        world.resource_scope::<Gravity, _>(|_, _| ()),
        Err(ResourceError::Missing(_))
    ));
}

#[test]
fn lent_resources_write_changes_back_and_disappear_afterwards() {
    let mut world = World::new();
    let mut outside = Score(1);
    world.lend_resource(&mut outside, |world| {
        world.resource_mut::<Score>().unwrap().0 += 1;
    });
    assert_eq!(outside, Score(2));
    assert!(!world.has_resource::<Score>());

    // A resource inserted beforehand is restored, not replaced.
    world.insert_resource(Score(100));
    world.lend_resource(&mut outside, |world| {
        assert_eq!(world.resource::<Score>().unwrap().0, 2);
    });
    assert_eq!(world.resource::<Score>().unwrap().0, 100);
}

#[test]
fn events_reach_every_cursor_once() {
    let mut world = World::new();
    world.register_event::<Hit>();
    assert!(matches!(
        world.send_event(Score(0)),
        Err(ResourceError::Missing(_))
    ));
    let (mut a, mut b) = (EventCursor::<Hit>::new(), EventCursor::<Hit>::new());
    world.send_event(Hit(1)).unwrap();
    world.send_event(Hit(2)).unwrap();
    let events = world.events::<Hit>().unwrap();
    assert_eq!(events.read(&mut a).collect::<Vec<_>>(), [&Hit(1), &Hit(2)]);
    assert_eq!(events.read(&mut a).count(), 0);
    assert_eq!(events.read(&mut b).count(), 2);
    drop(events);

    world.send_event(Hit(3)).unwrap();
    let events = world.events::<Hit>().unwrap();
    assert_eq!(events.read(&mut a).collect::<Vec<_>>(), [&Hit(3)]);
    assert_eq!(events.len(), 3);
}

#[test]
fn events_expire_after_two_updates_and_late_readers_skip_them() {
    let mut world = World::new();
    world.register_event::<Hit>();
    let mut late = EventCursor::<Hit>::new();
    let mut punctual = EventCursor::<Hit>::new();
    world.send_event(Hit(1)).unwrap();
    world.update_events();
    world.send_event(Hit(2)).unwrap();
    // After one update the first event is still readable.
    assert_eq!(world.events::<Hit>().unwrap().len(), 2);
    assert_eq!(
        world.events::<Hit>().unwrap().read(&mut punctual).count(),
        2
    );
    world.update_events();
    // The second update discarded Hit(1); Hit(2) is still alive.
    let events = world.events::<Hit>().unwrap();
    assert_eq!(events.iter().collect::<Vec<_>>(), [&Hit(2)]);
    assert_eq!(events.read(&mut late).collect::<Vec<_>>(), [&Hit(2)]);
    assert_eq!(events.read(&mut punctual).count(), 0);
    drop(events);
    world.update_events();
    assert!(world.events::<Hit>().unwrap().is_empty());

    world.send_event(Hit(9)).unwrap();
    let mut fresh = world.events::<Hit>().unwrap().cursor_at_end();
    world.send_event(Hit(10)).unwrap();
    assert_eq!(
        world
            .events::<Hit>()
            .unwrap()
            .read(&mut fresh)
            .collect::<Vec<_>>(),
        [&Hit(10)]
    );
    world.events::<Hit>().unwrap();
    world.resource_mut::<Events<Hit>>().unwrap().clear();
    assert!(world.events::<Hit>().unwrap().is_empty());
}

#[test]
fn commands_apply_in_order_and_spawned_entities_can_be_configured() {
    let mut world = World::new();
    let doomed = world.spawn().unwrap();
    world.insert(doomed, Health(1)).unwrap();
    let kept = world.spawn().unwrap();

    let mut buffer = CommandBuffer::new();
    buffer.spawn().insert(Health(10)).insert(Score(5));
    buffer.entity(kept).insert(Health(2));
    buffer.entity(doomed).despawn();
    buffer.entity(kept).remove::<Health>();
    buffer.push(|world: &mut World| world.spawn().map(|_| ()));
    assert_eq!(buffer.len(), 7);
    // Nothing happens until the buffer is applied.
    assert_eq!(world.entity_count(), 2);

    assert_eq!(buffer.apply(&mut world).unwrap(), 7);
    assert!(!world.is_alive(doomed));
    assert!(!world.has::<Health>(kept));
    assert_eq!(world.entity_count(), 3);
    let mut found = Vec::new();
    world
        .query::<(&Health, &Score)>(|_, (health, score)| found.push((*health, score.clone())))
        .unwrap();
    assert_eq!(found, [(Health(10), Score(5))]);
}

#[test]
fn failed_commands_are_reported_without_stopping_the_rest() {
    let mut world = World::new();
    let gone = world.spawn().unwrap();
    world.despawn(gone).unwrap();
    let mut buffer = CommandBuffer::new();
    buffer.entity(gone).insert(Health(1));
    buffer.spawn().insert(Health(2));
    let error = buffer.apply(&mut world).unwrap_err();
    assert_eq!((error.applied, error.failures.len()), (2, 1));
    assert!(error.to_string().contains("1 deferred command"));
    assert_eq!(world.count::<Health>(), 1);
}

#[test]
fn the_worlds_queue_can_be_filled_while_a_query_runs() {
    let mut world = World::new();
    for hp in [1, 0, 3, 0] {
        let entity = world.spawn().unwrap();
        world.insert(entity, Health(hp)).unwrap();
    }
    world
        .query::<&Health>(|entity, health| {
            if health.0 == 0 {
                world.commands().unwrap().entity(entity).despawn();
            }
        })
        .unwrap();
    assert_eq!(world.entity_count(), 4);
    assert_eq!(world.apply_commands().unwrap(), 2);
    assert_eq!(world.entity_count(), 2);
    assert_eq!(world.apply_commands().unwrap(), 0);
}
