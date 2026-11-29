use super::*;
use crate::{Texture, sprite::TextureData};
use std::sync::Arc;

fn sprite() -> Sprite {
    Sprite::new(Texture {
        data: Arc::new(TextureData {
            size: [1, 1],
            pixels: vec![255; 4],
        }),
    })
}

fn object(world: &mut World) -> Entity {
    world.spawn_object(Transform2d::default()).unwrap()
}

fn set_transform(world: &mut World, id: Entity, position: Vec2, rotation: f32, scale: Vec2) {
    world
        .set_transform(
            id,
            Transform2d {
                position,
                rotation,
                scale,
            },
        )
        .unwrap();
}

#[test]
fn create_lookup_reparent_cycle_and_subtree_destruction() {
    let mut world = World::new();
    let root = object(&mut world);
    let child = object(&mut world);
    let grandchild = object(&mut world);
    let other = object(&mut world);
    set_transform(&mut world, child, Vec2::new(2.0, 3.0), 0.0, Vec2::ONE);
    world.set_parent(child, Some(root)).unwrap();
    world.set_parent(grandchild, Some(child)).unwrap();
    assert_eq!(world.children(root), &[child]);
    assert!(matches!(
        world.set_parent(root, Some(grandchild)),
        Err(ObjectError::HierarchyCycle)
    ));
    assert_eq!(world.parent(root), None);
    world.set_parent(child, Some(other)).unwrap();
    assert!(world.children(root).is_empty());
    assert_eq!(
        world.get::<Transform2d>(child).unwrap().position,
        Vec2::new(2.0, 3.0)
    );
    assert_eq!(world.destroy(other).unwrap(), 3);
    assert!(!world.is_alive(child));
    assert!(!world.is_alive(grandchild));
    assert!(matches!(
        world.destroy(child),
        Err(ObjectError::Ecs(EcsError::InvalidEntity(_)))
    ));
    // The destroyed slot is reused, but the stale handle stays invalid.
    let replacement = object(&mut world);
    assert_ne!(replacement, child);
    assert!(matches!(
        world.set_parent(root, Some(child)),
        Err(ObjectError::Ecs(EcsError::InvalidEntity(_)))
    ));
    assert_eq!(world.parent(root), None);
}

#[test]
fn world_transform_composes_nested_nonuniform_scales_and_rotation() {
    let mut world = World::new();
    let parent = object(&mut world);
    let child = object(&mut world);
    world.set_parent(child, Some(parent)).unwrap();
    set_transform(
        &mut world,
        parent,
        Vec2::new(10.0, 5.0),
        std::f32::consts::FRAC_PI_2,
        Vec2::new(2.0, 1.0),
    );
    set_transform(
        &mut world,
        child,
        Vec2::new(1.0, 0.0),
        std::f32::consts::FRAC_PI_2,
        Vec2::ONE,
    );
    let matrix = world.world_transform(child).unwrap();
    let origin = matrix.transform_point3(glam::Vec3::ZERO).truncate();
    let x_axis = matrix.transform_vector3(glam::Vec3::X).truncate();
    let y_axis = matrix.transform_vector3(glam::Vec3::Y).truncate();
    assert!(origin.abs_diff_eq(Vec2::new(10.0, 7.0), 0.0001));
    assert!(x_axis.abs_diff_eq(Vec2::new(-1.0, 0.0), 0.0001));
    assert!(y_axis.abs_diff_eq(Vec2::new(0.0, -2.0), 0.0001));
    world.set_parent(child, None).unwrap();
    assert!(
        world
            .world_transform(child)
            .unwrap()
            .transform_point3(glam::Vec3::ZERO)
            .truncate()
            .abs_diff_eq(Vec2::X, 0.0001)
    );
}

#[test]
fn hidden_parents_hide_descendants_and_invalid_changes_are_atomic() {
    let mut world = World::new();
    let parent = object(&mut world);
    let child = object(&mut world);
    world.set_parent(child, Some(parent)).unwrap();
    world.set_sprite(child, sprite()).unwrap();
    world.set_visible(parent, false).unwrap();
    assert!(!world.world_visible(child).unwrap());
    assert_eq!(world.draw_sprites(&mut RenderScene::default()).unwrap(), 0);
    world.set_visible(parent, true).unwrap();
    assert!(world.world_visible(child).unwrap());
    assert_eq!(world.draw_sprites(&mut RenderScene::default()).unwrap(), 1);
    let previous = *world.get::<Transform2d>(child).unwrap();
    assert!(
        world
            .set_transform(
                child,
                Transform2d {
                    scale: Vec2::ZERO,
                    ..previous
                }
            )
            .is_err()
    );
    assert_eq!(*world.get::<Transform2d>(child).unwrap(), previous);
    let mut invalid = sprite();
    invalid.opacity = f32::NAN;
    assert!(world.set_sprite(child, invalid).is_err());
    assert!(world.has::<Sprite>(child));
}

#[test]
fn overflow_rejects_the_entire_draw_without_modifying_scene() {
    let mut world = World::new();
    let root = object(&mut world);
    let child = object(&mut world);
    world.set_parent(child, Some(root)).unwrap();
    world.set_sprite(root, sprite()).unwrap();
    world.set_sprite(child, sprite()).unwrap();
    set_transform(&mut world, root, Vec2::ZERO, 0.0, Vec2::splat(1.0e30));
    set_transform(&mut world, child, Vec2::ZERO, 0.0, Vec2::splat(1.0e30));
    let mut scene = RenderScene::default();
    let original = scene.clone();
    assert!(matches!(
        world.draw_sprites(&mut scene),
        Err(ObjectError::InvalidTransform)
    ));
    assert_eq!(scene, original);
}

#[test]
fn objects_are_ordinary_entities_with_optional_components() {
    let mut world = World::new();
    // A bare entity with no Transform2d still resolves, as the identity.
    let bare = world.spawn().unwrap();
    assert_eq!(world.world_transform(bare).unwrap(), Mat4::IDENTITY);
    assert!(world.world_visible(bare).unwrap());
    world.set_sprite(bare, sprite()).unwrap();
    assert_eq!(world.draw_sprites(&mut RenderScene::default()).unwrap(), 1);
    world.despawn(bare).unwrap();
    assert!(world.world_transform(bare).is_err());
}
