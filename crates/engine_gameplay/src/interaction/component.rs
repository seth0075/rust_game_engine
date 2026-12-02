//! The data that describes what can be interacted with and who interacts.

use std::time::Duration;

use rust_game_engine::{Component, Direction, KeyCode, Vec2};

use crate::items::ItemCategory;

/// What the actor must be holding (in its active hotbar slot) for an
/// interaction option to be available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Requirement {
    /// Nothing is needed.
    None,
    /// A specific item, by identifier.
    HeldItem(String),
    /// Any item carrying this tag.
    HeldTag(String),
    /// Any item of this category.
    HeldCategory(ItemCategory),
}

impl Requirement {
    /// Short text for "unavailable" feedback, such as `Needs tool.hoe`.
    pub(super) fn describe(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::HeldItem(id) => format!("Needs {id}"),
            Self::HeldTag(tag) => format!("Needs a {tag} item"),
            Self::HeldCategory(category) => format!("Needs a {category:?} item"),
        }
    }
}

/// One thing that can be done to an [`Interactable`], such as "open" or
/// "dig". An interactable's options are tried in order and the first one whose
/// [`Requirement`] is met is used, which makes interactions context-sensitive.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractionOption {
    /// Name that gameplay code matches on, for example `"open_chest"`.
    pub action: String,
    /// Text shown in the prompt, for example `"Open"`.
    pub prompt: String,
    /// What the actor must hold.
    pub requires: Requirement,
    /// How long the actor must keep interacting. Zero means instant.
    pub duration: Duration,
    /// Whether moving away or cancelling stops a timed interaction.
    pub interruptible: bool,
    /// Animation state to play on the actor, if it has an animator with it.
    pub animation: Option<String>,
    /// Sound name reported through an `InteractionSound` event.
    pub sound: Option<String>,
}

impl InteractionOption {
    /// An instant, interruptible option with no requirement.
    pub fn new(action: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            prompt: prompt.into(),
            requires: Requirement::None,
            duration: Duration::ZERO,
            interruptible: true,
            animation: None,
            sound: None,
        }
    }

    /// Requires the actor to hold something.
    pub fn requires(mut self, requirement: Requirement) -> Self {
        self.requires = requirement;
        self
    }

    /// Makes the interaction take `duration` to finish.
    pub fn timed(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Makes a timed interaction impossible to interrupt.
    pub fn uninterruptible(mut self) -> Self {
        self.interruptible = false;
        self
    }

    /// Plays this animation state on the actor.
    pub fn animation(mut self, state: impl Into<String>) -> Self {
        self.animation = Some(state.into());
        self
    }

    /// Reports this sound name when the interaction completes.
    pub fn sound(mut self, name: impl Into<String>) -> Self {
        self.sound = Some(name.into());
        self
    }
}

/// Marks an entity as something an [`Interactor`] can act on.
///
/// The entity needs a transform; its interaction box is centered on the
/// entity's world position plus `offset`.
#[derive(Debug, Clone, PartialEq)]
pub struct Interactable {
    /// Options in priority order; the first available one is used.
    pub options: Vec<InteractionOption>,
    /// Center of the interaction box relative to the entity.
    pub offset: Vec2,
    /// Full width and height of the interaction box.
    pub size: Vec2,
    /// Farthest the actor may be, measured to the nearest point of the box.
    pub range: f32,
    /// When several targets are candidates, the higher priority wins.
    pub priority: i32,
    /// Whether walls between the actor and the box block the interaction.
    pub line_of_sight: bool,
    /// How long the interactable stays unavailable after being used.
    pub cooldown: Duration,
}

impl Component for Interactable {}

impl Interactable {
    /// An interactable with a box of `size`, a range of 24 units, normal
    /// priority, line of sight required and no cooldown.
    pub fn new(size: Vec2) -> Self {
        Self {
            options: Vec::new(),
            offset: Vec2::ZERO,
            size,
            range: 24.0,
            priority: 0,
            line_of_sight: true,
            cooldown: Duration::ZERO,
        }
    }

    /// Adds an option after the existing ones.
    pub fn option(mut self, option: InteractionOption) -> Self {
        self.options.push(option);
        self
    }

    /// Sets the range.
    pub fn range(mut self, range: f32) -> Self {
        self.range = range;
        self
    }

    /// Sets the priority.
    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Sets the cooldown applied after each completed interaction.
    pub fn cooldown(mut self, cooldown: Duration) -> Self {
        self.cooldown = cooldown;
        self
    }

    /// Lets the actor interact through walls.
    pub fn ignore_line_of_sight(mut self) -> Self {
        self.line_of_sight = false;
        self
    }
}

/// How an [`Interactor`] chooses what to interact with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetMode {
    /// The tile in front of the character.
    Facing,
    /// The object under the mouse cursor.
    Cursor,
}

/// Marks an entity (usually the player) as able to interact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interactor {
    /// How the target is chosen.
    pub mode: TargetMode,
    /// The direction used when the entity has no `Character` to read it from.
    pub facing: Direction,
}

impl Component for Interactor {}

impl Interactor {
    /// An interactor that targets what it faces.
    pub fn new() -> Self {
        Self {
            mode: TargetMode::Facing,
            facing: Direction::Down,
        }
    }

    /// Switches how the target is chosen.
    pub fn mode(mut self, mode: TargetMode) -> Self {
        self.mode = mode;
        self
    }
}

impl Default for Interactor {
    fn default() -> Self {
        Self::new()
    }
}

/// Settings shared by every interaction.
#[derive(Debug, Clone)]
pub struct InteractionConfig {
    /// World size of one tile, used to find the tile in front of a character.
    pub tile_size: Vec2,
    /// Collision layers (bit mask) that block line of sight. Zero ignores the
    /// collision world.
    pub blocking_layers: u32,
    /// The key that asks to interact.
    pub key: KeyCode,
    /// How far an actor may drift from where a timed interaction began before
    /// it is interrupted.
    pub interrupt_distance: f32,
}

impl Default for InteractionConfig {
    fn default() -> Self {
        Self {
            tile_size: Vec2::splat(16.0),
            blocking_layers: 0,
            key: KeyCode::KeyR,
            interrupt_distance: 1.0,
        }
    }
}

/// The cursor's position in world space. The game updates this each frame
/// (for example from `Camera2d::mouse_world_position`); `None` means the
/// cursor is outside the world view.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InteractionCursor(pub Option<Vec2>);

/// Extra line-of-sight tests, for example against a tilemap's solid tiles.
///
/// Each function receives the segment's start and end in world space and
/// returns `true` when something blocks it.
#[derive(Default)]
pub struct SightBlockers {
    // `Box<dyn Fn..>` stores any closure with this signature.
    blockers: Vec<Box<dyn Fn(Vec2, Vec2) -> bool>>,
}

impl SightBlockers {
    /// No extra blockers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a blocking test.
    pub fn add(&mut self, blocker: impl Fn(Vec2, Vec2) -> bool + 'static) {
        self.blockers.push(Box::new(blocker));
    }

    pub(super) fn blocked(&self, from: Vec2, to: Vec2) -> bool {
        self.blockers.iter().any(|blocker| blocker(from, to))
    }
}
