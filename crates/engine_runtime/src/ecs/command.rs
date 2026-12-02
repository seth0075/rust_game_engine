//! Deferred commands: changes to the world that are queued now and applied
//! later, at a synchronization point.
//!
//! While a query is running the world is borrowed, so systems cannot spawn,
//! despawn, or add and remove components from inside it. They queue those
//! changes in a [`CommandBuffer`] instead, and the buffer is applied once the
//! borrow has ended. [`Schedule`](crate::Schedule) applies the world's own
//! buffer after every stage.

use std::error::Error;
use std::fmt;

use super::{Component, Entity, World};

/// Any error produced while applying a command.
pub type BoxedError = Box<dyn Error + Send + Sync>;

/// One or more queued commands failed. All commands are still attempted, so a
/// single stale entity does not stop the rest of the buffer.
#[derive(Debug)]
pub struct CommandError {
    /// How many commands succeeded.
    pub applied: usize,
    /// The failures, in the order the commands were queued.
    pub failures: Vec<BoxedError>,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} deferred command(s) failed and {} succeeded; first failure: {}",
            self.failures.len(),
            self.applied,
            self.failures
                .first()
                .map_or_else(String::new, ToString::to_string)
        )
    }
}

impl Error for CommandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.failures
            .first()
            .map(|error| error.as_ref() as &(dyn Error + 'static))
    }
}

// Which entity a command acts on. A freshly queued spawn has no handle yet,
// so later commands refer to it by the position of its Spawn command.
#[derive(Debug, Clone, Copy)]
enum Target {
    Existing(Entity),
    Spawned(usize),
}

// Boxed closures let one enum hold commands for any component type.
type EntityAction = Box<dyn FnOnce(&mut World, Entity) -> Result<(), BoxedError>>;
type WorldAction = Box<dyn FnOnce(&mut World) -> Result<(), BoxedError>>;

enum Command {
    Spawn,
    OnEntity(Target, EntityAction),
    Custom(WorldAction),
}

/// A queue of world changes, applied in the order they were queued.
#[derive(Default)]
pub struct CommandBuffer {
    commands: Vec<Command>,
    spawns: usize,
}

impl fmt::Debug for CommandBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandBuffer")
            .field("queued", &self.commands.len())
            .finish()
    }
}

impl CommandBuffer {
    /// Creates an empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of queued commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Whether nothing is queued.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Queues the creation of an entity. Chain further calls on the result to
    /// give it components; the entity handle exists only after
    /// [`apply`](Self::apply).
    pub fn spawn(&mut self) -> EntityCommands<'_> {
        let index = self.spawns;
        self.spawns += 1;
        self.commands.push(Command::Spawn);
        EntityCommands {
            buffer: self,
            target: Target::Spawned(index),
        }
    }

    /// Queues changes to an entity that already exists.
    pub fn entity(&mut self, entity: Entity) -> EntityCommands<'_> {
        EntityCommands {
            buffer: self,
            target: Target::Existing(entity),
        }
    }

    /// Queues an arbitrary change to the world.
    pub fn push<E: Into<BoxedError>>(
        &mut self,
        command: impl FnOnce(&mut World) -> Result<(), E> + 'static,
    ) {
        self.commands.push(Command::Custom(Box::new(move |world| {
            command(world).map_err(Into::into)
        })));
    }

    /// Applies every queued command to the world and empties the buffer.
    ///
    /// Returns how many commands succeeded, or a [`CommandError`] listing the
    /// failures (the rest of the buffer is still applied).
    pub fn apply(self, world: &mut World) -> Result<usize, CommandError> {
        // None marks a spawn that failed, so commands aimed at it fail too.
        let mut spawned: Vec<Option<Entity>> = Vec::with_capacity(self.spawns);
        let mut applied = 0;
        let mut failures: Vec<BoxedError> = Vec::new();
        for command in self.commands {
            let result = match command {
                Command::Spawn => match world.spawn() {
                    Ok(entity) => {
                        spawned.push(Some(entity));
                        Ok(())
                    }
                    Err(error) => {
                        spawned.push(None);
                        Err(error.into())
                    }
                },
                Command::OnEntity(target, run) => match target {
                    Target::Existing(entity) => run(world, entity),
                    Target::Spawned(index) => match spawned.get(index).copied().flatten() {
                        Some(entity) => run(world, entity),
                        None => Err("the entity this command targets could not be spawned".into()),
                    },
                },
                Command::Custom(run) => run(world),
            };
            match result {
                Ok(()) => applied += 1,
                Err(error) => failures.push(error),
            }
        }
        if failures.is_empty() {
            Ok(applied)
        } else {
            Err(CommandError { applied, failures })
        }
    }
}

/// Queues changes for one entity. Every method returns `&mut Self` so calls
/// can be chained.
pub struct EntityCommands<'a> {
    buffer: &'a mut CommandBuffer,
    target: Target,
}

impl EntityCommands<'_> {
    /// Queues adding (or replacing) a component.
    pub fn insert<T: Component>(&mut self, component: T) -> &mut Self {
        self.with(move |world, entity| world.insert(entity, component).map(|_| ()))
    }

    /// Queues removing a component. Removing a missing component is not an error.
    pub fn remove<T: Component>(&mut self) -> &mut Self {
        self.with(|world, entity| world.remove::<T>(entity).map(|_| ()))
    }

    /// Queues destroying only this entity.
    pub fn despawn(&mut self) -> &mut Self {
        self.with(|world, entity| world.despawn(entity))
    }

    /// Queues destroying this entity and all of its descendants.
    pub fn destroy(&mut self) -> &mut Self {
        self.with(|world, entity| world.destroy(entity).map(|_| ()))
    }

    /// Queues any change that needs the entity, such as attaching it to a parent.
    pub fn with<E: Into<BoxedError>>(
        &mut self,
        command: impl FnOnce(&mut World, Entity) -> Result<(), E> + 'static,
    ) -> &mut Self {
        self.buffer.commands.push(Command::OnEntity(
            self.target,
            Box::new(move |world, entity| command(world, entity).map_err(Into::into)),
        ));
        self
    }
}
