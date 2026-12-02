use std::collections::BTreeMap;

use crate::{
    AssetManager, Component, EcsError, Entity, RenderStats, ResourceError, SystemTiming, Time, Ui,
    UiError, UiId, UiLayout, WidgetEvent, WidgetEventKind, World,
};

/// Errors while inspecting or editing registered values.
#[derive(Debug, thiserror::Error)]
pub enum InspectorError {
    /// The requested inspection or editing adapter is not registered.
    #[error("unknown inspector adapter {0:?}")]
    Unknown(String),
    /// The requested component is absent.
    #[error("entity {entity:?} has no component {component}")]
    MissingComponent {
        entity: Entity,
        component: &'static str,
    },
    /// Invalid editing input or game-defined adapter error.
    #[error("{0}")]
    Invalid(String),
    /// The entity is stale.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// The resource is unavailable.
    #[error(transparent)]
    Resource(#[from] ResourceError),
}

type ReadComponent = Box<dyn Fn(&World, Entity) -> Result<String, InspectorError>>;
type EditComponent = Box<dyn Fn(&mut World, Entity, &str) -> Result<(), InspectorError>>;
type ReadResource = Box<dyn Fn(&World) -> Result<String, InspectorError>>;

/// Selected entity and explicitly registered value inspectors.
#[derive(Default)]
pub struct Inspector {
    selected: Option<Entity>,
    components: BTreeMap<String, ReadComponent>,
    editors: BTreeMap<String, EditComponent>,
    resources: BTreeMap<String, ReadResource>,
}

impl Inspector {
    /// Creates an empty inspector. Games explicitly opt types into value inspection.
    pub fn new() -> Self {
        Self::default()
    }
}

/// An action requested from an inspector panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorAction {
    /// Select a living entity.
    Select(Entity),
    /// Pause simulation at the next frame boundary.
    Pause,
    /// Resume simulation.
    Resume,
    /// Run one fixed step while paused.
    Step,
}

/// Rebuildable runtime inspector panel. The host applies actions and edits.
pub struct InspectorView {
    root: UiId,
    actions: BTreeMap<UiId, InspectorAction>,
}

impl InspectorView {
    /// Builds an entity list, selected component names and registered values,
    /// registered resource values, and simulation control buttons.
    pub fn build(ui: &mut Ui, inspector: &Inspector, world: &World) -> Result<Self, UiError> {
        let root = ui.add_panel(None, UiLayout::vertical(2.0))?;
        let mut actions = BTreeMap::new();
        for (label, action) in [
            ("Pause", InspectorAction::Pause),
            ("Resume", InspectorAction::Resume),
            ("Step", InspectorAction::Step),
        ] {
            actions.insert(ui.add_button(Some(root), label)?, action);
        }
        ui.add_label(Some(root), "Entities")?;
        for entity in world.entities() {
            let label = format!("{}:{}", entity.index(), entity.generation());
            actions.insert(
                ui.add_button(Some(root), &label)?,
                InspectorAction::Select(entity),
            );
        }
        if let Some(entity) = inspector.selected(world) {
            ui.add_label(
                Some(root),
                &format!("Selected {}:{}", entity.index(), entity.generation()),
            )?;
            for name in world.registry().names_for(entity) {
                ui.add_label(Some(root), name)?;
            }
            for (name, read) in &inspector.components {
                match read(world, entity) {
                    Ok(value) => {
                        ui.add_label(Some(root), &format!("{name}: {value}"))?;
                    }
                    Err(InspectorError::MissingComponent { .. }) => {}
                    Err(error) => {
                        ui.add_label(Some(root), &format!("{name}: {error}"))?;
                    }
                }
            }
        }
        ui.add_label(Some(root), "Resources")?;
        for name in world.resource_names() {
            ui.add_label(Some(root), name)?;
        }
        for (name, read) in &inspector.resources {
            match read(world) {
                Ok(value) => {
                    ui.add_label(Some(root), &format!("{name}: {value}"))?;
                }
                Err(error) => {
                    ui.add_label(Some(root), &format!("{name}: {error}"))?;
                }
            }
        }
        Ok(Self { root, actions })
    }

    /// Panel root.
    pub fn root(&self) -> UiId {
        self.root
    }

    /// Translates button presses into host-owned actions.
    pub fn handle_events(&self, events: &[WidgetEvent]) -> Vec<InspectorAction> {
        events
            .iter()
            .filter(|event| event.kind == WidgetEventKind::Pressed)
            .filter_map(|event| self.actions.get(&event.widget).copied())
            .collect()
    }
}

impl Inspector {
    /// Selects a living entity, or clears selection.
    pub fn select(&mut self, world: &World, entity: Option<Entity>) -> Result<(), InspectorError> {
        if let Some(entity) = entity
            && !world.is_alive(entity)
        {
            return Err(EcsError::InvalidEntity(entity).into());
        }
        self.selected = entity;
        Ok(())
    }

    /// Returns the selected entity if it is still alive.
    pub fn selected(&self, world: &World) -> Option<Entity> {
        self.selected.filter(|entity| world.is_alive(*entity))
    }

    /// Registers debug-format inspection for a component type.
    pub fn register_component<T: Component + std::fmt::Debug>(
        &mut self,
        name: &str,
    ) -> Result<(), InspectorError> {
        if name.trim().is_empty() || self.components.contains_key(name) {
            return Err(InspectorError::Invalid(
                "empty or duplicate component inspector".into(),
            ));
        }
        self.components.insert(
            name.into(),
            Box::new(|world, entity| {
                if !world.is_alive(entity) {
                    return Err(EcsError::InvalidEntity(entity).into());
                }
                let value = world
                    .get::<T>(entity)
                    .ok_or(InspectorError::MissingComponent {
                        entity,
                        component: std::any::type_name::<T>(),
                    })?;
                Ok(format!("{value:#?}"))
            }),
        );
        Ok(())
    }

    /// Registers a validated game-defined editor for an existing inspector.
    pub fn register_editor(
        &mut self,
        name: &str,
        edit: impl Fn(&mut World, Entity, &str) -> Result<(), InspectorError> + 'static,
    ) -> Result<(), InspectorError> {
        if !self.components.contains_key(name) || self.editors.contains_key(name) {
            return Err(InspectorError::Invalid(
                "unknown or duplicate component editor".into(),
            ));
        }
        self.editors.insert(name.into(), Box::new(edit));
        Ok(())
    }

    /// Inspects a registered component on a living entity.
    pub fn component(
        &self,
        world: &World,
        entity: Entity,
        name: &str,
    ) -> Result<String, InspectorError> {
        self.components
            .get(name)
            .ok_or_else(|| InspectorError::Unknown(name.into()))?(world, entity)
    }

    /// Edits an entity via a registered editor.
    pub fn edit(
        &self,
        world: &mut World,
        entity: Entity,
        name: &str,
        value: &str,
    ) -> Result<(), InspectorError> {
        if !world.is_alive(entity) {
            return Err(EcsError::InvalidEntity(entity).into());
        }
        self.editors
            .get(name)
            .ok_or_else(|| InspectorError::Unknown(name.into()))?(world, entity, value)
    }

    /// Registers debug-format inspection for a resource type.
    pub fn register_resource<T: std::fmt::Debug + 'static>(
        &mut self,
        name: &str,
    ) -> Result<(), InspectorError> {
        if name.trim().is_empty() || self.resources.contains_key(name) {
            return Err(InspectorError::Invalid(
                "empty or duplicate resource inspector".into(),
            ));
        }
        self.resources.insert(
            name.into(),
            Box::new(|world| Ok(format!("{:#?}", *world.resource::<T>()?))),
        );
        Ok(())
    }

    /// Inspects a registered resource, respecting ECS borrow checks.
    pub fn resource(&self, world: &World, name: &str) -> Result<String, InspectorError> {
        self.resources
            .get(name)
            .ok_or_else(|| InspectorError::Unknown(name.into()))?(world)
    }
}

/// Explicitly sampled diagnostics; `None` means a measurement is unavailable.
#[derive(Debug, Clone)]
pub struct DebugMetrics {
    /// Real frame rate.
    pub fps: f64,
    /// Real frame duration.
    pub frame_time: std::time::Duration,
    /// Number of living entities.
    pub entities: usize,
    /// Component instance counts by Rust type name.
    pub components: Vec<(&'static str, usize)>,
    /// Most recently presented frame.
    pub render: Option<RenderStats>,
    /// Asset manager's count; includes tracked non-ready entries.
    pub assets: Option<usize>,
    /// Caller-provided CPU memory estimate in bytes.
    pub memory_bytes: Option<usize>,
    /// Latest caller-selected schedule timings.
    pub systems: Vec<SystemTiming>,
}

impl DebugMetrics {
    /// Samples existing data without installing a global profiler.
    pub fn sample(
        world: &World,
        time: &Time,
        render: Option<RenderStats>,
        assets: Option<&AssetManager>,
        memory_bytes: Option<usize>,
        systems: &[SystemTiming],
    ) -> Self {
        Self {
            fps: time.frames_per_second(),
            frame_time: time.real_delta(),
            entities: world.entity_count(),
            components: world.registry().counts(),
            render,
            assets: assets.map(AssetManager::loaded_count),
            memory_bytes,
            systems: systems.to_vec(),
        }
    }

    /// Builds a diagnostic overlay panel using the existing UI theme.
    pub fn build_overlay(&self, ui: &mut Ui) -> Result<UiId, UiError> {
        let root = ui.add_panel(None, UiLayout::vertical(2.0))?;
        ui.add_label(
            Some(root),
            &format!(
                "FPS: {:.1} | frame: {:.2} ms",
                self.fps,
                self.frame_time.as_secs_f64() * 1000.0
            ),
        )?;
        ui.add_label(
            Some(root),
            &format!(
                "Entities: {} | draw calls: {}",
                self.entities,
                self.render
                    .map_or_else(|| "n/a".into(), |r| r.draw_calls.to_string())
            ),
        )?;
        ui.add_label(
            Some(root),
            &format!(
                "Assets: {} | estimated memory: {}",
                self.assets.map_or_else(|| "n/a".into(), |n| n.to_string()),
                self.memory_bytes
                    .map_or_else(|| "n/a".into(), |n| format!("{n} bytes"))
            ),
        )?;
        for (name, count) in &self.components {
            ui.add_label(Some(root), &format!("{name}: {count}"))?;
        }
        for timing in &self.systems {
            ui.add_label(
                Some(root),
                &format!(
                    "{}: {:.3} ms",
                    timing.name,
                    timing.elapsed.as_secs_f64() * 1000.0
                ),
            )?;
        }
        Ok(root)
    }
}
