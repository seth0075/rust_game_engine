use std::collections::BTreeSet;

use crate::{Camera2d, Mat4, Sprite, SpriteError, Vec2};

/// Whether a draw command is affected by the world camera.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RenderSpace {
    /// World coordinates, transformed by the camera when present.
    #[default]
    World,
    /// Virtual pixels measured from the bottom left, unaffected by the camera.
    /// Without a camera, screen coordinates are normalized device coordinates.
    Screen,
}

/// Ordering and coordinate settings for a submitted draw command.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct DrawOptions {
    /// Lower layers draw first. Screen-space layers draw after world-space layers.
    pub layer: i32,
    /// Which coordinate system the command uses.
    pub space: RenderSpace,
    /// Optional local sprite point used for Y sorting, in the same units as
    /// `Sprite::origin`. The default sorts by the sprite's position.
    pub sort_origin: Option<[f32; 2]>,
}

/// A sprite and its ordering settings, ready for submission.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteDrawCommand {
    /// Sprite to draw.
    pub sprite: Sprite,
    /// Layer, space, and sorting origin.
    pub options: DrawOptions,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Command {
    pub sprite: Sprite,
    pub options: DrawOptions,
    pub primitive: bool,
    pub sort_y_override: Option<f32>,
    pub cached_model: Option<Mat4>,
}

impl Command {
    pub(crate) fn new(
        sprite: Sprite,
        options: DrawOptions,
        primitive: bool,
    ) -> Result<Self, SpriteError> {
        sprite.validate()?;
        if let Some(origin) = options.sort_origin {
            if !origin.iter().all(|value| value.is_finite()) {
                return Err(SpriteError::InvalidSprite);
            }
            let point = Mat4::from_cols_array_2d(&sprite.matrix())
                .transform_point3(glam::Vec3::new(origin[0], origin[1], 0.0));
            if !point.is_finite() {
                return Err(SpriteError::InvalidSprite);
            }
        }
        Ok(Self {
            sprite,
            options,
            primitive,
            sort_y_override: None,
            cached_model: None,
        })
    }

    pub(crate) fn sort_y(&self) -> f32 {
        if let Some(y) = self.sort_y_override {
            return y;
        }
        match self.options.sort_origin {
            Some(origin) => {
                Mat4::from_cols_array_2d(&self.sprite.matrix())
                    .transform_point3(glam::Vec3::new(origin[0], origin[1], 0.0))
                    .y
            }
            None => self.sprite.position[1],
        }
    }
}

/// Commands are collected during the application callback and executed later.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct CommandQueue {
    pub commands: Vec<Command>,
    pub y_sorted_layers: BTreeSet<i32>,
}

impl CommandQueue {
    pub(crate) fn ordered(&self) -> Vec<&Command> {
        let mut commands: Vec<_> = self.commands.iter().collect();
        // `sort_by` is stable: equal keys retain their submission order.
        commands.sort_by(|a, b| {
            a.options
                .space
                .cmp(&b.options.space)
                .then_with(|| a.options.layer.cmp(&b.options.layer))
                .then_with(|| {
                    if self.y_sorted_layers.contains(&a.options.layer) {
                        b.sort_y()
                            .partial_cmp(&a.sort_y())
                            .expect("validated sort coordinates are finite")
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
        });
        commands
    }
}

pub(super) fn screen_projection(camera: Option<&Camera2d>) -> Mat4 {
    match camera {
        Some(camera) => {
            let [width, height] = camera.resolution();
            Mat4::from_cols_array_2d(&[
                [2.0 / width as f32, 0.0, 0.0, 0.0],
                [0.0, 2.0 / height as f32, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [-1.0, -1.0, 0.0, 1.0],
            ])
        }
        None => Mat4::IDENTITY,
    }
}

pub(crate) fn visible(sprite: &Sprite, camera: &Camera2d) -> bool {
    visible_with_model(Mat4::from_cols_array_2d(&sprite.matrix()), camera)
}

pub(crate) fn visible_with_model(matrix: Mat4, camera: &Camera2d) -> bool {
    let corners = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE];
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for corner in corners {
        let point = matrix.transform_point3(corner.extend(0.0)).truncate();
        if !point.is_finite() {
            // Conservatively keep extreme coordinates rather than culling them.
            return true;
        }
        min = min.min(point);
        max = max.max(point);
    }
    let (view_min, view_max) = camera.visibility_bounds();
    max.cmpge(view_min).all() && min.cmple(view_max).all()
}
