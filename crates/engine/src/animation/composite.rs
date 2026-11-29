use std::sync::Arc;
use std::time::Duration;

use super::{AnimationController, AnimationError, AnimationEvent, AnimationSet};
use crate::{
    Character, Component, Direction, Entity, MovementState, Sprite, Texture, TextureRegion,
    Transform2d, Vec2, Without, World,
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
}

impl Component for CompositeAnimator {}

/// The child entities that draw a [`CompositeAnimator`]'s layers, in layer order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationLayers(Vec<Entity>);

impl AnimationLayers {
    /// The layer entities.
    pub fn entities(&self) -> &[Entity] {
        &self.0
    }
}

impl Component for AnimationLayers {}

// Animation "systems" are plain methods on `World`: they query the
// components they need and act on every matching entity.
impl World {
    /// Creates one child entity per layer of the entity's [`CompositeAnimator`].
    ///
    /// `template` supplies size, origin, tint, and similar sprite settings.
    /// The children are remembered in an [`AnimationLayers`] component.
    pub fn spawn_animation_layers(
        &mut self,
        entity: Entity,
        template: &Sprite,
    ) -> Result<Vec<Entity>, AnimationError> {
        let animator = self
            .get::<CompositeAnimator>(entity)
            .ok_or(AnimationError::MissingAnimator(entity))?
            .clone();
        let mut children = Vec::with_capacity(animator.layers.len());
        for layer in &animator.layers {
            let mut sprite = template.clone();
            if let Some(frame) = animator.frame_of(layer) {
                sprite.texture = frame.texture;
                sprite.region = frame.region;
                sprite.flip_x = frame.flip_x;
            } else {
                sprite.texture = layer.set.texture().clone();
            }
            let child = self.spawn_object(Transform2d {
                position: layer.offset,
                ..Transform2d::default()
            })?;
            self.set_sprite(child, sprite)?;
            self.set_layer(child, layer.render_layer)?;
            self.set_parent(child, Some(entity))?;
            children.push(child);
        }
        self.insert(entity, AnimationLayers(children.clone()))
            .map_err(crate::ObjectError::from)?;
        Ok(children)
    }

    /// Chooses each animator's animation from its entity's [`Character`] state.
    pub fn play_movement_animations(&mut self) -> Result<(), AnimationError> {
        let mut failure = None;
        self.query_mut::<(&mut CompositeAnimator, &Character)>(|_, (animator, character)| {
            if let Err(error) = animator.play_movement(character.state(), character.facing()) {
                failure.get_or_insert(error);
            }
        })
        .map_err(crate::ObjectError::from)?;
        failure.map_or(Ok(()), Err)
    }

    /// Advances every animator, copies the current frames onto sprites, and
    /// returns the events raised this step along with the entity they came from.
    ///
    /// Handles entities with a [`CompositeAnimator`] (updating their own
    /// [`Sprite`] and their [`AnimationLayers`]) and entities that only have
    /// an [`AnimationController`].
    pub fn update_animations(
        &mut self,
        delta: Duration,
    ) -> Result<Vec<(Entity, AnimationEvent)>, AnimationError> {
        let mut events = Vec::new();
        let mut failure = None;
        // Layer sprites are edited after the query: the query holds the
        // world borrowed, so other entities cannot be touched inside it.
        let mut layer_updates = Vec::new();
        self.query_mut::<(
            &mut CompositeAnimator,
            Option<&mut Sprite>,
            Option<&AnimationLayers>,
        )>(|entity, (animator, sprite, layers)| {
            match animator.update(delta) {
                Ok(raised) => events.extend(raised.into_iter().map(|event| (entity, event))),
                Err(error) => {
                    failure.get_or_insert(error);
                    return;
                }
            }
            if let Some(sprite) = sprite {
                animator.base().apply_to_sprite(sprite);
            }
            if let Some(layers) = layers {
                if layers.0.len() != animator.layers.len() {
                    failure.get_or_insert(AnimationError::LayerObjectMismatch {
                        expected: animator.layers.len(),
                        actual: layers.0.len(),
                    });
                    return;
                }
                for (layer, child) in animator.layers.iter().zip(&layers.0) {
                    layer_updates.push((*child, animator.frame_of(layer)));
                }
            }
        })
        .map_err(crate::ObjectError::from)?;
        if let Some(error) = failure {
            return Err(error);
        }
        for (child, frame) in layer_updates {
            self.set_visible(child, frame.is_some())?;
            if let (Some(frame), Some(sprite)) = (frame, self.get_mut::<Sprite>(child)) {
                sprite.texture = frame.texture;
                sprite.region = frame.region;
                sprite.flip_x = frame.flip_x;
            }
        }

        self.query_mut::<(
            &mut AnimationController,
            Option<&mut Sprite>,
            Without<CompositeAnimator>,
        )>(|entity, (controller, sprite, _)| {
            match controller.update(delta) {
                Ok(raised) => events.extend(raised.into_iter().map(|event| (entity, event))),
                Err(error) => {
                    failure.get_or_insert(error);
                    return;
                }
            }
            if let Some(sprite) = sprite {
                controller.apply_to_sprite(sprite);
            }
        })
        .map_err(crate::ObjectError::from)?;
        failure.map_or(Ok(events), Err)
    }
}
