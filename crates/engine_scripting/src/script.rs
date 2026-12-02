use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

use rhai::packages::{
    ArithmeticPackage, BasicArrayPackage, BasicMapPackage, BasicStringPackage, LogicPackage,
    Package,
};
use rhai::{AST, Dynamic, Engine, Map, Scope};
use rust_game_engine::{Entity, Events, World};
use serde::Deserialize;

use engine_gameplay::{
    GameState, InteractionEvent, InteractionEventKind, ItemHandler, ItemId, ItemUseError,
    UseRequest, UseResult,
};

use engine_modding::{ContentId, ModError, PackSet};

const MAX_SOURCE_BYTES: u64 = 64 * 1024;
const MAX_OPERATIONS: u64 = 20_000;
const MAX_ACTIONS: usize = 128;
const MAX_TEXT: usize = 4096;

/// A safe, declarative result returned by a script.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScriptAction {
    /// Change a persistent flag.
    SetFlag { name: String, value: bool },
    /// Change a persistent integer variable.
    SetVariable { name: String, value: i64 },
    /// Emit an event name for the host to handle.
    Emit { name: String },
}

/// A Rhai runtime with an explicit, limited host interface.
///
/// It does not expose the filesystem, processes, network, or direct world
/// mutation. The host chooses events, subscriptions, and which actions to apply.
pub struct ScriptRuntime {
    engine: Engine,
    scripts: BTreeMap<ContentId, AST>,
    subscriptions: BTreeMap<String, Vec<ContentId>>,
}

impl ScriptRuntime {
    /// Compiles all scripts from enabled packs. Script IDs use the pack ID and file stem.
    pub fn load(packs: &PackSet) -> Result<Self, ModError> {
        // Start from the raw engine rather than registering Rhai's standard
        // library: that library includes functions such as sleeping.
        let mut engine = Engine::new_raw();
        engine.register_global_module(ArithmeticPackage::new().as_shared_module());
        engine.register_global_module(LogicPackage::new().as_shared_module());
        engine.register_global_module(BasicArrayPackage::new().as_shared_module());
        engine.register_global_module(BasicMapPackage::new().as_shared_module());
        engine.register_global_module(BasicStringPackage::new().as_shared_module());
        engine.disable_symbol("eval");
        engine.set_max_operations(MAX_OPERATIONS);
        engine.set_max_call_levels(32);
        engine.set_max_expr_depths(64, 64);
        engine.set_max_variables(128);
        engine.set_max_functions(32);
        engine.set_max_string_size(MAX_TEXT);
        engine.set_max_array_size(MAX_ACTIONS);
        engine.set_max_map_size(128);

        let mut scripts = BTreeMap::new();
        for pack in packs.packs() {
            for name in &pack.manifest.content.scripts {
                let path = pack.file(name)?;
                let stem = std::path::Path::new(name)
                    .file_stem()
                    .and_then(|part| part.to_str())
                    .ok_or_else(|| ModError::Invalid(format!("{name}: invalid script filename")))?;
                let id = ContentId::new(&pack.manifest.id, stem)?;
                if scripts.contains_key(&id) {
                    return Err(ModError::Invalid(format!(
                        "duplicate script {}",
                        id.as_str()
                    )));
                }
                let file = std::fs::File::open(&path).map_err(|source| ModError::Read {
                    path: path.clone(),
                    source,
                })?;
                let mut bytes = Vec::new();
                file.take(MAX_SOURCE_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|source| ModError::Read {
                        path: path.clone(),
                        source,
                    })?;
                if bytes.len() as u64 > MAX_SOURCE_BYTES {
                    return Err(ModError::Invalid(format!(
                        "script {} exceeds source size limit",
                        path.display()
                    )));
                }
                let text = std::str::from_utf8(&bytes).map_err(|error| {
                    ModError::Invalid(format!("script {} is not UTF-8: {error}", path.display()))
                })?;
                let ast = engine.compile(text).map_err(|error| {
                    ModError::Invalid(format!("script {}: {error}", path.display()))
                })?;
                if !ast
                    .iter_functions()
                    .any(|function| function.name == "on_event" && function.params.len() == 2)
                {
                    return Err(ModError::Invalid(format!(
                        "script {} must define on_event(event, context)",
                        path.display()
                    )));
                }
                scripts.insert(id, ast);
            }
        }
        Ok(Self {
            engine,
            scripts,
            subscriptions: BTreeMap::new(),
        })
    }

    /// Subscribes one loaded script to an event. Duplicate subscriptions are rejected.
    pub fn subscribe(&mut self, event: &str, script: ContentId) -> Result<(), ModError> {
        check_text(event)?;
        if !self.scripts.contains_key(&script) {
            return Err(ModError::Invalid(format!(
                "unknown script {}",
                script.as_str()
            )));
        }
        let scripts = self.subscriptions.entry(event.to_owned()).or_default();
        if scripts.contains(&script) {
            return Err(ModError::Invalid(format!(
                "script {} is already subscribed to {event}",
                script.as_str()
            )));
        }
        scripts.push(script);
        Ok(())
    }

    /// Runs subscribers in subscription order, returning actions without mutating game state.
    ///
    /// A script must return an array of action maps. An error aborts dispatch;
    /// no actions are applied automatically.
    pub fn dispatch(
        &self,
        event: &str,
        context: &BTreeMap<String, String>,
    ) -> Result<Vec<ScriptAction>, ModError> {
        check_text(event)?;
        if context.len() > 128 {
            return Err(ModError::Invalid(
                "script context has too many entries".into(),
            ));
        }
        let mut values = Map::new();
        for (key, value) in context {
            check_text(key)?;
            if value.len() > MAX_TEXT {
                return Err(ModError::Invalid("script context value is too long".into()));
            }
            values.insert(key.clone().into(), Dynamic::from(value.clone()));
        }
        let mut actions = Vec::new();
        if let Some(subscribers) = self.subscriptions.get(event) {
            for id in subscribers {
                let ast = &self.scripts[id];
                let result = self
                    .engine
                    .call_fn::<Dynamic>(
                        &mut Scope::new(),
                        ast,
                        "on_event",
                        (event.to_owned(), values.clone()),
                    )
                    .map_err(|error| {
                        ModError::Invalid(format!("script {} event {event}: {error}", id.as_str()))
                    })?;
                let mut returned: Vec<ScriptAction> =
                    rhai::serde::from_dynamic(&result).map_err(|error| {
                        ModError::Invalid(format!(
                            "script {} returned invalid actions: {error}",
                            id.as_str()
                        ))
                    })?;
                if actions.len() + returned.len() > MAX_ACTIONS {
                    return Err(ModError::Invalid(
                        "event produced too many script actions".into(),
                    ));
                }
                for action in &returned {
                    match action {
                        ScriptAction::SetFlag { name, .. }
                        | ScriptAction::SetVariable { name, .. }
                        | ScriptAction::Emit { name } => check_text(name)?,
                    }
                }
                actions.append(&mut returned);
            }
        }
        Ok(actions)
    }
}

fn entity_text(entity: Entity) -> String {
    format!("{}:{}", entity.index(), entity.generation())
}

/// Dispatches a performed interaction as `interaction`; other outcomes return no actions.
/// The host is responsible for reading interaction events and applying the result.
pub fn dispatch_script_interaction(
    runtime: &ScriptRuntime,
    interaction: &InteractionEvent,
) -> Result<Vec<ScriptAction>, ModError> {
    if interaction.kind != InteractionEventKind::Performed {
        return Ok(Vec::new());
    }
    let mut context = BTreeMap::from([
        ("actor".into(), entity_text(interaction.actor)),
        ("action".into(), interaction.action.clone()),
    ]);
    if let Some(target) = interaction.target {
        context.insert("target".into(), entity_text(target));
    }
    runtime.dispatch("interaction", &context)
}

/// A named message emitted by a script-backed item use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptMessage {
    /// Event name selected by the script.
    pub name: String,
    /// Item user.
    pub user: Entity,
    /// Item that caused the message.
    pub item: ItemId,
}

/// An item handler that delegates its behavior to subscribed scripts.
pub struct ScriptItemHandler {
    runtime: Arc<ScriptRuntime>,
    event: String,
    consumed: bool,
}

impl ScriptItemHandler {
    /// Creates a handler for an event with at least one subscriber.
    pub fn new(runtime: Arc<ScriptRuntime>, event: &str, consumed: bool) -> Result<Self, ModError> {
        check_text(event)?;
        if !runtime
            .subscriptions
            .get(event)
            .is_some_and(|scripts| !scripts.is_empty())
        {
            return Err(ModError::Invalid(format!(
                "no scripts subscribed to {event}"
            )));
        }
        Ok(Self {
            runtime,
            event: event.to_owned(),
            consumed,
        })
    }

    fn actions(&self, request: &UseRequest<'_>) -> Result<Vec<ScriptAction>, ItemUseError> {
        let context = BTreeMap::from([
            ("actor".into(), entity_text(request.user)),
            ("item".into(), request.definition.id.as_str().to_owned()),
        ]);
        self.runtime
            .dispatch(&self.event, &context)
            .map_err(|error| ItemUseError::Rejected(error.to_string()))
    }
}

impl ItemHandler for ScriptItemHandler {
    fn validate(&self, request: &UseRequest<'_>, world: &World) -> Result<(), ItemUseError> {
        // Check both resources and script execution before the item is changed.
        drop(world.resource::<GameState>()?);
        drop(world.events::<ScriptMessage>()?);
        self.actions(request)?;
        Ok(())
    }

    fn apply(
        &self,
        request: &UseRequest<'_>,
        world: &mut World,
    ) -> Result<UseResult, ItemUseError> {
        let actions = self.actions(request)?;
        // Borrow both queues before applying anything; a borrow failure must not
        // leave flags changed without the corresponding emitted messages.
        let mut messages = world.resource_mut::<Events<ScriptMessage>>()?;
        let mut state = world.resource_mut::<GameState>()?;
        let names = apply_script_actions(&mut state, &actions)
            .map_err(|error| ItemUseError::Rejected(error.to_string()))?;
        for name in names {
            messages.send(ScriptMessage {
                name,
                user: request.user,
                item: request.definition.id.clone(),
            });
        }
        Ok(UseResult {
            consumed: self.consumed,
            returned: None,
        })
    }
}

fn check_text(value: &str) -> Result<(), ModError> {
    if value.trim().is_empty() || value.len() > MAX_TEXT {
        return Err(ModError::Invalid(
            "script event or name is empty or too long".into(),
        ));
    }
    Ok(())
}

/// Applies a successful batch atomically and returns emitted event names.
pub fn apply_script_actions(
    state: &mut GameState,
    actions: &[ScriptAction],
) -> Result<Vec<String>, ModError> {
    if actions.len() > MAX_ACTIONS {
        return Err(ModError::Invalid("too many script actions".into()));
    }
    let mut staged = state.clone();
    let mut events = Vec::new();
    for action in actions {
        match action {
            ScriptAction::SetFlag { name, value } => {
                check_text(name)?;
                staged
                    .set_flag(name, *value)
                    .map_err(|error| ModError::Invalid(error.to_string()))?;
            }
            ScriptAction::SetVariable { name, value } => {
                check_text(name)?;
                staged
                    .set_variable(name, *value)
                    .map_err(|error| ModError::Invalid(error.to_string()))?;
            }
            ScriptAction::Emit { name } => {
                check_text(name)?;
                events.push(name.clone());
            }
        }
    }
    *state = staged;
    Ok(events)
}
