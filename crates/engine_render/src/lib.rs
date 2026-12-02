//! Rendering foundations shared with the engine runtime.

#![deny(unreachable_pub)]

pub mod camera;

pub use camera::{Bounds2, Camera2d, CameraError, CameraRenderMode, Viewport};
