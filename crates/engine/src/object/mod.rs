use std::collections::BTreeMap;

use crate::{
    Collider, DrawOptions, Mat4, RenderScene, Sprite, SpriteDrawCommand, SpriteError, Vec2,
};

/// A game object's identifier. IDs are unique within the world that created them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(u64);

/// A local 2D transform: translation, then counterclockwise rotation, then scale.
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

/// An object with a local transform, optional sprite, and hierarchy links.
#[derive(Debug)]
pub struct GameObject {
    transform: Transform2d,
    sprite: Option<Sprite>,
    collider: Option<Collider>,
    visible: bool,
    layer: i32,
    parent: Option<ObjectId>,
    children: Vec<ObjectId>,
}

impl Default for GameObject {
    fn default() -> Self {
        Self {
            transform: Transform2d::default(),
            sprite: None,
            collider: None,
            visible: true,
            layer: 0,
            parent: None,
            children: Vec::new(),
        }
    }
}

impl GameObject {
    /// Creates a visible object with an identity local transform and no sprite.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the object's local transform.
    pub fn transform(&self) -> Transform2d {
        self.transform
    }

    /// Replaces the local transform after validating all components.
    pub fn set_transform(&mut self, transform: Transform2d) -> Result<(), ObjectError> {
        transform.matrix()?;
        self.transform = transform;
        Ok(())
    }

    /// Returns the attached sprite, if any.
    pub fn sprite(&self) -> Option<&Sprite> {
        self.sprite.as_ref()
    }

    /// Attaches, replaces, or removes a sprite. Sprite transforms are object-local.
    pub fn set_sprite(&mut self, sprite: Option<Sprite>) -> Result<(), ObjectError> {
        if let Some(sprite) = &sprite {
            sprite.validate()?;
        }
        self.sprite = sprite;
        Ok(())
    }

    /// Returns the attached collider, if any.
    pub fn collider(&self) -> Option<Collider> {
        self.collider
    }

    /// Attaches, replaces, or removes a collider after validating it.
    pub fn set_collider(&mut self, collider: Option<Collider>) -> Result<(), ObjectError> {
        if let Some(collider) = &collider {
            collider
                .validate()
                .map_err(|_| ObjectError::InvalidCollider)?;
        }
        self.collider = collider;
        Ok(())
    }

    /// Returns this object's own visibility, excluding its ancestors.
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Sets this object's visibility; hidden parents hide their descendants.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Returns the sprite's rendering layer.
    pub fn layer(&self) -> i32 {
        self.layer
    }

    /// Sets the rendering layer; lower layers draw first.
    pub fn set_layer(&mut self, layer: i32) {
        self.layer = layer;
    }

    /// Returns the parent, if any.
    pub fn parent(&self) -> Option<ObjectId> {
        self.parent
    }

    /// Returns direct children in the order they were parented.
    pub fn children(&self) -> &[ObjectId] {
        &self.children
    }
}

/// Errors creating, editing, transforming, or drawing objects.
#[derive(Debug, thiserror::Error)]
pub enum ObjectError {
    /// An ID is not present in this world.
    #[error("object {0:?} does not exist in this world")]
    UnknownObject(ObjectId),
    /// Reparenting would create a cycle.
    #[error("parenting would create an object hierarchy cycle")]
    HierarchyCycle,
    /// A transform is nonfinite, has a nonpositive scale, or overflows.
    #[error("object transform must be finite with positive scale")]
    InvalidTransform,
    /// The world's identifier counter is exhausted.
    #[error("object identifier space is exhausted")]
    IdExhausted,
    /// A collider is nonfinite or has a nonpositive size.
    #[error("object collider must be finite with positive size")]
    InvalidCollider,
    /// A sprite or resulting draw command is invalid.
    #[error("object sprite error: {0}")]
    Sprite(#[from] SpriteError),
}

/// Owns objects and their parent-child relationships.
#[derive(Debug, Default)]
pub struct ObjectWorld {
    objects: BTreeMap<ObjectId, GameObject>,
    next_id: u64,
}

impl ObjectWorld {
    /// Creates an empty world.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an independent object and returns its world-scoped ID.
    pub fn create(&mut self, object: GameObject) -> Result<ObjectId, ObjectError> {
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(ObjectError::IdExhausted)?;
        let id = ObjectId(self.next_id);
        self.next_id = next;
        self.objects.insert(id, object);
        Ok(id)
    }

    /// Iterates over every object in ID order.
    pub fn iter(&self) -> impl Iterator<Item = (ObjectId, &GameObject)> {
        self.objects.iter().map(|(&id, object)| (id, object))
    }

    /// Looks up an object by ID.
    pub fn get(&self, id: ObjectId) -> Option<&GameObject> {
        self.objects.get(&id)
    }

    /// Looks up an object for editing. Hierarchy links can only be changed through the world.
    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut GameObject> {
        self.objects.get_mut(&id)
    }

    /// Changes a parent without changing the child's local transform.
    pub fn set_parent(
        &mut self,
        child: ObjectId,
        parent: Option<ObjectId>,
    ) -> Result<(), ObjectError> {
        let current = self
            .objects
            .get(&child)
            .ok_or(ObjectError::UnknownObject(child))?
            .parent;
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if id == child {
                return Err(ObjectError::HierarchyCycle);
            }
            ancestor = self
                .objects
                .get(&id)
                .ok_or(ObjectError::UnknownObject(id))?
                .parent;
        }
        if current == parent {
            return Ok(());
        }
        if let Some(old) = current {
            self.objects
                .get_mut(&old)
                .expect("parent exists")
                .children
                .retain(|id| *id != child);
        }
        if let Some(parent) = parent {
            self.objects
                .get_mut(&parent)
                .expect("new parent exists")
                .children
                .push(child);
        }
        self.objects.get_mut(&child).expect("child exists").parent = parent;
        Ok(())
    }

    /// Destroys an object and its descendants; returns the number removed.
    pub fn destroy(&mut self, id: ObjectId) -> Result<usize, ObjectError> {
        let parent = self
            .objects
            .get(&id)
            .ok_or(ObjectError::UnknownObject(id))?
            .parent;
        if let Some(parent) = parent {
            self.objects
                .get_mut(&parent)
                .expect("parent exists")
                .children
                .retain(|child| *child != id);
        }
        let mut pending = vec![id];
        let mut count = 0;
        while let Some(current) = pending.pop() {
            let object = self
                .objects
                .remove(&current)
                .expect("hierarchy contains existing objects");
            pending.extend(object.children);
            count += 1;
        }
        Ok(count)
    }

    /// Returns the composed world matrix. It can include shear from nested transforms.
    pub fn world_transform(&self, id: ObjectId) -> Result<Mat4, ObjectError> {
        Ok(self.resolve(id, &mut BTreeMap::new())?.0)
    }

    /// Returns visibility after applying all parent visibility settings.
    pub fn world_visible(&self, id: ObjectId) -> Result<bool, ObjectError> {
        Ok(self.resolve(id, &mut BTreeMap::new())?.1)
    }

    fn resolve(
        &self,
        id: ObjectId,
        resolved: &mut BTreeMap<ObjectId, (Mat4, bool)>,
    ) -> Result<(Mat4, bool), ObjectError> {
        let mut pending = Vec::new();
        let mut current = Some(id);
        let mut inherited = (Mat4::IDENTITY, true);
        while let Some(id) = current {
            if let Some(value) = resolved.get(&id) {
                inherited = *value;
                break;
            }
            let object = self
                .objects
                .get(&id)
                .ok_or(ObjectError::UnknownObject(id))?;
            pending.push(id);
            current = object.parent;
        }
        // Walk from parent to child so every local matrix is composed once.
        while let Some(id) = pending.pop() {
            let object = &self.objects[&id];
            let matrix = inherited.0 * object.transform.matrix()?;
            if !matrix.is_finite() {
                return Err(ObjectError::InvalidTransform);
            }
            inherited = (matrix, inherited.1 && object.visible);
            resolved.insert(id, inherited);
        }
        Ok(inherited)
    }

    /// Submits visible sprites, sorted by layer and descending world Y.
    ///
    /// Equal keys retain object creation order. Objects are sorted among this
    /// call's submissions; enable scene Y sorting to interleave other sprites.
    pub fn draw(&self, scene: &mut RenderScene) -> Result<usize, ObjectError> {
        let mut resolved = BTreeMap::new();
        let mut commands = Vec::new();
        for (&id, object) in &self.objects {
            let Some(sprite) = &object.sprite else {
                continue;
            };
            let (world, visible) = self.resolve(id, &mut resolved)?;
            if !visible {
                continue;
            }
            let sort_y = world.transform_point3(glam::Vec3::ZERO).y;
            let model = world * Mat4::from_cols_array_2d(&sprite.matrix());
            if !model.is_finite() || !sort_y.is_finite() {
                return Err(ObjectError::InvalidTransform);
            }
            commands.push((
                object.layer,
                sort_y,
                SpriteDrawCommand {
                    sprite: sprite.clone(),
                    options: DrawOptions {
                        layer: object.layer,
                        ..DrawOptions::default()
                    },
                },
                model,
            ));
        }
        commands.sort_by(|a, b| {
            a.0.cmp(&b.0).then_with(|| {
                b.1.partial_cmp(&a.1)
                    .expect("validated world Y values are finite")
            })
        });
        let count = commands.len();
        scene.submit_object_sprites(
            commands
                .into_iter()
                .map(|(_, y, command, model)| (command, model, y))
                .collect(),
        )?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
