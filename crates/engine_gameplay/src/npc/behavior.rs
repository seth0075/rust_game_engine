use std::collections::BTreeSet;

use rust_game_engine::{Entity, GridCoord, Vec2, World};

use super::NpcError;
use crate::{GameClock, MapConditions, Weather, WorldConditions, weather_for};

/// One NPC behavior. Cross-map destinations are reported to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Behavior {
    /// Remain still.
    Idle,
    /// Pick nearby reachable tiles using the supplied seeded random source.
    Wander { radius: u32 },
    /// Travel to a tile and perform the named activity there.
    Destination {
        map: String,
        tile: GridCoord,
        activity: String,
    },
    /// Request an interaction with a specific entity.
    Interact { target: Entity },
}

impl Behavior {
    pub(super) fn validate(&self) -> Result<(), NpcError> {
        match self {
            Self::Wander { radius: 0 } => Err(NpcError::Invalid("wander radius must be positive")),
            Self::Destination { map, activity, .. }
                if map.trim().is_empty() || activity.trim().is_empty() =>
            {
                Err(NpcError::Invalid(
                    "destination map and activity must be named",
                ))
            }
            _ => Ok(()),
        }
    }
}

/// Information used by NPC decisions.
#[derive(Debug, Clone)]
pub struct AiContext {
    /// Current game clock minute, 0 through 1439.
    pub minute_of_day: u16,
    /// Weather effective on the NPC's map.
    pub weather: Weather,
    /// Active special-event and other condition labels.
    pub tags: BTreeSet<String>,
    /// Closest perceived target, if any.
    pub target: Option<NpcTarget>,
}

impl AiContext {
    /// Reads game time, effective map weather and global/local condition tags.
    pub fn from_world(
        world: &World,
        map: &str,
        target: Option<NpcTarget>,
    ) -> Result<Self, NpcError> {
        let clock = world.resource::<GameClock>()?;
        let minute_of_day = u16::from(clock.hour()) * 60 + u16::from(clock.minute());
        let mut tags = world.resource::<WorldConditions>()?.tags.clone();
        if let Some(area) = world.resource::<MapConditions>()?.get(map) {
            tags.extend(area.tags.iter().cloned());
        }
        Ok(Self {
            minute_of_day,
            weather: weather_for(world, Some(map))?,
            tags,
            target,
        })
    }
}
/// A candidate or perceived target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NpcTarget {
    /// Target entity.
    pub entity: Entity,
    /// Target world-space position.
    pub position: Vec2,
}

/// Chooses the nearest finite target in range. Equal distances keep input order.
pub fn choose_target(
    position: Vec2,
    range: f32,
    targets: &[NpcTarget],
) -> Result<Option<NpcTarget>, NpcError> {
    if !position.is_finite()
        || !range.is_finite()
        || range < 0.0
        || targets.iter().any(|target| !target.position.is_finite())
    {
        return Err(NpcError::Invalid("perception position or range"));
    }
    let mut best = None;
    let mut best_distance = f64::from(range);
    for target in targets {
        // f64 avoids overflow when subtracting large but finite f32 positions.
        let dx = f64::from(position.x) - f64::from(target.position.x);
        let dy = f64::from(position.y) - f64::from(target.position.y);
        let distance = dx.hypot(dy);
        if distance <= best_distance && (best.is_none() || distance < best_distance) {
            best = Some(*target);
            best_distance = distance;
        }
    }
    Ok(best)
}

/// Conditions shared by transitions, schedules, and behavior trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BehaviorCondition {
    /// Always true.
    Always,
    /// Current weather matches.
    Weather(Weather),
    /// A named condition or special event is active.
    Tag(String),
    /// A target is in perception range.
    TargetVisible,
    /// Logical negation.
    Not(Box<BehaviorCondition>),
    /// Every condition must match.
    All(Vec<BehaviorCondition>),
}

impl BehaviorCondition {
    /// Tests this condition against the current context.
    pub fn matches(&self, context: &AiContext) -> bool {
        match self {
            Self::Always => true,
            Self::Weather(weather) => *weather == context.weather,
            Self::Tag(tag) => context.tags.contains(tag),
            Self::TargetVisible => context.target.is_some(),
            Self::Not(condition) => !condition.matches(context),
            Self::All(conditions) => conditions
                .iter()
                .all(|condition| condition.matches(context)),
        }
    }
}

/// An explicit finite-state transition, evaluated by descending priority.
#[derive(Debug, Clone)]
pub struct BehaviorTransition {
    /// State to transition from.
    pub from: Behavior,
    /// State to transition to.
    pub to: Behavior,
    /// Condition required to transition.
    pub condition: BehaviorCondition,
    /// Larger values win; equal priorities keep insertion order.
    pub priority: i32,
}

/// A reusable, immediate decision tree. Sequences require all children;
/// selectors choose the first successful child.
#[derive(Debug, Clone)]
pub enum BehaviorNode {
    /// Check a condition.
    Condition(BehaviorCondition),
    /// Choose a behavior.
    Action(Behavior),
    /// Request interaction with the currently perceived target.
    InteractWithTarget,
    /// All children must succeed.
    Sequence(Vec<BehaviorNode>),
    /// First successful child wins.
    Selector(Vec<BehaviorNode>),
}

/// Result of evaluating a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeOutcome {
    /// A condition or branch failed.
    Failure,
    /// The branch succeeded, optionally selecting a behavior.
    Success(Option<Behavior>),
}

/// Evaluates a tree without mutating NPC state.
pub fn evaluate_tree(node: &BehaviorNode, context: &AiContext) -> TreeOutcome {
    match node {
        BehaviorNode::Condition(condition) => {
            if condition.matches(context) {
                TreeOutcome::Success(None)
            } else {
                TreeOutcome::Failure
            }
        }
        BehaviorNode::Action(action) => TreeOutcome::Success(Some(action.clone())),
        BehaviorNode::InteractWithTarget => context.target.map_or(TreeOutcome::Failure, |target| {
            TreeOutcome::Success(Some(Behavior::Interact {
                target: target.entity,
            }))
        }),
        BehaviorNode::Selector(children) => children
            .iter()
            .map(|child| evaluate_tree(child, context))
            .find(|outcome| !matches!(outcome, TreeOutcome::Failure))
            .unwrap_or(TreeOutcome::Failure),
        BehaviorNode::Sequence(children) => {
            let mut action = None;
            for child in children {
                match evaluate_tree(child, context) {
                    TreeOutcome::Failure => return TreeOutcome::Failure,
                    TreeOutcome::Success(Some(next)) => action = Some(next),
                    TreeOutcome::Success(None) => {}
                }
            }
            TreeOutcome::Success(action)
        }
    }
}
