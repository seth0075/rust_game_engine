use std::sync::Arc;
use std::time::Duration;

use super::{AnimationController, AnimationError, AnimationEvent, AnimationSet};
use crate::{
    Direction, GameObject, MovementState, ObjectId, ObjectWorld, Sprite, Texture, TextureRegion,
    Transform2d, Vec2,
};

/// An overlay drawn on top of a base character: clothing, equipment, a hat.
///
/// Its animation set uses the same state names and directions as the base set.
/// The layer plays in step with the base, so a walk cycle stays aligned even if
/// the overlay's clips have different frame counts.
#[derive(Debug, Clone)]
pub struct SpriteLayer {
    /// Unique name used to find and toggle the layer.
    pub name: String,
    /// Frames for this layer.
    pub set: Arc<AnimationSet>,
    /// Position relative to the base object.
    pub offset: Vec2,
    /// Rendering layer of the overlay's object.
    pub render_layer: i32,
    /// Disabled layers are hidden.
    pub enabled: bool,
}

impl SpriteLayer {
    /// Creates an enabled layer with no offset.
    pub fn new(name: impl Into<String>, set: Arc<AnimationSet>, render_layer: i32) -> Self {
        Self {
            name: name.into(),
            set,
            offset: Vec2::ZERO,
            render_layer,
            enabled: true,
        }
    }
}

/// What a layer should currently draw.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerFrame {
    /// Texture of the layer.
    pub texture: Texture,
    /// Pixels to draw.
    pub region: TextureRegion,
    /// Whether to mirror horizontally.
    pub flip_x: bool,
}

/// A base character animation with synchronized overlay layers, forming one
/// composite character sprite.
#[derive(Debug, Clone)]
pub struct CompositeAnimator {
    base: AnimationController,
    layers: Vec<SpriteLayer>,
}

impl CompositeAnimator {
    /// Wraps a base controller; layers are added afterwards.
    pub fn new(base: AnimationController) -> Self {
        Self {
            base,
            layers: Vec::new(),
        }
    }

    /// The base controller.
    pub fn base(&self) -> &AnimationController {
        &self.base
    }

    /// Mutable access to the base controller, for `play`, `force`, and speed.
    pub fn base_mut(&mut self) -> &mut AnimationController {
        &mut self.base
    }

    /// The layers in draw order (the order they were added).
    pub fn layers(&self) -> &[SpriteLayer] {
        &self.layers
    }

    /// Adds a layer above the existing ones.
    pub fn add_layer(&mut self, layer: SpriteLayer) -> Result<(), AnimationError> {
        if self.layers.iter().any(|l| l.name == layer.name) {
            return Err(AnimationError::DuplicateLayer(layer.name));
        }
        self.layers.push(layer);
        Ok(())
    }

    /// Removes and returns a layer.
    pub fn remove_layer(&mut self, name: &str) -> Result<SpriteLayer, AnimationError> {
        let index = self.layer_index(name)?;
        Ok(self.layers.remove(index))
    }

    /// Shows or hides a layer, for example when equipment is put on or taken off.
    pub fn set_layer_enabled(&mut self, name: &str, enabled: bool) -> Result<(), AnimationError> {
        let index = self.layer_index(name)?;
        self.layers[index].enabled = enabled;
        Ok(())
    }

    fn layer_index(&self, name: &str) -> Result<usize, AnimationError> {
        self.layers
            .iter()
            .position(|l| l.name == name)
            .ok_or_else(|| AnimationError::UnknownLayer(name.to_owned()))
    }

    /// Chooses the base animation for a movement state; layers follow it.
    pub fn play_movement(
        &mut self,
        movement: MovementState,
        facing: Direction,
    ) -> Result<bool, AnimationError> {
        self.base.play_movement(movement, facing)
    }

    /// Advances the base animation; layers are sampled from it on demand.
    pub fn update(&mut self, delta: Duration) -> Result<Vec<AnimationEvent>, AnimationError> {
        self.base.update(delta)
    }

    /// The frame a layer should draw, or `None` when the layer is disabled or
    /// has no clip for the base's current state.
    pub fn layer_frame(&self, name: &str) -> Result<Option<LayerFrame>, AnimationError> {
        let index = self.layer_index(name)?;
        Ok(self.frame_of(&self.layers[index]))
    }

    fn frame_of(&self, layer: &SpriteLayer) -> Option<LayerFrame> {
        if !layer.enabled {
            return None;
        }
        let state = layer.set.state(self.base.state())?;
        let (clip, flip_x) = state.resolve(self.base.direction())?;
        // Sampling at the same fraction of the clip keeps every layer in step.
        let index = clip.frame_at_normalized(self.base.animator().normalized_time());
        Some(LayerFrame {
            texture: layer.set.texture().clone(),
            region: clip.frames()[index].region,
            flip_x,
        })
    }

    /// Creates one child object per layer under `parent`, in layer order.
    ///
    /// `template` supplies size, origin, tint, and similar sprite settings.
    pub fn create_layer_objects(
        &self,
        world: &mut ObjectWorld,
        parent: ObjectId,
        template: &Sprite,
    ) -> Result<Vec<ObjectId>, AnimationError> {
        let mut ids = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            let mut sprite = template.clone();
            if let Some(frame) = self.frame_of(layer) {
                sprite.texture = frame.texture;
                sprite.region = frame.region;
                sprite.flip_x = frame.flip_x;
            } else {
                sprite.texture = layer.set.texture().clone();
            }
            let mut object = GameObject::new();
            object.set_transform(Transform2d {
                position: layer.offset,
                ..Transform2d::default()
            })?;
            object.set_sprite(Some(sprite))?;
            object.set_layer(layer.render_layer);
            let id = world.create(object)?;
            world.set_parent(id, Some(parent))?;
            ids.push(id);
        }
        Ok(ids)
    }

    /// Updates the layer objects made by [`Self::create_layer_objects`].
    pub fn apply_to_objects(
        &self,
        world: &mut ObjectWorld,
        objects: &[ObjectId],
    ) -> Result<(), AnimationError> {
        if objects.len() != self.layers.len() {
            return Err(AnimationError::LayerObjectMismatch {
                expected: self.layers.len(),
                actual: objects.len(),
            });
        }
        for (layer, id) in self.layers.iter().zip(objects) {
            let frame = self.frame_of(layer);
            let object = world
                .get_mut(*id)
                .ok_or(crate::ObjectError::UnknownObject(*id))?;
            object.set_visible(frame.is_some());
            let (Some(frame), Some(sprite)) = (frame, object.sprite().cloned()) else {
                continue;
            };
            let mut sprite = sprite;
            sprite.texture = frame.texture;
            sprite.region = frame.region;
            sprite.flip_x = frame.flip_x;
            object.set_sprite(Some(sprite))?;
        }
        Ok(())
    }
}
