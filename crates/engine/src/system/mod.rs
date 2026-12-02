//! Systems, stages, and the schedule that runs them.
//!
//! A *system* is a function (or closure) that receives `&mut World` and does
//! one job: move characters, advance animations, react to events. A
//! [`Schedule`] owns systems and runs them once per [`run`](Schedule::run) call:
//!
//! 1. Systems are grouped into [`Stage`]s, which always run in the order
//!    `First`, `PreUpdate`, `Update`, `PostUpdate`, `Last`.
//! 2. Inside a stage, systems run in registration order unless an ordering
//!    constraint ([`SystemConfig::before`] / [`after`](SystemConfig::after))
//!    says otherwise.
//! 3. A system with run conditions ([`SystemConfig::run_if`]) is skipped
//!    unless all of them return true.
//! 4. After every stage the world's deferred commands are applied, so
//!    changes queued in one stage are visible to the next.

use std::collections::HashMap;
use std::error::Error;

use crate::{CommandError, World};

mod builtin;

pub use builtin::{
    EntityAnimationEvent, animation_system, asset_system, collision_system,
    movement_animation_system, resource_exists,
};

/// The error a system may return. Boxing lets each system use its own error type.
pub type SystemError = Box<dyn Error + Send + Sync + 'static>;

/// Result type for systems.
pub type SystemResult = Result<(), SystemError>;

/// The interface every system implements.
///
/// Closures and functions of the form `FnMut(&mut World) -> SystemResult`
/// implement it automatically, so most systems are written as plain functions.
pub trait System {
    /// Runs the system once.
    fn run(&mut self, world: &mut World) -> SystemResult;
}

// A blanket implementation: every matching closure is a System. FnMut (rather
// than Fn) lets a system keep its own state, such as an event cursor.
impl<F> System for F
where
    F: FnMut(&mut World) -> SystemResult,
{
    fn run(&mut self, world: &mut World) -> SystemResult {
        self(world)
    }
}

/// A coarse phase of a schedule run. Stages run in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Housekeeping that must happen before anything else.
    First,
    /// Gather input and prepare state.
    PreUpdate,
    /// The main logic. This is the default stage.
    Update,
    /// Reactions to what happened in `Update`, such as collision responses.
    PostUpdate,
    /// Cleanup and reporting.
    Last,
}

impl Stage {
    /// Every stage, in execution order.
    pub const ALL: [Stage; 5] = [
        Stage::First,
        Stage::PreUpdate,
        Stage::Update,
        Stage::PostUpdate,
        Stage::Last,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

type Condition = Box<dyn FnMut(&World) -> bool>;

/// A system together with its name, stage, ordering constraints, and conditions.
pub struct SystemConfig {
    name: String,
    system: Box<dyn System>,
    stage: Stage,
    before: Vec<String>,
    after: Vec<String>,
    conditions: Vec<Condition>,
}

impl SystemConfig {
    /// Describes a system. Names identify systems in constraints and errors
    /// and must be unique within a schedule. The stage defaults to `Update`.
    pub fn new(name: impl Into<String>, system: impl System + 'static) -> Self {
        Self {
            name: name.into(),
            system: Box::new(system),
            stage: Stage::Update,
            before: Vec::new(),
            after: Vec::new(),
            conditions: Vec::new(),
        }
    }

    /// Puts the system in a stage.
    pub fn stage(mut self, stage: Stage) -> Self {
        self.stage = stage;
        self
    }

    /// Requires this system to run before the named one (in the same stage).
    pub fn before(mut self, name: impl Into<String>) -> Self {
        self.before.push(name.into());
        self
    }

    /// Requires this system to run after the named one (in the same stage).
    pub fn after(mut self, name: impl Into<String>) -> Self {
        self.after.push(name.into());
        self
    }

    /// Runs the system only when `condition` returns true. Several
    /// conditions combine with "and", checked in the order added.
    pub fn run_if(mut self, condition: impl FnMut(&World) -> bool + 'static) -> Self {
        self.conditions.push(Box::new(condition));
        self
    }
}

/// Errors from building or running a schedule.
#[derive(Debug, thiserror::Error)]
pub enum ScheduleError {
    /// Two systems were registered with the same name.
    #[error("a system named {0:?} is already registered")]
    DuplicateSystem(String),
    /// An ordering constraint names a system that does not exist.
    #[error("system {system:?} is ordered against unknown system {other:?}")]
    UnknownSystem { system: String, other: String },
    /// A constraint asks for an order that the stages make impossible.
    #[error("{before:?} must run before {after:?}, but its stage runs later")]
    StageConflict { before: String, after: String },
    /// Ordering constraints form a loop, so no valid order exists.
    #[error("ordering constraints form a cycle among systems {0:?}")]
    Cycle(Vec<String>),
    /// A system returned an error; the rest of the run was abandoned.
    #[error("system {name:?} failed: {source}")]
    System {
        name: String,
        #[source]
        source: SystemError,
    },
    /// Deferred commands failed to apply at the end of a stage.
    #[error("applying deferred commands after stage {stage:?} failed: {source}")]
    Commands {
        stage: Stage,
        #[source]
        source: CommandError,
    },
}

/// An ordered collection of systems.
#[derive(Default)]
pub struct Schedule {
    systems: Vec<SystemConfig>,
    // Cached execution order, one list of system indices per stage. It is
    // cleared whenever a system is added.
    order: Option<Vec<Vec<usize>>>,
    updates_events: bool,
    profiling: bool,
    timings: Vec<SystemTiming>,
}

/// CPU time spent executing one system in the most recent schedule run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemTiming {
    /// Registered system name.
    pub name: String,
    /// System execution time, excluding its conditions.
    pub elapsed: std::time::Duration,
}

impl std::fmt::Debug for Schedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.systems.iter().map(|s| (&s.name, s.stage)))
            .finish()
    }
}

impl Schedule {
    /// Creates an empty schedule.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enables or disables per-system timing. Disabled by default.
    pub fn set_profiling(&mut self, enabled: bool) {
        self.profiling = enabled;
        if !enabled {
            self.timings.clear();
        }
    }

    /// Timings for systems executed in the latest run, including a failed system.
    pub fn timings(&self) -> &[SystemTiming] {
        &self.timings
    }

    /// Makes every run begin by advancing the world's event queues
    /// ([`World::update_events`]). Enable it on exactly one schedule per
    /// world, normally the one that runs once per frame.
    pub fn updates_events(mut self, enabled: bool) -> Self {
        self.updates_events = enabled;
        self
    }

    /// Registers a system. Fails if the name is already used.
    pub fn add_system(&mut self, config: SystemConfig) -> Result<&mut Self, ScheduleError> {
        if self.systems.iter().any(|s| s.name == config.name) {
            return Err(ScheduleError::DuplicateSystem(config.name));
        }
        self.systems.push(config);
        self.order = None;
        Ok(self)
    }

    /// Number of registered systems.
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// Whether no systems are registered.
    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// System names in the order they will run, or the reason no order exists.
    pub fn execution_order(&mut self) -> Result<Vec<&str>, ScheduleError> {
        self.ensure_order()?;
        let order = self.order.as_ref().expect("order was just resolved");
        Ok(order
            .iter()
            .flatten()
            .map(|&i| self.systems[i].name.as_str())
            .collect())
    }

    /// Runs every system once, stopping at the first error.
    pub fn run(&mut self, world: &mut World) -> Result<(), ScheduleError> {
        self.timings.clear();
        self.ensure_order()?;
        if self.updates_events {
            world.update_events();
        }
        // Destructuring borrows the two fields separately.
        let Self {
            systems,
            order,
            profiling,
            timings,
            ..
        } = self;
        let order = order.as_ref().expect("order was just resolved");
        for (stage, indices) in Stage::ALL.into_iter().zip(order) {
            for &i in indices {
                let config = &mut systems[i];
                if !config.conditions.iter_mut().all(|check| check(world)) {
                    continue;
                }
                let start = profiling.then(std::time::Instant::now);
                let result = config.system.run(world);
                if let Some(start) = start {
                    timings.push(SystemTiming {
                        name: config.name.clone(),
                        elapsed: start.elapsed(),
                    });
                }
                result.map_err(|source| ScheduleError::System {
                    name: config.name.clone(),
                    source,
                })?;
            }
            // The synchronization point: queued spawns, despawns, and
            // component changes take effect before the next stage starts.
            world
                .apply_commands()
                .map_err(|source| ScheduleError::Commands { stage, source })?;
        }
        Ok(())
    }

    fn ensure_order(&mut self) -> Result<(), ScheduleError> {
        if self.order.is_none() {
            self.order = Some(self.resolve()?);
        }
        Ok(())
    }

    // Orders each stage with a topological sort that, among systems whose
    // constraints are satisfied, always picks the earliest registered.
    fn resolve(&self) -> Result<Vec<Vec<usize>>, ScheduleError> {
        let by_name: HashMap<&str, usize> = self
            .systems
            .iter()
            .enumerate()
            .map(|(i, s)| (s.name.as_str(), i))
            .collect();
        let find = |system: &SystemConfig, other: &str| {
            by_name
                .get(other)
                .copied()
                .ok_or_else(|| ScheduleError::UnknownSystem {
                    system: system.name.clone(),
                    other: other.to_owned(),
                })
        };
        // required[i] lists the systems that must finish before system i.
        let mut required: Vec<Vec<usize>> = vec![Vec::new(); self.systems.len()];
        let mut constrain = |first: usize, second: usize| {
            let (a, b) = (&self.systems[first], &self.systems[second]);
            if a.stage > b.stage {
                return Err(ScheduleError::StageConflict {
                    before: a.name.clone(),
                    after: b.name.clone(),
                });
            }
            // Different stages already run in the requested order.
            if a.stage == b.stage {
                required[second].push(first);
            }
            Ok(())
        };
        for (i, system) in self.systems.iter().enumerate() {
            for name in &system.after {
                constrain(find(system, name)?, i)?;
            }
            for name in &system.before {
                constrain(i, find(system, name)?)?;
            }
        }

        let mut order = vec![Vec::new(); Stage::ALL.len()];
        for stage in Stage::ALL {
            let mut waiting: Vec<usize> = (0..self.systems.len())
                .filter(|&i| self.systems[i].stage == stage)
                .collect();
            let placed = &mut order[stage.index()];
            while !waiting.is_empty() {
                let Some(position) = waiting
                    .iter()
                    .position(|&i| required[i].iter().all(|r| placed.contains(r)))
                else {
                    let names = waiting
                        .iter()
                        .map(|&i| self.systems[i].name.clone())
                        .collect();
                    return Err(ScheduleError::Cycle(names));
                };
                placed.push(waiting.remove(position));
            }
        }
        Ok(order)
    }
}

#[cfg(test)]
mod tests;
