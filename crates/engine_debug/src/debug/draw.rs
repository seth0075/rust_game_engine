use crate::{
    Aabb, Camera2d, Collider, CollisionError, DrawOptions, GraphicsError, Grid, GridCoord,
    GridError, Lighting, Mat4, ObjectError, Rectangle, RenderScene, RenderSpace, Sprite, Vec2,
    World,
};

/// Errors while building debug geometry.
#[derive(Debug, thiserror::Error)]
pub enum DebugDrawError {
    /// Invalid or excessive debug geometry.
    #[error("invalid debug geometry: {0}")]
    Invalid(&'static str),
    /// A grid coordinate is not representable.
    #[error(transparent)]
    Grid(#[from] GridError),
    /// An entity's transform could not be resolved.
    #[error(transparent)]
    Object(#[from] ObjectError),
    /// Collision geometry is invalid.
    #[error(transparent)]
    Collision(#[from] CollisionError),
    /// Rendering rejected the geometry.
    #[error(transparent)]
    Graphics(#[from] GraphicsError),
}

/// Submits opt-in debug primitives at a chosen world-space layer.
#[derive(Debug, Clone, Copy)]
pub struct DebugDraw {
    /// Draw layer; choose a layer above world content.
    pub layer: i32,
    /// Line thickness in world units.
    pub thickness: f32,
}

impl Default for DebugDraw {
    fn default() -> Self {
        Self {
            layer: i32::MAX,
            thickness: 1.0,
        }
    }
}

impl DebugDraw {
    fn options(self) -> DrawOptions {
        DrawOptions {
            layer: self.layer,
            space: RenderSpace::World,
            ..DrawOptions::default()
        }
    }

    /// Draws transformed sprite bounds or attached collision boxes for the world.
    pub fn entities(
        self,
        scene: &mut RenderScene,
        world: &World,
        sprites: bool,
        colliders: bool,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        for entity in world.entities() {
            let sprite = sprites.then(|| world.get::<Sprite>(entity)).flatten();
            let collider = colliders.then(|| world.get::<Collider>(entity)).flatten();
            if sprite.is_none() && collider.is_none() {
                continue;
            }
            let transform = world.world_transform(entity)?;
            if let Some(sprite) = sprite {
                let model = transform * Mat4::from_cols_array_2d(&sprite.matrix());
                let points = [
                    glam::Vec3::new(0.0, 0.0, 0.0),
                    glam::Vec3::new(1.0, 0.0, 0.0),
                    glam::Vec3::new(1.0, 1.0, 0.0),
                    glam::Vec3::new(0.0, 1.0, 0.0),
                    glam::Vec3::new(0.0, 0.0, 0.0),
                ]
                .map(|point| model.transform_point3(point).truncate());
                self.path(scene, &points, color)?;
            }
            if let Some(collider) = collider {
                let position = transform.w_axis.truncate().truncate();
                self.aabb(scene, &collider.aabb_at(position)?, color)?;
            }
        }
        Ok(())
    }

    /// Draws submitted point-light radii and shadow-blocker bounds.
    pub fn lights(
        self,
        scene: &mut RenderScene,
        lighting: &Lighting,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        for source in lighting.lights() {
            self.circle(scene, source.position, source.light.radius, color)?;
        }
        for occluder in lighting.occluders() {
            self.bounds(scene, occluder.min, occluder.max, color)?;
        }
        Ok(())
    }
    /// Draws an axis-aligned entity, collision, or camera bound.
    pub fn bounds(
        self,
        scene: &mut RenderScene,
        min: Vec2,
        max: Vec2,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        let size = max - min;
        if !min.is_finite() || !max.is_finite() || !size.is_finite() || size.min_element() <= 0.0 {
            return Err(DebugDrawError::Invalid("bounds"));
        }
        scene.draw_rectangle_outline(
            Rectangle {
                position: (min * 0.5 + max * 0.5).to_array(),
                size: size.to_array(),
                rotation: 0.0,
            },
            self.thickness,
            color,
            self.options(),
        )?;
        Ok(())
    }

    /// Draws collision geometry.
    pub fn aabb(
        self,
        scene: &mut RenderScene,
        bounds: &Aabb,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        self.bounds(scene, bounds.min(), bounds.max(), color)
    }

    /// Draws a camera's visible world bounds.
    pub fn camera(
        self,
        scene: &mut RenderScene,
        camera: &Camera2d,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        let (min, max) = camera.visibility_bounds();
        self.bounds(scene, min, max, color)
    }

    /// Draws a circle for point-light or interaction-range visualization.
    pub fn circle(
        self,
        scene: &mut RenderScene,
        center: Vec2,
        radius: f32,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
            return Err(DebugDrawError::Invalid("circle"));
        }
        let points: Vec<_> = (0..=32)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / 32.0;
                center + Vec2::new(angle.cos(), angle.sin()) * radius
            })
            .collect();
        self.path(scene, &points, color)
    }

    /// Draws a polyline, such as a navigation path in world coordinates.
    pub fn path(
        self,
        scene: &mut RenderScene,
        points: &[Vec2],
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        if points.iter().any(|point| !point.is_finite()) {
            return Err(DebugDrawError::Invalid("path"));
        }
        for pair in points.windows(2) {
            if pair[0] != pair[1] {
                scene.draw_line(
                    pair[0].to_array(),
                    pair[1].to_array(),
                    self.thickness,
                    color,
                    self.options(),
                )?;
            }
        }
        Ok(())
    }

    /// Draws tile boundaries for a bounded region. At most 4096 cells per call.
    pub fn tiles(
        self,
        scene: &mut RenderScene,
        grid: &Grid,
        min: GridCoord,
        max: GridCoord,
        color: [f32; 4],
    ) -> Result<(), DebugDrawError> {
        if !grid.contains(min) || !grid.contains(max) || max.x < min.x || max.y < min.y {
            return Err(DebugDrawError::Invalid("tile bounds"));
        }
        let width = i64::from(max.x) - i64::from(min.x) + 1;
        let height = i64::from(max.y) - i64::from(min.y) + 1;
        if width.checked_mul(height).is_none_or(|cells| cells > 4096) {
            return Err(DebugDrawError::Invalid("too many debug tiles"));
        }
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let lower = grid.grid_to_world(GridCoord::new(x, y))?;
                self.bounds(scene, lower, lower + grid.tile_size(), color)?;
            }
        }
        Ok(())
    }
}
