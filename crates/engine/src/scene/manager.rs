//! Scene files, switching, and transition effects.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{Prefab, PrefabRegistry, SceneError};
use crate::{AssetManager, DataFile, Entity, SystemResult, Time, World};

/// The most scene switches one request may chain through `enter` hooks.
const MAX_CHAINED_SWITCHES: usize = 8;

/// Names a scene. Never empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SceneId(String);

impl SceneId {
    /// Creates an id, rejecting empty names.
    pub fn new(name: impl Into<String>) -> Result<Self, SceneError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(SceneError::EmptySceneId);
        }
        Ok(Self(name))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The contents of a scene file: a list of entity trees to create.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SceneDef {
    /// Root prefab nodes, instantiated in order.
    pub entities: Vec<Prefab>,
}

/// Sent after a scene switch completes.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneChanged {
    /// The scene that was left, if any.
    pub from: Option<SceneId>,
    /// The scene that is now active.
    pub to: SceneId,
}

type Remover = fn(&mut World);

fn remove_resource_of<T: 'static>(world: &mut World) {
    world.remove_resource::<T>();
}

/// What a scene hook can do: edit the world, request another scene, and
/// create resources that last only as long as the scene.
pub struct SceneContext<'a> {
    /// The world the scene lives in.
    pub world: &'a mut World,
    id: &'a SceneId,
    requested: Option<String>,
    scoped: &'a mut Vec<(TypeId, Remover)>,
}

impl SceneContext<'_> {
    /// The scene this hook belongs to.
    pub fn scene(&self) -> &SceneId {
        self.id
    }

    /// Asks for a switch once this hook (and the current switch) finishes.
    pub fn switch_to(&mut self, id: impl Into<String>) {
        self.requested = Some(id.into());
    }

    /// Inserts a resource that is removed on the next scene switch, unless
    /// the manager was told to [`preserve`](SceneManager::preserve_resource) it.
    pub fn insert_scoped_resource<T: 'static>(&mut self, value: T) {
        self.world.insert_resource(value);
        self.scoped
            .push((TypeId::of::<T>(), remove_resource_of::<T>));
    }
}

/// Code run when a scene starts and ends.
///
/// Both hooks are optional; a scene can be pure data (a file) or pure code.
pub trait Scene {
    /// Runs after the scene file's entities exist.
    fn enter(&mut self, _context: &mut SceneContext) -> Result<(), SceneError> {
        Ok(())
    }

    /// Runs before the scene's temporary entities are removed.
    fn exit(&mut self, _context: &mut SceneContext) -> Result<(), SceneError> {
        Ok(())
    }
}

/// How a scene is defined: an optional file plus optional hooks.
#[derive(Default)]
pub struct SceneDescriptor {
    file: Option<String>,
    scene: Option<Box<dyn Scene>>,
}

impl SceneDescriptor {
    /// A scene made from a [`SceneDef`] file (relative to the asset root).
    pub fn file(path: impl Into<String>) -> Self {
        Self {
            file: Some(path.into()),
            scene: None,
        }
    }

    /// A scene made only from code.
    pub fn code(scene: impl Scene + 'static) -> Self {
        Self::default().with_scene(scene)
    }

    /// Adds enter and exit hooks.
    pub fn with_scene(mut self, scene: impl Scene + 'static) -> Self {
        self.scene = Some(Box::new(scene));
        self
    }
}

/// A visual effect played while changing scenes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Transition {
    /// Switch immediately on the next update.
    Instant,
    /// Fade to a color, switch, then fade back in.
    Fade {
        /// Time to reach full color.
        out: Duration,
        /// Time to fade the color away.
        into: Duration,
        /// Linear RGB color of the fade.
        color: [f32; 3],
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Out,
    In,
}

struct Active {
    target: String,
    out: Duration,
    into: Duration,
    color: [f32; 3],
    phase: Phase,
    elapsed: Duration,
}

/// Owns scene definitions and performs scene switches.
///
/// Keep it as a world resource and run [`scene_system`] each frame so
/// transitions advance.
#[derive(Default)]
pub struct SceneManager {
    scenes: HashMap<String, SceneDescriptor>,
    current: Option<SceneId>,
    preserved: HashSet<TypeId>,
    scoped: Vec<(TypeId, Remover)>,
    pending: Option<String>,
    active: Option<Active>,
}

impl SceneManager {
    /// Creates a manager with no scenes.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a scene under a unique id.
    pub fn register(
        &mut self,
        id: impl Into<String>,
        descriptor: SceneDescriptor,
    ) -> Result<SceneId, SceneError> {
        let id = SceneId::new(id)?;
        if self.scenes.contains_key(id.as_str()) {
            return Err(SceneError::DuplicateScene(id.0));
        }
        self.scenes.insert(id.0.clone(), descriptor);
        Ok(id)
    }

    /// The active scene, if one was entered.
    pub fn current(&self) -> Option<&SceneId> {
        self.current.as_ref()
    }

    /// Keeps resources of type `T` across scene switches even when a scene
    /// created them with [`SceneContext::insert_scoped_resource`].
    pub fn preserve_resource<T: 'static>(&mut self) {
        self.preserved.insert(TypeId::of::<T>());
    }

    /// Whether a transition or switch is waiting to run.
    pub fn is_transitioning(&self) -> bool {
        self.active.is_some() || self.pending.is_some()
    }

    /// Asks for a switch, played with `transition`. It happens during a
    /// later [`update`](Self::update).
    pub fn request(&mut self, id: &str, transition: Transition) -> Result<(), SceneError> {
        if !self.scenes.contains_key(id) {
            return Err(SceneError::UnknownScene(id.to_owned()));
        }
        if self.is_transitioning() {
            return Ok(());
        }
        match transition {
            Transition::Instant => self.pending = Some(id.to_owned()),
            Transition::Fade { out, into, color } => {
                self.active = Some(Active {
                    target: id.to_owned(),
                    out,
                    into,
                    color,
                    phase: Phase::Out,
                    elapsed: Duration::ZERO,
                });
            }
        }
        Ok(())
    }

    /// The fade color with its current alpha, while a fade is visible.
    pub fn fade_color(&self) -> Option<[f32; 4]> {
        let active = self.active.as_ref()?;
        let (length, rising) = match active.phase {
            Phase::Out => (active.out, true),
            Phase::In => (active.into, false),
        };
        let progress = if length.is_zero() {
            1.0
        } else {
            (active.elapsed.as_secs_f32() / length.as_secs_f32()).clamp(0.0, 1.0)
        };
        let alpha = if rising { progress } else { 1.0 - progress };
        let [r, g, b] = active.color;
        Some([r, g, b, alpha])
    }

    /// Advances requested switches and fades by `delta`.
    pub fn update(&mut self, world: &mut World, delta: Duration) -> Result<(), SceneError> {
        if let Some(id) = self.pending.take() {
            self.switch_now(world, &id)?;
        }
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        active.elapsed += delta;
        match active.phase {
            Phase::Out if active.elapsed >= active.out => {
                let target = active.target.clone();
                active.phase = Phase::In;
                active.elapsed = Duration::ZERO;
                if let Err(error) = self.switch_now(world, &target) {
                    self.active = None;
                    return Err(error);
                }
            }
            Phase::In if active.elapsed >= active.into => self.active = None,
            _ => {}
        }
        Ok(())
    }

    /// Switches immediately. Needs [`PrefabRegistry`] and [`AssetManager`]
    /// resources in the world.
    ///
    /// The new scene file is loaded and checked before anything is removed,
    /// so a broken file leaves the current scene intact.
    pub fn switch_now(&mut self, world: &mut World, id: &str) -> Result<(), SceneError> {
        // Each `resource_scope` call adds one layer of `Result`.
        world.resource_scope::<PrefabRegistry, _>(|world, prefabs| {
            world.resource_scope::<AssetManager, _>(|world, assets| {
                let mut next = Some(id.to_owned());
                let mut hops = 0;
                while let Some(target) = next.take() {
                    hops += 1;
                    if hops > MAX_CHAINED_SWITCHES {
                        return Err(SceneError::TooManySwitches(MAX_CHAINED_SWITCHES));
                    }
                    next = self.switch_once(world, prefabs, assets, &target)?;
                }
                Ok(())
            })
        })???;
        Ok(())
    }

    fn switch_once(
        &mut self,
        world: &mut World,
        prefabs: &PrefabRegistry,
        assets: &mut AssetManager,
        target: &str,
    ) -> Result<Option<String>, SceneError> {
        let new_id = SceneId::new(target)?;
        let descriptor = self
            .scenes
            .get(target)
            .ok_or_else(|| SceneError::UnknownScene(target.to_owned()))?;
        // Load and validate first so failures cannot destroy the old scene.
        let def = match &descriptor.file {
            Some(path) => {
                let handle = assets.load::<DataFile<SceneDef>>(path)?;
                let shared = assets
                    .shared(&handle)
                    .ok_or_else(|| SceneError::MissingPrefab(path.clone()))?;
                for root in &shared.0.entities {
                    prefabs.validate(assets, root)?;
                }
                Some(shared)
            }
            None => None,
        };

        let old = self.current.clone();
        if let Some(old) = &old {
            self.run_hook(world, old, |scene, context| scene.exit(context))?;
        }
        world.despawn_temporary()?;
        let preserved = &self.preserved;
        self.scoped.retain(|(type_id, remove)| {
            if preserved.contains(type_id) {
                return false;
            }
            remove(world);
            false
        });

        if let Some(def) = def {
            let mut created: Vec<Entity> = Vec::new();
            for root in &def.0.entities {
                match prefabs.instantiate(world, assets, root) {
                    Ok(entity) => created.push(entity),
                    Err(error) => {
                        for entity in created {
                            let _ = world.destroy(entity);
                        }
                        return Err(error);
                    }
                }
            }
        }

        self.current = Some(new_id.clone());
        let requested = self.run_hook(world, &new_id, |scene, context| scene.enter(context))?;
        // Ignore the error: the event queue is optional.
        let _ = world.send_event(SceneChanged {
            from: old,
            to: new_id,
        });
        Ok(requested)
    }

    // Runs a hook on a scene's code, if it has any. The scene is moved out
    // of the map while it runs so the hook can borrow the manager's state.
    fn run_hook(
        &mut self,
        world: &mut World,
        id: &SceneId,
        hook: impl FnOnce(&mut dyn Scene, &mut SceneContext) -> Result<(), SceneError>,
    ) -> Result<Option<String>, SceneError> {
        let Some(mut scene) = self
            .scenes
            .get_mut(id.as_str())
            .and_then(|descriptor| descriptor.scene.take())
        else {
            return Ok(None);
        };
        let mut context = SceneContext {
            world,
            id,
            requested: None,
            scoped: &mut self.scoped,
        };
        let result = hook(scene.as_mut(), &mut context);
        let requested = context.requested.take();
        if let Some(descriptor) = self.scenes.get_mut(id.as_str()) {
            descriptor.scene = Some(scene);
        }
        result.map(|()| requested)
    }
}

/// Advances the [`SceneManager`] resource using the frame's real elapsed time
/// (zero if there is no [`Time`] resource).
pub fn scene_system(world: &mut World) -> SystemResult {
    let delta = world
        .resource::<Time>()
        .map_or(Duration::ZERO, |time| time.real_delta());
    world.resource_scope::<SceneManager, _>(|world, manager| manager.update(world, delta))??;
    Ok(())
}
