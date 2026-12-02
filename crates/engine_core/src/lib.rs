//! Shared, platform-independent engine foundations.

#![deny(unreachable_pub)]

pub mod ecs;
pub mod events;
pub mod resources;
pub mod time;

pub use ecs::{Component, EcsError, Entities, Entity};
pub use events::{EventCursor, Events};
pub use resources::{ResourceError, Resources};
pub use time::{
    Cooldown, FIXED_DELTA, MAX_FIXED_UPDATES, MAX_FRAME_DELTA, Time, TimeError, Timer, interpolate,
};
