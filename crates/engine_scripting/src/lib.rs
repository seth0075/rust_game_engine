//! Bounded scripting and gameplay integration.

#![deny(unreachable_pub)]

mod script;

pub use script::{
    ScriptAction, ScriptItemHandler, ScriptMessage, ScriptRuntime, apply_script_actions,
    dispatch_script_interaction,
};
