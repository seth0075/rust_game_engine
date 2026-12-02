use std::collections::VecDeque;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::DialogueError;
use super::conditions::require_name;

/// One scripted action. The host resolves character, map, animation, camera,
/// dialogue, and object identifiers against the active game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CutsceneCommand {
    /// Wait in simulation time.
    Wait { millis: u64 },
    /// Move a character to a tile.
    Move {
        character: String,
        map: String,
        x: i32,
        y: i32,
    },
    /// Play a named animation.
    Animate {
        character: String,
        animation: String,
    },
    /// Move the camera to a world position.
    Camera { x: f32, y: f32, millis: u64 },
    /// Open a named dialogue and wait until it finishes.
    Dialogue { id: String },
    /// Create a world object.
    Spawn {
        id: String,
        x: i32,
        y: i32,
        rotation: u8,
    },
    /// Execute commands in order.
    Sequence { commands: Vec<CutsceneCommand> },
    /// Execute all branches concurrently.
    Parallel { commands: Vec<CutsceneCommand> },
}

impl CutsceneCommand {
    fn validate(&self) -> Result<(), DialogueError> {
        match self {
            Self::Move { character, map, .. } => {
                require_name(character)?;
                require_name(map)
            }
            Self::Animate {
                character,
                animation,
            } => {
                require_name(character)?;
                require_name(animation)
            }
            Self::Camera { x, y, .. } if !x.is_finite() || !y.is_finite() => Err(
                DialogueError::Invalid("camera position must be finite".into()),
            ),
            Self::Dialogue { id } => require_name(id),
            Self::Spawn { id, rotation, .. } => {
                require_name(id)?;
                if *rotation > 3 {
                    return Err(DialogueError::Invalid(
                        "object rotation must be 0..=3".into(),
                    ));
                }
                Ok(())
            }
            Self::Sequence { commands } | Self::Parallel { commands } => {
                for command in commands {
                    command.validate()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Result of advancing a host-controlled command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutsceneProgress {
    /// The command remains active.
    Running,
    /// The command finished; this much of the supplied time was unused.
    Finished(Duration),
}

/// Integrates cutscenes with game-specific navigation, dialogue, camera and
/// object systems. Every successful `start` must return a distinct active
/// handle. The host owns the input lock between `begin` and `end`; cleanup
/// methods must be safe to retry if they return an error.
pub trait CutsceneHost {
    /// Enter cutscene mode, saving any state that must be restored.
    fn begin(&mut self) -> Result<(), DialogueError>;
    /// Start a movement, animation, camera, dialogue, or object command.
    fn start(&mut self, command: &CutsceneCommand) -> Result<u64, DialogueError>;
    /// Advance a started command by at most `delta`.
    fn advance(&mut self, handle: u64, delta: Duration) -> Result<CutsceneProgress, DialogueError>;
    /// Release resources for a completed command.
    fn finish(&mut self, handle: u64) -> Result<(), DialogueError>;
    /// Stop and clean up an active command during a skip.
    fn cancel(&mut self, handle: u64) -> Result<(), DialogueError>;
    /// Restore the input/camera state saved by `begin`.
    fn end(&mut self, skipped: bool) -> Result<(), DialogueError>;
}

/// State of a scripted sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutsceneStatus {
    /// Commands are still running.
    Running,
    /// An update failed; call `skip` to clean up active commands and input.
    Failed,
    /// All commands finished and cleanup succeeded.
    Completed,
    /// Active commands were cancelled and cleanup succeeded.
    Skipped,
}

#[derive(Debug, Clone)]
enum Task {
    Done,
    Wait(Duration),
    External {
        command: CutsceneCommand,
        handle: Option<u64>,
    },
    Sequence(VecDeque<Task>),
    Parallel(Vec<Task>),
}

impl Task {
    fn new(command: CutsceneCommand) -> Self {
        match command {
            CutsceneCommand::Wait { millis } => Self::Wait(Duration::from_millis(millis)),
            CutsceneCommand::Sequence { commands } => {
                Self::Sequence(commands.into_iter().map(Self::new).collect())
            }
            CutsceneCommand::Parallel { commands } => {
                Self::Parallel(commands.into_iter().map(Self::new).collect())
            }
            command => Self::External {
                command,
                handle: None,
            },
        }
    }

    fn tick(
        &mut self,
        host: &mut impl CutsceneHost,
        delta: Duration,
    ) -> Result<CutsceneProgress, DialogueError> {
        match self {
            Self::Done => Ok(CutsceneProgress::Finished(delta)),
            Self::Wait(remaining) => {
                if delta >= *remaining {
                    let unused = delta - *remaining;
                    *self = Self::Done;
                    Ok(CutsceneProgress::Finished(unused))
                } else {
                    *remaining -= delta;
                    Ok(CutsceneProgress::Running)
                }
            }
            Self::External { command, handle } => {
                let id = match *handle {
                    Some(id) => id,
                    None => {
                        let id = host.start(command)?;
                        *handle = Some(id);
                        id
                    }
                };
                match host.advance(id, delta)? {
                    CutsceneProgress::Running => Ok(CutsceneProgress::Running),
                    CutsceneProgress::Finished(unused) => {
                        if unused > delta {
                            return Err(DialogueError::Invalid(
                                "host returned more unused time than supplied".into(),
                            ));
                        }
                        host.finish(id)?;
                        *self = Self::Done;
                        Ok(CutsceneProgress::Finished(unused))
                    }
                }
            }
            Self::Sequence(tasks) => {
                let mut unused = delta;
                while let Some(task) = tasks.front_mut() {
                    match task.tick(host, unused)? {
                        CutsceneProgress::Running => return Ok(CutsceneProgress::Running),
                        CutsceneProgress::Finished(rest) => {
                            unused = rest;
                            tasks.pop_front();
                        }
                    }
                }
                *self = Self::Done;
                Ok(CutsceneProgress::Finished(unused))
            }
            Self::Parallel(tasks) => {
                let mut remaining = delta;
                let mut running = false;
                // Every live branch sees the same interval; the group finishes
                // when its slowest branch finishes.
                for task in tasks.iter_mut().filter(|task| !matches!(task, Self::Done)) {
                    match task.tick(host, delta)? {
                        CutsceneProgress::Running => running = true,
                        CutsceneProgress::Finished(unused) => remaining = remaining.min(unused),
                    }
                }
                if running {
                    Ok(CutsceneProgress::Running)
                } else {
                    *self = Self::Done;
                    Ok(CutsceneProgress::Finished(remaining))
                }
            }
        }
    }

    fn cancel(&mut self, host: &mut impl CutsceneHost) -> Result<(), DialogueError> {
        match self {
            Self::External {
                handle: Some(id), ..
            } => host.cancel(*id)?,
            Self::Sequence(tasks) => {
                for task in tasks {
                    task.cancel(host)?;
                }
            }
            Self::Parallel(tasks) => {
                for task in tasks {
                    task.cancel(host)?;
                }
            }
            _ => {}
        }
        *self = Self::Done;
        Ok(())
    }
}

/// Executes scripted commands. The host must call `skip` on interruption or
/// error to release active commands and restore input.
pub struct Cutscene {
    task: Task,
    status: CutsceneStatus,
}

impl Cutscene {
    /// Validates commands and enters the host's cutscene mode.
    pub fn start(
        commands: Vec<CutsceneCommand>,
        host: &mut impl CutsceneHost,
    ) -> Result<Self, DialogueError> {
        for command in &commands {
            command.validate()?;
        }
        host.begin()?;
        Ok(Self {
            task: Task::new(CutsceneCommand::Sequence { commands }),
            status: CutsceneStatus::Running,
        })
    }

    /// Current execution status.
    pub fn status(&self) -> CutsceneStatus {
        self.status
    }

    /// Advances the sequence. On error, call `skip` to release host state.
    pub fn tick(
        &mut self,
        delta: Duration,
        host: &mut impl CutsceneHost,
    ) -> Result<CutsceneStatus, DialogueError> {
        if self.status == CutsceneStatus::Failed {
            return Err(DialogueError::Invalid(
                "failed cutscene must be skipped".into(),
            ));
        }
        if self.status == CutsceneStatus::Running {
            match self.task.tick(host, delta) {
                Err(error) => {
                    self.status = CutsceneStatus::Failed;
                    return Err(error);
                }
                Ok(CutsceneProgress::Finished(_)) => {
                    if let Err(error) = host.end(false) {
                        self.status = CutsceneStatus::Failed;
                        return Err(error);
                    }
                    self.status = CutsceneStatus::Completed;
                }
                Ok(CutsceneProgress::Running) => {}
            }
        }
        Ok(self.status)
    }

    /// Cancels active commands and restores host state. Commands not yet
    /// started are intentionally not executed.
    pub fn skip(&mut self, host: &mut impl CutsceneHost) -> Result<CutsceneStatus, DialogueError> {
        if matches!(
            self.status,
            CutsceneStatus::Running | CutsceneStatus::Failed
        ) {
            self.status = CutsceneStatus::Failed;
            self.task.cancel(host)?;
            host.end(true)?;
            self.status = CutsceneStatus::Skipped;
        }
        Ok(self.status)
    }
}
