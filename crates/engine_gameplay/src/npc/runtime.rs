use std::time::Duration;

use rust_game_engine::{
    Character, Component, Entity, GridCoord, MovementInput, Tilemap, Vec2, World,
};

use super::{
    AiContext, AiParameters, Behavior, BehaviorNode, BehaviorTransition, Npc, NpcError,
    NpcSchedule, NpcTarget, TreeOutcome, choose_target, evaluate_tree,
};
use crate::{
    NavAlgorithm, NavGrid, PathFollower, PathStatus, WorldRng, cancel_interaction, follow_path,
    request_interaction,
};

/// State machine, schedule and interruption state for one NPC.
#[derive(Debug, Clone)]
pub struct NpcBrain {
    default: Behavior,
    schedule: NpcSchedule,
    parameters: AiParameters,
    current: Behavior,
    selected_schedule: Option<Behavior>,
    transitions: Vec<BehaviorTransition>,
    tree: Option<BehaviorNode>,
    tree_behavior: Option<Behavior>,
    interruption: Option<(i32, Behavior)>,
    last_applied: Option<Behavior>,
    elapsed: Duration,
    needs_decision: bool,
}

impl Component for NpcBrain {}

impl NpcBrain {
    pub(super) fn new(default: Behavior, schedule: NpcSchedule, parameters: AiParameters) -> Self {
        Self {
            current: default.clone(),
            default,
            schedule,
            parameters,
            selected_schedule: None,
            transitions: Vec::new(),
            tree: None,
            tree_behavior: None,
            interruption: None,
            last_applied: None,
            elapsed: Duration::ZERO,
            needs_decision: true,
        }
    }

    /// Currently active behavior.
    pub fn behavior(&self) -> &Behavior {
        self.interruption
            .as_ref()
            .map(|(_, behavior)| behavior)
            .or(self.tree_behavior.as_ref())
            .unwrap_or(&self.current)
    }

    /// Chooses the nearest target within this NPC's configured perception range.
    pub fn perceive(
        &self,
        position: Vec2,
        candidates: &[NpcTarget],
    ) -> Result<Option<NpcTarget>, NpcError> {
        choose_target(position, self.parameters.perception_range, candidates)
    }

    /// Installs or removes an immediate decision tree. A selected tree action
    /// overrides the normal state but not an explicit interruption.
    pub fn set_tree(&mut self, tree: Option<BehaviorNode>) {
        self.tree = tree;
        self.tree_behavior = None;
        self.needs_decision = true;
    }

    /// Adds a finite-state transition.
    pub fn add_transition(&mut self, transition: BehaviorTransition) -> Result<(), NpcError> {
        transition.from.validate()?;
        transition.to.validate()?;
        self.transitions.push(transition);
        Ok(())
    }

    /// Interrupts the current behavior if its priority is at least the
    /// existing interruption's priority. The normal state is preserved.
    pub fn interrupt(&mut self, priority: i32, behavior: Behavior) -> Result<bool, NpcError> {
        behavior.validate()?;
        if self
            .interruption
            .as_ref()
            .is_some_and(|(current, _)| priority < *current)
        {
            return Ok(false);
        }
        self.interruption = Some((priority, behavior));
        self.needs_decision = true;
        Ok(true)
    }

    /// Ends the interruption and reselects the current schedule next update.
    pub fn resume(&mut self) {
        self.interruption = None;
        self.needs_decision = true;
    }

    fn decide(&mut self, context: &AiContext) -> Result<(), NpcError> {
        let selected = self
            .schedule
            .select(context)?
            .map(|entry| entry.behavior.clone());
        if selected != self.selected_schedule {
            self.current = selected.clone().unwrap_or_else(|| self.default.clone());
            self.selected_schedule = selected;
        }
        if self.interruption.is_none() {
            let mut selected: Option<&BehaviorTransition> = None;
            for transition in &self.transitions {
                if transition.from == self.current
                    && transition.condition.matches(context)
                    && selected.is_none_or(|old| transition.priority > old.priority)
                {
                    selected = Some(transition);
                }
            }
            if let Some(transition) = selected {
                self.current = transition.to.clone();
            }
        }
        self.tree_behavior = match self.tree.as_ref().map(|tree| evaluate_tree(tree, context)) {
            Some(TreeOutcome::Success(Some(behavior))) => {
                behavior.validate()?;
                Some(behavior)
            }
            _ => None,
        };
        Ok(())
    }
}

/// Inputs for one fixed-step NPC update.
pub struct NpcUpdate<'a> {
    /// Navigation for the NPC's current map.
    pub navigation: &'a NavGrid,
    /// Tile collision used by the character controller, if present.
    pub tiles: Option<&'a Tilemap>,
    /// Current game time, weather, event flags, and perceived target.
    pub context: &'a AiContext,
    /// Observer location for decision throttling. `None` treats the NPC as distant.
    pub observer: Option<Vec2>,
    /// Occupied cells to avoid.
    pub dynamic_obstacles: &'a [GridCoord],
    /// Fixed simulation step.
    pub delta: Duration,
    /// Seeded random source for wandering.
    pub rng: &'a mut WorldRng,
}

/// Result of an NPC update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpcTick {
    /// Current behavior.
    pub behavior: Behavior,
    /// Whether an AI decision was evaluated this update.
    pub decision_updated: bool,
    /// Path state for same-map navigation, if applicable.
    pub path: Option<PathStatus>,
    /// Different map required by the destination, if any.
    pub required_map: Option<String>,
}

/// Updates one NPC; applications call this every fixed step for active maps.
/// Decisions may be throttled, but the character movement step still runs.
pub fn update_npc(
    world: &mut World,
    entity: Entity,
    update: NpcUpdate<'_>,
) -> Result<NpcTick, NpcError> {
    let npc = world
        .get::<Npc>(entity)
        .ok_or(NpcError::Missing {
            entity,
            component: "Npc",
        })?
        .clone();
    let position = world
        .get::<Character>(entity)
        .ok_or(NpcError::Missing {
            entity,
            component: "Character",
        })?
        .position();
    let mut brain = world
        .get::<NpcBrain>(entity)
        .ok_or(NpcError::Missing {
            entity,
            component: "NpcBrain",
        })?
        .clone();
    if update
        .tiles
        .is_some_and(|tiles| tiles.grid() != update.navigation.grid())
    {
        return Err(NpcError::Navigation(crate::NavError::GridMismatch));
    }
    if update
        .observer
        .is_some_and(|observer| !observer.is_finite())
    {
        return Err(NpcError::Invalid("observer position"));
    }
    let near = update.observer.is_some_and(|observer| {
        let dx = f64::from(position.x) - f64::from(observer.x);
        let dy = f64::from(position.y) - f64::from(observer.y);
        dx.hypot(dy) <= f64::from(brain.parameters.distant_distance)
    });
    let interval = if near {
        brain.parameters.near_interval
    } else {
        brain.parameters.far_interval
    };
    brain.elapsed = brain
        .elapsed
        .checked_add(update.delta)
        .ok_or(NpcError::Invalid("AI elapsed time overflow"))?;
    let decision_updated = brain.needs_decision || brain.elapsed >= interval;
    if decision_updated {
        brain.decide(update.context)?;
        brain.elapsed = Duration::ZERO;
        brain.needs_decision = false;
    }
    let behavior = brain.behavior().clone();
    let behavior_changed = brain.last_applied.as_ref() != Some(&behavior);
    let cancel = behavior_changed && matches!(brain.last_applied, Some(Behavior::Interact { .. }));
    let request = if behavior_changed {
        if let Behavior::Interact { target } = behavior {
            Some(target)
        } else {
            None
        }
    } else {
        None
    };
    // Verify event queues before making movement changes.
    if cancel {
        world.events::<crate::InteractionCancel>()?;
    }
    if request.is_some() {
        world.events::<crate::InteractionRequest>()?;
    }
    if behavior_changed {
        world.remove::<PathFollower>(entity)?;
        brain.last_applied = Some(behavior.clone());
    }

    let mut path = None;
    let mut required_map = None;
    match &behavior {
        Behavior::Destination { map, .. } if map != &npc.map => required_map = Some(map.clone()),
        Behavior::Destination { tile, .. } => {
            let needs_path = world
                .get::<PathFollower>(entity)
                .is_none_or(|follower| follower.goal() != *tile);
            if needs_path {
                world.insert(entity, PathFollower::new(*tile, NavAlgorithm::AStar, false))?;
            }
            path = Some(follow_path(
                world,
                entity,
                update.navigation,
                update.tiles,
                brain.parameters.arrival_radius,
                update.dynamic_obstacles,
                update.delta,
            )?);
        }
        Behavior::Wander { radius } => {
            let needs_target = world
                .get::<PathFollower>(entity)
                .is_none_or(|follower| follower.status() != PathStatus::Moving);
            if needs_target && decision_updated {
                world.remove::<PathFollower>(entity)?;
                let current = update
                    .navigation
                    .grid()
                    .world_to_grid(position)
                    .map_err(crate::NavError::from)?;
                let mut candidates: Vec<_> = (0..update.navigation.grid().len())
                    .filter_map(|index| update.navigation.grid().coord_at(index))
                    .filter(|tile| {
                        *tile != current
                            && tile.x.abs_diff(current.x) <= *radius
                            && tile.y.abs_diff(current.y) <= *radius
                            && update.navigation.is_walkable(*tile)
                            && !update.dynamic_obstacles.contains(tile)
                    })
                    .collect();
                while !candidates.is_empty() {
                    let index = update.rng.below(candidates.len() as u64) as usize;
                    let tile = candidates.swap_remove(index);
                    if update
                        .navigation
                        .find_path(current, tile, NavAlgorithm::AStar, false)?
                        .is_some()
                    {
                        world
                            .insert(entity, PathFollower::new(tile, NavAlgorithm::AStar, false))?;
                        break;
                    }
                }
            }
            if world.get::<PathFollower>(entity).is_some() {
                path = Some(follow_path(
                    world,
                    entity,
                    update.navigation,
                    update.tiles,
                    brain.parameters.arrival_radius,
                    update.dynamic_obstacles,
                    update.delta,
                )?);
            }
        }
        Behavior::Idle | Behavior::Interact { .. } => {}
    }
    if path.is_none() {
        let input = MovementInput::new(Vec2::ZERO, Vec2::ZERO, false)?;
        if let Some(tiles) = update.tiles {
            world.fixed_update_character_with_tiles(entity, input, update.delta, tiles)?;
        } else {
            world.fixed_update_character(entity, input, update.delta)?;
        }
        if cancel {
            cancel_interaction(world, entity)?;
        }
        if let Some(target) = request {
            request_interaction(world, entity, Some(target))?;
        }
    }
    *world
        .get_mut::<NpcBrain>(entity)
        .expect("NPC brain remains present") = brain;
    Ok(NpcTick {
        behavior,
        decision_updated,
        path,
        required_map,
    })
}
