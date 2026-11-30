use std::collections::BTreeMap;

use crate::{
    Collider, Component, DrawOptions, EcsError, Entity, Mat4, RenderScene, Sprite,
    SpriteDrawCommand, SpriteError, Vec2, World,
};

/// A local 2D transform: translation, then counterclockwise rotation, then scale.
///
/// As a component it is the entity's transform relative to its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform2d {
    /// Position relative to the parent, or world position without a parent.
    pub position: Vec2,
    /// Counterclockwise rotation in radians.
    pub rotation: f32,
    /// Positive horizontal and vertical scale.
    pub scale: Vec2,
}

impl Default for Transform2d {
    fn default() -> Self {
        Self {
            position: Vec2::ZERO,
            rotation: 0.0,
            scale: Vec2::ONE,
        }
    }
}

// An empty `impl` is all a type needs to become a component.
impl Component for Transform2d {}

impl Transform2d {
    fn matrix(self) -> Result<Mat4, ObjectError> {
        if !self.position.is_finite()
            || !self.rotation.is_finite()
            || !self.scale.is_finite()
            || self.scale.min_element() <= 0.0
        {
            return Err(ObjectError::InvalidTransform);
        }
        let matrix = Mat4::from_translation(self.position.extend(0.0))
            * Mat4::from_rotation_z(self.rotation)
            * Mat4::from_scale(self.scale.extend(1.0));
        if !matrix.is_finite() {
            return Err(ObjectError::InvalidTransform);
        }
        Ok(matrix)
    }
}

/// Marks an entity as a child. The field is private so the link can only be
/// changed through [`World::set_parent`], which keeps [`Children`] in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parent(Entity);

impl Parent {
    /// The parent entity.
    pub fn entity(self) -> Entity {
        self.0
    }
}

impl Component for Parent {}

/// The direct children of an entity, in the order they were parented.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Children(Vec<Entity>);

impl Children {
    /// The child entities.
    pub fn as_slice(&self) -> &[Entity] {
        &self.0
    }
}

impl Component for Children {}

/// An entity's own visibility. Entities without this component are visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Visibility(pub bool);

impl Component for Visibility {}

/// The rendering layer of an entity's sprite; lower layers draw first.
/// Entities without this component use layer 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderLayer(pub i32);

impl Component for RenderLayer {}

/// Errors creating, editing, transforming, or drawing objects.
#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    /// An entity operation failed, for example because the entity was destroyed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// Reparenting would create a cycle.
    #[error("parenting would create an object hierarchy cycle")]
    HierarchyCycle,
    /// A transform is nonfinite, has a nonpositive scale, or overflows.
    #[error("object transform must be finite with positive scale")]
    InvalidTransform,
    /// A collider is nonfinite or has a nonpositive size.
    #[error("object collider must be finite with positive size")]
    InvalidCollider,
    /// A sprite or resulting draw command is invalid.
    #[error("object sprite error: {0}")]
    Sprite(#[from] SpriteError),
    /// A text component could not be laid out or drawn.
    #[error(transparent)]
    Text(#[from] crate::TextError),
    /// A required world resource is missing or already borrowed.
    #[error(transparent)]
    Resource(#[from] crate::ResourceError),
}

// Game-object behavior lives in a second `impl` block on `World`. Rust allows
// a type's methods to be split across blocks, even in different modules of
// the same crate.
impl World {
    /// Creates an entity with a validated local transform.
    pub fn spawn_object(&mut self, transform: Transform2d) -> Result<Entity, ObjectError> {
        transform.matrix()?;
        let entity = self.spawn()?;
        self.insert(entity, transform)?;
        Ok(entity)
    }

    /// Replaces the local transform after validating it.
    pub fn set_transform(
        &mut self,
        entity: Entity,
        transform: Transform2d,
    ) -> Result<(), ObjectError> {
        transform.matrix()?;
        self.insert(entity, transform)?;
        Ok(())
    }

    /// Attaches or replaces a sprite. Sprite transforms are object-local.
    pub fn set_sprite(&mut self, entity: Entity, sprite: Sprite) -> Result<(), ObjectError> {
        sprite.validate()?;
        self.insert(entity, sprite)?;
        Ok(())
    }

    /// Attaches or replaces a collider after validating it.
    pub fn set_collider(&mut self, entity: Entity, collider: Collider) -> Result<(), ObjectError> {
        collider
            .validate()
            .map_err(|_| ObjectError::InvalidCollider)?;
        self.insert(entity, collider)?;
        Ok(())
    }

    /// Sets this object's visibility; hidden parents hide their descendants.
    pub fn set_visible(&mut self, entity: Entity, visible: bool) -> Result<(), ObjectError> {
        self.insert(entity, Visibility(visible))?;
        Ok(())
    }

    /// Sets the rendering layer; lower layers draw first.
    pub fn set_layer(&mut self, entity: Entity, layer: i32) -> Result<(), ObjectError> {
        self.insert(entity, RenderLayer(layer))?;
        Ok(())
    }

    /// Returns the parent, if any.
    pub fn parent(&self, entity: Entity) -> Option<Entity> {
        self.get::<Parent>(entity).map(|parent| parent.0)
    }

    /// Returns direct children in the order they were parented.
    pub fn children(&self, entity: Entity) -> &[Entity] {
        self.get::<Children>(entity)
            .map_or(&[], |children| children.as_slice())
    }

    /// Changes a parent without changing the child's local transform.
    pub fn set_parent(&mut self, child: Entity, parent: Option<Entity>) -> Result<(), ObjectError> {
        self.require_alive(child)?;
        if let Some(parent) = parent {
            self.require_alive(parent)?;
        }
        let mut ancestor = parent;
        while let Some(entity) = ancestor {
            if entity == child {
                return Err(ObjectError::HierarchyCycle);
            }
            ancestor = self.parent(entity);
        }
        let current = self.parent(child);
        if current == parent {
            return Ok(());
        }
        if let Some(old) = current
            && let Some(children) = self.get_mut::<Children>(old)
        {
            children.0.retain(|entity| *entity != child);
        }
        match parent {
            Some(parent) => {
                match self.get_mut::<Children>(parent) {
                    Some(children) => children.0.push(child),
                    None => {
                        self.insert(parent, Children(vec![child]))?;
                    }
                }
                self.insert(child, Parent(parent))?;
            }
            None => {
                self.remove::<Parent>(child)?;
            }
        }
        Ok(())
    }

    /// Destroys an object and its descendants; returns the number removed.
    ///
    /// Plain [`World::despawn`] removes one entity only and leaves its
    /// hierarchy links alone.
    pub fn destroy(&mut self, entity: Entity) -> Result<usize, ObjectError> {
        self.require_alive(entity)?;
        if let Some(parent) = self.parent(entity)
            && let Some(children) = self.get_mut::<Children>(parent)
        {
            children.0.retain(|child| *child != entity);
        }
        let mut pending = vec![entity];
        let mut count = 0;
        while let Some(current) = pending.pop() {
            pending.extend_from_slice(self.children(current));
            self.despawn(current)?;
            count += 1;
        }
        Ok(count)
    }

    /// Returns the composed world matrix. It can include shear from nested transforms.
    pub fn world_transform(&self, entity: Entity) -> Result<Mat4, ObjectError> {
        Ok(self.resolve(entity, &mut BTreeMap::new())?.0)
    }

    /// Returns visibility after applying all parent visibility settings.
    pub fn world_visible(&self, entity: Entity) -> Result<bool, ObjectError> {
        Ok(self.resolve(entity, &mut BTreeMap::new())?.1)
    }

    pub(crate) fn resolve(
        &self,
        entity: Entity,
        resolved: &mut BTreeMap<Entity, (Mat4, bool)>,
    ) -> Result<(Mat4, bool), ObjectError> {
        let mut pending = Vec::new();
        let mut current = Some(entity);
        let mut inherited = (Mat4::IDENTITY, true);
        while let Some(entity) = current {
            if let Some(value) = resolved.get(&entity) {
                inherited = *value;
                break;
            }
            self.require_alive(entity)?;
            pending.push(entity);
            current = self.parent(entity);
        }
        // Walk from parent to child so every local matrix is composed once.
        while let Some(entity) = pending.pop() {
            // A missing transform or visibility component means identity / visible.
            let local = self
                .get::<Transform2d>(entity)
                .copied()
                .unwrap_or_default()
                .matrix()?;
            let own_visible = self.get::<Visibility>(entity).is_none_or(|v| v.0);
            let matrix = inherited.0 * local;
            if !matrix.is_finite() {
                return Err(ObjectError::InvalidTransform);
            }
            inherited = (matrix, inherited.1 && own_visible);
            resolved.insert(entity, inherited);
        }
        Ok(inherited)
    }

    /// Submits visible sprites, sorted by layer and descending world Y.
    ///
    /// Equal keys are ordered by entity. Entities are sorted among this
    /// call's submissions; enable scene Y sorting to interleave other sprites.
    pub fn draw_sprites(&self, scene: &mut RenderScene) -> Result<usize, ObjectError> {
        let mut drawable = Vec::new();
        self.query::<(&Sprite, Option<&RenderLayer>)>(|entity, (sprite, layer)| {
            drawable.push((entity, sprite.clone(), layer.map_or(0, |layer| layer.0)));
        })?;
        let mut resolved = BTreeMap::new();
        let mut commands = Vec::new();
        for (entity, sprite, layer) in drawable {
            let (world, visible) = self.resolve(entity, &mut resolved)?;
            if !visible {
                continue;
            }
            let sort_y = world.transform_point3(glam::Vec3::ZERO).y;
            let model = world * Mat4::from_cols_array_2d(&sprite.matrix());
            if !model.is_finite() || !sort_y.is_finite() {
                return Err(ObjectError::InvalidTransform);
            }
            commands.push((
                entity,
                layer,
                sort_y,
                SpriteDrawCommand {
                    sprite,
                    options: DrawOptions {
                        layer,
                        ..DrawOptions::default()
                    },
                },
                model,
            ));
        }
        commands.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| {
                    b.2.partial_cmp(&a.2)
                        .expect("validated world Y values are finite")
                })
                .then_with(|| a.0.cmp(&b.0))
        });
        let count = commands.len();
        scene.submit_object_sprites(
            commands
                .into_iter()
                .map(|(_, _, y, command, model)| (command, model, y))
                .collect(),
        )?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
