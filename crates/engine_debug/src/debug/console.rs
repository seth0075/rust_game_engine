use std::collections::{BTreeMap, VecDeque};

use crate::{
    Character, Entity, Time, Transform2d, Ui, UiError, UiId, UiLayout, Vec2, WidgetEvent,
    WidgetEventKind, World,
};

/// Console parsing, registration, and command errors.
#[derive(Debug, thiserror::Error)]
pub enum ConsoleError {
    /// Invalid command syntax or registration.
    #[error("{0}")]
    Invalid(String),
    /// No command was registered for this name.
    #[error("unknown command {0:?}")]
    Unknown(String),
    /// The command failed.
    #[error("command {name:?} failed: {message}")]
    Command { name: String, message: String },
    /// Building the interface failed.
    #[error(transparent)]
    Ui(#[from] UiError),
}

/// Parses whitespace-separated arguments with single/double quotes and backslash escapes.
pub fn parse_command(input: &str) -> Result<Vec<String>, ConsoleError> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escape = false;
    let mut started = false;
    for ch in input.chars() {
        if escape {
            current.push(ch);
            escape = false;
            started = true;
        } else if ch == '\\' {
            escape = true;
            started = true;
        } else if let Some(delimiter) = quote {
            if ch == delimiter {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            started = true;
        } else if ch.is_whitespace() {
            if started {
                args.push(std::mem::take(&mut current));
                started = false;
            }
        } else {
            current.push(ch);
            started = true;
        }
    }
    if escape || quote.is_some() {
        return Err(ConsoleError::Invalid("unfinished escape or quote".into()));
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

type Handler = Box<dyn FnMut(&mut World, &[String]) -> Result<String, String>>;

/// Explicitly registered developer commands, history, and output.
#[derive(Default)]
pub struct Console {
    commands: BTreeMap<String, Handler>,
    history: VecDeque<String>,
    output: VecDeque<String>,
}

impl Console {
    /// Creates an empty console; it is not exposed unless the host displays it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers opt-in `spawn`, `teleport`, `pause`, `resume`, and `step` commands.
    /// Entity arguments use `index:generation`. Spawn creates a basic object;
    /// games can register prefab-specific commands separately.
    pub fn register_engine_commands(&mut self) -> Result<(), ConsoleError> {
        for name in ["spawn", "teleport", "pause", "resume", "step"] {
            if self.commands.contains_key(name) {
                return Err(ConsoleError::Invalid(format!(
                    "command {name:?} already exists"
                )));
            }
        }
        self.register("spawn", |world, args| {
            if args.len() != 2 {
                return Err("usage: spawn <x> <y>".into());
            }
            let position = Self::parse_position(&args[0], &args[1])?;
            let entity = world
                .spawn_object(Transform2d {
                    position,
                    ..Transform2d::default()
                })
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "spawned {}:{}",
                entity.index(),
                entity.generation()
            ))
        })?;
        self.register("teleport", |world, args| {
            if args.len() != 3 {
                return Err("usage: teleport <index:generation> <x> <y>".into());
            }
            let entity = Self::find_entity(world, &args[0])?;
            let position = Self::parse_position(&args[1], &args[2])?;
            if world.has::<Character>(entity) {
                world
                    .teleport_character(entity, position)
                    .map_err(|e| e.to_string())?;
            } else {
                if world.parent(entity).is_some() {
                    return Err("teleport requires an unparented object".into());
                }
                let mut transform = *world
                    .get::<Transform2d>(entity)
                    .ok_or("entity has no transform")?;
                transform.position = position;
                world
                    .set_transform(entity, transform)
                    .map_err(|e| e.to_string())?;
            }
            Ok(format!(
                "teleported {}:{}",
                entity.index(),
                entity.generation()
            ))
        })?;
        for (name, action) in [("pause", 0), ("resume", 1), ("step", 2)] {
            self.register(name, move |world, args| {
                if !args.is_empty() {
                    return Err(format!("usage: {name}"));
                }
                let mut time = world.resource_mut::<Time>().map_err(|e| e.to_string())?;
                match action {
                    0 => time.set_paused(true),
                    1 => time.set_paused(false),
                    _ => time.request_step().map_err(|e| e.to_string())?,
                }
                Ok(format!("{name} requested"))
            })?;
        }
        Ok(())
    }

    /// Registers a lowercase ASCII command name.
    pub fn register(
        &mut self,
        name: &str,
        handler: impl FnMut(&mut World, &[String]) -> Result<String, String> + 'static,
    ) -> Result<(), ConsoleError> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || self.commands.contains_key(name)
        {
            return Err(ConsoleError::Invalid(
                "invalid or duplicate command name".into(),
            ));
        }
        self.commands.insert(name.into(), Box::new(handler));
        Ok(())
    }

    fn find_entity(world: &World, input: &str) -> Result<Entity, String> {
        let (index, generation) = input
            .split_once(':')
            .ok_or("entity must be index:generation")?;
        let index: u32 = index.parse().map_err(|_| "invalid entity index")?;
        let generation: u32 = generation
            .parse()
            .map_err(|_| "invalid entity generation")?;
        world
            .entities()
            .find(|entity| entity.index() == index && entity.generation() == generation)
            .ok_or_else(|| format!("entity {input} not found"))
    }

    fn parse_position(x: &str, y: &str) -> Result<Vec2, String> {
        let position = Vec2::new(
            x.parse().map_err(|_| "invalid x coordinate")?,
            y.parse().map_err(|_| "invalid y coordinate")?,
        );
        if !position.is_finite() {
            return Err("position must be finite".into());
        }
        Ok(position)
    }

    /// Returns registered command names matching a prefix.
    pub fn autocomplete(&self, prefix: &str) -> Vec<&str> {
        self.commands
            .keys()
            .filter(|name| name.starts_with(prefix))
            .map(String::as_str)
            .collect()
    }

    /// Previously submitted commands, oldest first (up to 100).
    pub fn history(&self) -> &VecDeque<String> {
        &self.history
    }

    /// Recent command output and errors, oldest first (up to 100).
    pub fn output(&self) -> &VecDeque<String> {
        &self.output
    }

    /// Parses and runs a command; errors are returned and recorded for display.
    pub fn execute(&mut self, world: &mut World, input: &str) -> Result<String, ConsoleError> {
        if !input.trim().is_empty() {
            push_bounded(&mut self.history, input.to_owned());
        }
        let result = (|| {
            let args = parse_command(input)?;
            let (name, args) = args
                .split_first()
                .ok_or_else(|| ConsoleError::Invalid("empty command".into()))?;
            let handler = self
                .commands
                .get_mut(name)
                .ok_or_else(|| ConsoleError::Unknown(name.clone()))?;
            handler(world, args).map_err(|message| ConsoleError::Command {
                name: name.clone(),
                message,
            })
        })();
        match &result {
            Ok(message) => push_bounded(&mut self.output, message.clone()),
            Err(error) => push_bounded(&mut self.output, error.to_string()),
        }
        result
    }
}

fn push_bounded(queue: &mut VecDeque<String>, value: String) {
    if queue.len() == 100 {
        queue.pop_front();
    }
    queue.push_back(value);
}

/// A console panel using the existing UI text-input widget.
pub struct ConsoleView {
    root: UiId,
    input: UiId,
}

impl ConsoleView {
    /// Builds a panel displaying recent output and a command input.
    pub fn build(ui: &mut Ui, console: &Console) -> Result<Self, ConsoleError> {
        let root = ui.add_panel(None, UiLayout::vertical(2.0))?;
        for line in console.output().iter().rev().take(10).rev() {
            ui.add_label(Some(root), line)?;
        }
        let input = ui.add_text_input(Some(root), "command", 320.0, Some(1024))?;
        Ok(Self { root, input })
    }

    /// Root panel, for placement or removal.
    pub fn root(&self) -> UiId {
        self.root
    }

    /// Input widget, for focus and host-managed history/autocomplete.
    pub fn input(&self) -> UiId {
        self.input
    }

    /// Executes submitted text and clears the input, returning every result.
    pub fn handle_events(
        &self,
        ui: &mut Ui,
        console: &mut Console,
        world: &mut World,
        events: &[WidgetEvent],
    ) -> Result<Vec<Result<String, ConsoleError>>, UiError> {
        let mut results = Vec::new();
        for event in events {
            if event.widget == self.input
                && let WidgetEventKind::TextSubmitted(text) = &event.kind
            {
                results.push(console.execute(world, text));
                ui.set_text_value(self.input, "")?;
            }
        }
        Ok(results)
    }
}
