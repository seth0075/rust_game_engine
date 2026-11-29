use glam::{Mat4, Vec2, Vec3};

use crate::Input;

/// Invalid camera, bounds, or coordinate values.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CameraError {
    /// Resolution must be nonzero.
    #[error("virtual resolution must have nonzero dimensions")]
    InvalidResolution,
    /// Bounds must be finite and have positive dimensions.
    #[error("bounds must be finite with min strictly less than max")]
    InvalidBounds,
    /// A coordinate, zoom, or follow parameter is invalid.
    #[error("camera coordinates must be finite, zoom positive, and follow parameters nonnegative")]
    InvalidValue,
}

/// Axis-aligned world-space bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds2 {
    min: Vec2,
    max: Vec2,
}

impl Bounds2 {
    /// Creates bounds from the lower-left and upper-right corners.
    pub fn new(min: Vec2, max: Vec2) -> Result<Self, CameraError> {
        if !min.is_finite()
            || !max.is_finite()
            || min.x >= max.x
            || min.y >= max.y
            || !(max - min).is_finite()
        {
            return Err(CameraError::InvalidBounds);
        }
        Ok(Self { min, max })
    }

    /// Lower-left corner.
    pub fn min(&self) -> Vec2 {
        self.min
    }

    /// Upper-right corner.
    pub fn max(&self) -> Vec2 {
        self.max
    }

    /// Width and height.
    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    /// Whether a point is within or on the bounds.
    pub fn contains(&self, point: Vec2) -> bool {
        point.is_finite() && point.cmpge(self.min).all() && point.cmple(self.max).all()
    }
}

/// The physical-pixel rectangle used to present the virtual image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    /// Offset from the left edge of the window.
    pub x: u32,
    /// Offset from the top edge of the window.
    pub y: u32,
    /// Display width in physical pixels.
    pub width: u32,
    /// Display height in physical pixels.
    pub height: u32,
}

impl Viewport {
    fn fit(window: [u32; 2], resolution: [u32; 2]) -> Option<Self> {
        let [w, h] = window;
        if w == 0 || h == 0 {
            return None;
        }
        let [vw, vh] = resolution;
        let integer_scale = (w / vw).min(h / vh);
        let (width, height) = if integer_scale > 0 {
            (vw * integer_scale, vh * integer_scale)
        } else {
            // Below 1x, fit the whole image; integer scaling is impossible.
            let scale = (f64::from(w) / f64::from(vw)).min(f64::from(h) / f64::from(vh));
            (
                ((f64::from(vw) * scale).floor() as u32).max(1).min(w),
                ((f64::from(vh) * scale).floor() as u32).max(1).min(h),
            )
        };
        Some(Self {
            x: (w - width) / 2,
            y: (h - height) / 2,
            width,
            height,
        })
    }

    /// Converts physical window coordinates to local viewport pixels.
    /// Returns `None` for points in the letterbox or on its outer edge.
    pub fn window_to_viewport(&self, point: Vec2) -> Result<Option<Vec2>, CameraError> {
        if !point.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        let local = point - Vec2::new(self.x as f32, self.y as f32);
        Ok((local.x >= 0.0
            && local.y >= 0.0
            && local.x < self.width as f32
            && local.y < self.height as f32)
            .then_some(local))
    }
}

/// Orthographic 2D camera for a fixed virtual-pixel resolution.
///
/// At zoom 1, one world unit equals one virtual pixel. World y points up;
/// physical window coordinates start at the top-left and point down.
#[derive(Debug, Clone, PartialEq)]
pub struct Camera2d {
    resolution: [u32; 2],
    position: Vec2,
    zoom: f32,
    bounds: Option<Bounds2>,
}

impl Camera2d {
    /// Creates a camera centered at the origin with zoom 1.
    pub fn new(resolution: [u32; 2]) -> Result<Self, CameraError> {
        if resolution.contains(&0) {
            return Err(CameraError::InvalidResolution);
        }

        Ok(Self {
            resolution,
            position: Vec2::ZERO,
            zoom: 1.0,
            bounds: None,
        })
    }

    /// Virtual render resolution in pixels.
    pub fn resolution(&self) -> [u32; 2] {
        self.resolution
    }

    /// Unsnapped camera center in world units.
    pub fn position(&self) -> Vec2 {
        self.position
    }

    /// Sets the camera center, clamped to its bounds.
    pub fn set_position(&mut self, position: Vec2) -> Result<(), CameraError> {
        if !position.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        let candidate = self.clamp_position(position);
        if !self.valid_position(candidate) {
            return Err(CameraError::InvalidValue);
        }
        self.position = candidate;
        Ok(())
    }

    /// Current zoom, where 2 shows half as many world units.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Sets the positive finite zoom and re-applies bounds.
    pub fn set_zoom(&mut self, zoom: f32) -> Result<(), CameraError> {
        let half = self.half_size_for(zoom);
        if !zoom.is_finite()
            || zoom <= 0.0
            || !half.is_finite()
            || !half.recip().is_finite()
            || half.min_element() <= 0.0
        {
            return Err(CameraError::InvalidValue);
        }
        let mut candidate = self.clone();
        candidate.zoom = zoom;
        candidate.position = candidate.clamp_position(candidate.position);
        if !candidate.valid_position(candidate.position) {
            return Err(CameraError::InvalidValue);
        }
        *self = candidate;
        Ok(())
    }

    /// Sets optional world bounds and re-clamps the current position.
    pub fn set_bounds(&mut self, bounds: Option<Bounds2>) -> Result<(), CameraError> {
        let mut candidate = self.clone();
        candidate.bounds = bounds;
        candidate.position = candidate.clamp_position(candidate.position);
        if !candidate.valid_position(candidate.position) {
            return Err(CameraError::InvalidValue);
        }
        *self = candidate;
        Ok(())
    }

    /// Moves immediately to a target, respecting bounds.
    pub fn follow(&mut self, target: Vec2) -> Result<(), CameraError> {
        self.set_position(target)
    }

    /// Smoothly follows a target using a frame-rate-independent exponential blend.
    /// `responsiveness` is per second; zero leaves the camera in place.
    pub fn follow_smooth(
        &mut self,
        target: Vec2,
        responsiveness: f32,
        seconds: f32,
    ) -> Result<(), CameraError> {
        if !target.is_finite()
            || !responsiveness.is_finite()
            || responsiveness < 0.0
            || !seconds.is_finite()
            || seconds < 0.0
        {
            return Err(CameraError::InvalidValue);
        }
        let target = self.clamp_position(target);
        let blend = 1.0 - (-responsiveness * seconds).exp();
        let position = self.position.lerp(target, blend);
        self.set_position(position)
    }

    fn half_size_for(&self, zoom: f32) -> Vec2 {
        Vec2::new(self.resolution[0] as f32, self.resolution[1] as f32) / (2.0 * zoom)
    }

    fn valid_position(&self, position: Vec2) -> bool {
        let scaled = position * self.zoom;
        if !scaled.is_finite() {
            return false;
        }
        let snapped = self.clamp_position(scaled.round() / self.zoom);
        snapped.is_finite() && (snapped / self.half_size_for(self.zoom)).is_finite()
    }

    fn clamp_position(&self, position: Vec2) -> Vec2 {
        let Some(bounds) = self.bounds else {
            return position;
        };
        let half = self.half_size_for(self.zoom);
        let axis = |value: f32, min: f32, max: f32, half: f32| {
            if max - min <= half * 2.0 {
                min * 0.5 + max * 0.5
            } else {
                value.clamp(min + half, max - half)
            }
        };
        Vec2::new(
            axis(position.x, bounds.min.x, bounds.max.x, half.x),
            axis(position.y, bounds.min.y, bounds.max.y, half.y),
        )
    }

    /// Center actually used for rendering, snapped to the virtual pixel grid.
    pub fn rendered_position(&self) -> Vec2 {
        // Keep simulation movement smooth; only the view is quantized.
        let snapped = (self.position * self.zoom).round() / self.zoom;
        self.clamp_position(snapped)
    }

    /// World-to-clip-space orthographic transformation.
    pub fn view_projection(&self) -> Mat4 {
        let half = self.half_size_for(self.zoom);
        Mat4::from_scale(Vec3::new(1.0 / half.x, 1.0 / half.y, 1.0))
            * Mat4::from_translation(-self.rendered_position().extend(0.0))
    }

    /// World-space lower-left and upper-right corners of the rendered view.
    pub fn visibility_bounds(&self) -> (Vec2, Vec2) {
        let center = self.rendered_position();
        let half = self.half_size_for(self.zoom);
        (center - half, center + half)
    }

    /// Calculates the centered physical viewport, or `None` for a zero-sized window.
    pub fn viewport(&self, window_size: [u32; 2]) -> Option<Viewport> {
        Viewport::fit(window_size, self.resolution)
    }

    /// Converts a world point to physical window pixels, including viewport offset.
    /// Points outside the view may produce coordinates outside the viewport.
    pub fn world_to_screen(
        &self,
        point: Vec2,
        window_size: [u32; 2],
    ) -> Result<Option<Vec2>, CameraError> {
        if !point.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        let Some(viewport) = self.viewport(window_size) else {
            return Ok(None);
        };
        let ndc = (point - self.rendered_position()) / self.half_size_for(self.zoom);
        let screen = Vec2::new(
            viewport.x as f32 + (ndc.x + 1.0) * 0.5 * viewport.width as f32,
            viewport.y as f32 + (1.0 - ndc.y) * 0.5 * viewport.height as f32,
        );
        if !screen.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        Ok(Some(screen))
    }

    /// Converts physical window pixels into world coordinates.
    /// Returns `None` outside the viewport or for a zero-sized window.
    pub fn screen_to_world(
        &self,
        point: Vec2,
        window_size: [u32; 2],
    ) -> Result<Option<Vec2>, CameraError> {
        if !point.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        let Some(viewport) = self.viewport(window_size) else {
            return Ok(None);
        };
        let Some(local) = viewport.window_to_viewport(point)? else {
            return Ok(None);
        };
        let ndc = Vec2::new(
            local.x / viewport.width as f32 * 2.0 - 1.0,
            1.0 - local.y / viewport.height as f32 * 2.0,
        );
        let world = self.rendered_position() + ndc * self.half_size_for(self.zoom);
        if !world.is_finite() {
            return Err(CameraError::InvalidValue);
        }
        Ok(Some(world))
    }

    /// World position under the cursor, if its position is known and in the viewport.
    pub fn mouse_world_position(
        &self,
        input: &Input,
        window_size: [u32; 2],
    ) -> Result<Option<Vec2>, CameraError> {
        match input.mouse_physical_position() {
            Some(position) => {
                self.screen_to_world(Vec2::new(position.x as f32, position.y as f32), window_size)
            }
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    fn near(a: Vec2, b: Vec2) {
        assert!((a - b).abs().max_element() < 0.0001, "{a:?} != {b:?}");
    }

    #[test]
    fn viewport_fits_with_integer_scaling_and_fractional_fallback() {
        let camera = Camera2d::new([320, 180]).unwrap();
        assert_eq!(
            camera.viewport([1000, 800]),
            Some(Viewport {
                x: 20,
                y: 130,
                width: 960,
                height: 540
            })
        );
        assert_eq!(
            camera.viewport([160, 100]),
            Some(Viewport {
                x: 0,
                y: 5,
                width: 160,
                height: 90
            })
        );
        assert_eq!(camera.viewport([0, 100]), None);
        assert_eq!(
            camera.viewport([1, 100]),
            Some(Viewport {
                x: 0,
                y: 49,
                width: 1,
                height: 1
            })
        );
    }

    #[test]
    fn coordinates_round_trip_through_offsets_zoom_and_snapped_position() {
        let mut camera = Camera2d::new([320, 180]).unwrap();
        camera.set_zoom(2.0).unwrap();
        camera.set_position(Vec2::new(10.24, -4.74)).unwrap();
        near(camera.rendered_position(), Vec2::new(10.0, -4.5));
        let world = Vec2::new(35.0, 20.0);
        let screen = camera.world_to_screen(world, [1000, 800]).unwrap().unwrap();
        near(
            camera
                .screen_to_world(screen, [1000, 800])
                .unwrap()
                .unwrap(),
            world,
        );
        assert_eq!(
            camera
                .screen_to_world(Vec2::new(19.0, 200.0), [1000, 800])
                .unwrap(),
            None
        );
        assert_eq!(
            camera
                .screen_to_world(Vec2::new(100.0, 100.0), [1000, 800])
                .unwrap(),
            None
        );
        assert!(matches!(
            camera.screen_to_world(Vec2::splat(f32::NAN), [1000, 800]),
            Err(CameraError::InvalidValue)
        ));
        let projected = camera.view_projection().transform_point3(world.extend(0.0));
        let viewport = camera.viewport([1000, 800]).unwrap();
        near(
            screen,
            Vec2::new(
                viewport.x as f32 + (projected.x + 1.0) * viewport.width as f32 / 2.0,
                viewport.y as f32 + (1.0 - projected.y) * viewport.height as f32 / 2.0,
            ),
        );
    }

    #[test]
    fn camera_bounds_follow_and_smoothing_are_consistent() {
        let mut camera = Camera2d::new([100, 50]).unwrap();
        let bounds = Bounds2::new(Vec2::ZERO, Vec2::new(200.0, 100.0)).unwrap();
        assert!(bounds.contains(Vec2::new(200.0, 100.0)));
        camera.set_bounds(Some(bounds)).unwrap();
        camera.follow(Vec2::new(1000.0, -1000.0)).unwrap();
        near(camera.position(), Vec2::new(150.0, 25.0));
        camera.set_zoom(0.25).unwrap();
        near(camera.position(), Vec2::new(100.0, 50.0));
        camera.set_bounds(None).unwrap();
        camera.set_zoom(1.0).unwrap();
        camera.set_position(Vec2::ZERO).unwrap();
        let mut two_steps = camera.clone();
        camera
            .follow_smooth(Vec2::new(100.0, 0.0), 3.0, 1.0)
            .unwrap();
        two_steps
            .follow_smooth(Vec2::new(100.0, 0.0), 3.0, 0.5)
            .unwrap();
        two_steps
            .follow_smooth(Vec2::new(100.0, 0.0), 3.0, 0.5)
            .unwrap();
        near(camera.position(), two_steps.position());
        assert!(camera.follow_smooth(Vec2::ZERO, -1.0, 1.0).is_err());
    }

    #[test]
    fn snapping_stabilizes_rendered_camera_and_mouse_uses_physical_pixels() {
        let mut camera = Camera2d::new([320, 180]).unwrap();
        camera.set_position(Vec2::new(0.49, 0.0)).unwrap();
        near(camera.rendered_position(), Vec2::ZERO);
        camera.set_position(Vec2::new(0.51, 0.0)).unwrap();
        near(camera.rendered_position(), Vec2::X);
        let mut input = Input::new(Default::default()).unwrap();
        input.set_focused(true);
        input.cursor_moved(PhysicalPosition::new(500.0, 400.0));
        near(
            camera
                .mouse_world_position(&input, [1000, 800])
                .unwrap()
                .unwrap(),
            Vec2::X,
        );
        input.cursor_moved(PhysicalPosition::new(5.0, 5.0));
        assert_eq!(
            camera.mouse_world_position(&input, [1000, 800]).unwrap(),
            None
        );
    }

    #[test]
    fn invalid_camera_values_do_not_modify_the_previous_state() {
        assert!(matches!(
            Camera2d::new([0, 180]),
            Err(CameraError::InvalidResolution)
        ));
        assert!(Bounds2::new(Vec2::ZERO, Vec2::ZERO).is_err());
        let mut camera = Camera2d::new([320, 180]).unwrap();
        let original = camera.clone();
        assert!(camera.set_zoom(0.0).is_err());
        assert!(camera.set_position(Vec2::splat(f32::INFINITY)).is_err());
        assert_eq!(camera, original);
        camera.set_position(Vec2::splat(1.0e30)).unwrap();
        let original = camera.clone();
        assert!(camera.set_zoom(1.0e30).is_err());
        assert_eq!(camera, original);
    }
}
