//! Text as an entity component, plus the systems that draw and refresh it.

use std::collections::BTreeMap;

use super::{Fonts, TextLayoutOptions, TextStyle};
use crate::{
    AssetManager, Component, DrawOptions, ObjectError, RenderLayer, RenderScene, RenderSpace,
    SystemResult, World,
};

/// A piece of text attached to an entity.
///
/// The text's top-left corner sits at the entity's world position plus
/// `offset`; rotation and scale of the transform are not applied. Add
/// [`Transform2d`](crate::Transform2d) (and optionally `Visibility`,
/// `RenderLayer`, or a parent) like for any other drawable entity, then call
/// [`World::draw_text`], which [`Game`](crate::Game) does every frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// The string to show. With `rich` set it may contain `[color=...]` and
    /// `[size=...]` tags.
    pub content: String,
    /// Interpret `content` as rich-text markup.
    pub rich: bool,
    /// Fonts, size, color and decoration.
    pub style: TextStyle,
    /// Wrapping width and alignment.
    pub layout: TextLayoutOptions,
    /// Shift from the entity's position, in the same units. Y points up.
    pub offset: [f32; 2],
    /// Whether the position is in world units or in screen pixels.
    pub space: RenderSpace,
}

// An empty `impl` is all a type needs to become a component.
impl Component for Text {}

impl Text {
    /// Plain text in world space with default layout.
    pub fn new(content: impl Into<String>, style: TextStyle) -> Self {
        Self {
            content: content.into(),
            rich: false,
            style,
            layout: TextLayoutOptions::default(),
            offset: [0.0, 0.0],
            space: RenderSpace::World,
        }
    }

    /// Treats the content as rich-text markup.
    pub fn rich(mut self) -> Self {
        self.rich = true;
        self
    }

    /// Sets wrapping and alignment.
    pub fn with_layout(mut self, layout: TextLayoutOptions) -> Self {
        self.layout = layout;
        self
    }

    /// Sets the offset from the entity's position.
    pub fn with_offset(mut self, offset: [f32; 2]) -> Self {
        self.offset = offset;
        self
    }

    /// Positions the text in screen pixels instead of world units.
    pub fn in_screen_space(mut self) -> Self {
        self.space = RenderSpace::Screen;
        self
    }
}

impl World {
    /// Submits every visible [`Text`] entity. Returns how many were drawn.
    ///
    /// Does nothing when the world has no [`Fonts`] resource.
    pub fn draw_text(&self, scene: &mut RenderScene) -> Result<usize, ObjectError> {
        if !self.has_resource::<Fonts>() {
            return Ok(0);
        }
        // Copy the components out first so the query's borrow ends before the
        // fonts resource is borrowed mutably.
        let mut texts = Vec::new();
        self.query::<(&Text, Option<&RenderLayer>)>(|entity, (text, layer)| {
            texts.push((entity, text.clone(), layer.map_or(0, |layer| layer.0)));
        })?;
        if texts.is_empty() {
            return Ok(0);
        }
        let mut fonts = self.resource_mut::<Fonts>()?;
        let mut resolved = BTreeMap::new();
        let mut drawn = 0;
        for (entity, text, layer) in texts {
            let (matrix, visible) = self.resolve(entity, &mut resolved)?;
            if !visible {
                continue;
            }
            let origin = matrix.transform_point3(glam::Vec3::ZERO);
            let position = [origin.x + text.offset[0], origin.y + text.offset[1]];
            let options = DrawOptions {
                layer,
                space: text.space,
                ..DrawOptions::default()
            };
            if text.rich {
                fonts.draw_rich_text(
                    scene,
                    &text.content,
                    &text.style,
                    &text.layout,
                    position,
                    options,
                )?;
            } else {
                fonts.draw_text(
                    scene,
                    &text.content,
                    &text.style,
                    &text.layout,
                    position,
                    options,
                )?;
            }
            drawn += 1;
        }
        Ok(drawn)
    }
}

/// Picks up hot-reloaded font assets (see [`Fonts::sync_assets`]). Does
/// nothing if there is no [`AssetManager`].
pub fn font_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<AssetManager>() {
        return Ok(());
    }
    let assets = world.resource::<AssetManager>()?;
    world.resource_mut::<Fonts>()?.sync_assets(&assets);
    Ok(())
}
