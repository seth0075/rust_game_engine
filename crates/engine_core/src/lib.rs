//! Shared, platform-independent engine foundations.

#![deny(unreachable_pub)]

pub mod events;
pub mod time;

pub use events::{EventCursor, Events};
pub use time::{
    Cooldown, FIXED_DELTA, MAX_FIXED_UPDATES, MAX_FRAME_DELTA, Time, TimeError, Timer, interpolate,
};
