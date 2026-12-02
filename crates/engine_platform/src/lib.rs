//! Platform input handling shared by the engine runtime.

#![deny(unreachable_pub)]

pub mod input;

pub use input::{
    ActionState, AxisBinding, GamepadAxis, GamepadButton, GamepadError, Input, InputButton,
    InputConfig, InputContext, InputError, KeyCode, MouseButton,
};
