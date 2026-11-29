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

fn set_transform(
    world: &mut ObjectWorld,
    id: ObjectId,
    position: Vec2,
    rotation: f32,
    scale: Vec2,
) {
    world
        .get_mut(id)
        .unwrap()
        .set_transform(Transform2d {
            position,
            rotation,
            scale,
        })
        .unwrap();
}

#[test]
fn create_lookup_reparent_cycle_and_subtree_destruction() {
    let mut world = ObjectWorld::new();
    let root = world.create(GameObject::new()).unwrap();
    let child = world.create(GameObject::new()).unwrap();
    let grandchild = world.create(GameObject::new()).unwrap();
    let other = world.create(GameObject::new()).unwrap();
    set_transform(&mut world, child, Vec2::new(2.0, 3.0), 0.0, Vec2::ONE);
    world.set_parent(child, Some(root)).unwrap();
    world.set_parent(grandchild, Some(child)).unwrap();
    assert_eq!(world.get(root).unwrap().children(), &[child]);
    assert!(matches!(
        world.set_parent(root, Some(grandchild)),
        Err(ObjectError::HierarchyCycle)
    ));
    assert_eq!(world.get(root).unwrap().parent(), None);
    world.set_parent(child, Some(other)).unwrap();
    assert!(world.get(root).unwrap().children().is_empty());
    assert_eq!(
        world.get(child).unwrap().transform().position,
        Vec2::new(2.0, 3.0)
    );
    assert_eq!(world.destroy(other).unwrap(), 3);
    assert!(world.get(child).is_none());
    assert!(world.get(grandchild).is_none());
    assert!(matches!(
        world.destroy(child),
        Err(ObjectError::UnknownObject(_))
    ));
    let replacement = world.create(GameObject::new()).unwrap();
    assert_ne!(replacement, child);
    assert!(matches!(
        world.set_parent(root, Some(child)),
        Err(ObjectError::UnknownObject(_))
    ));
    assert_eq!(world.get(root).unwrap().parent(), None);
}

#[test]
fn world_transform_composes_nested_nonuniform_scales_and_rotation() {
    let mut world = ObjectWorld::new();
    let parent = world.create(GameObject::new()).unwrap();
    let child = world.create(GameObject::new()).unwrap();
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
    let mut world = ObjectWorld::new();
    let parent = world.create(GameObject::new()).unwrap();
    let child = world.create(GameObject::new()).unwrap();
    world.set_parent(child, Some(parent)).unwrap();
    world
        .get_mut(child)
        .unwrap()
        .set_sprite(Some(sprite()))
        .unwrap();
    world.get_mut(parent).unwrap().set_visible(false);
    assert!(!world.world_visible(child).unwrap());
    assert_eq!(world.draw(&mut RenderScene::default()).unwrap(), 0);
    world.get_mut(parent).unwrap().set_visible(true);
    assert!(world.world_visible(child).unwrap());
    assert_eq!(world.draw(&mut RenderScene::default()).unwrap(), 1);
    let previous = world.get(child).unwrap().transform();
    assert!(
        world
            .get_mut(child)
            .unwrap()
            .set_transform(Transform2d {
                scale: Vec2::ZERO,
                ..previous
            })
            .is_err()
    );
    assert_eq!(world.get(child).unwrap().transform(), previous);
    let mut invalid = sprite();
    invalid.opacity = f32::NAN;
    assert!(
        world
            .get_mut(child)
            .unwrap()
            .set_sprite(Some(invalid))
            .is_err()
    );
    assert!(world.get(child).unwrap().sprite().is_some());
}

#[test]
fn overflow_rejects_the_entire_draw_without_modifying_scene() {
    let mut world = ObjectWorld::new();
    let root = world.create(GameObject::new()).unwrap();
    let child = world.create(GameObject::new()).unwrap();
    world.set_parent(child, Some(root)).unwrap();
    world
        .get_mut(root)
        .unwrap()
        .set_sprite(Some(sprite()))
        .unwrap();
    world
        .get_mut(child)
        .unwrap()
        .set_sprite(Some(sprite()))
        .unwrap();
    set_transform(&mut world, root, Vec2::ZERO, 0.0, Vec2::splat(1.0e30));
    set_transform(&mut world, child, Vec2::ZERO, 0.0, Vec2::splat(1.0e30));
    let mut scene = RenderScene::default();
    let original = scene.clone();
    assert!(matches!(
        world.draw(&mut scene),
        Err(ObjectError::InvalidTransform)
    ));
    assert_eq!(scene, original);
}
