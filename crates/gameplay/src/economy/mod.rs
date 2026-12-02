//! Crafting, processing stations, trading and their menu widgets.

mod commerce;
mod menu;
mod processing;
mod recipe;
#[cfg(test)]
mod tests;

use std::time::Duration;

use rust_game_engine::{
    BuildError, EcsError, EngineBuilder, Phase, Plugin, ResourceError, Stage, SystemConfig,
    SystemResult, Time, UiError, World,
};

use crate::inventory::InventoryError;
use crate::items::ItemError;

pub use commerce::{
    Merchant, MerchantOffer, MerchantRestocked, PricingRules, TradeCompleted, Wallet, purchase,
    restock_merchant, sell,
};
pub use menu::{
    GameplayMenu, MenuAction, QuantitySelection, build_crafting_menu, build_processing_menu,
    build_shop_menu,
};
pub use processing::{
    ProcessingBlocked, ProcessingCompleted, ProcessingJob, ProcessingRecipe, ProcessingRegistry,
    ProcessingStarted, ProcessingStation, advance_processing, queue_processing,
};
pub use recipe::{
    Ingredient, RecipeAvailability, RecipeCrafted, RecipeDefinition, RecipeId, RecipeOutput,
    RecipeRegistry, RecipeUnlocks, craft, craft_quantity, recipe_availability,
};

/// Errors returned by crafting, processing and commerce operations.
#[derive(Debug, thiserror::Error)]
pub enum EconomyError {
    /// A recipe, processing rule or offer failed validation.
    #[error("invalid definition {id:?}: {reason}")]
    InvalidDefinition {
        /// Definition id.
        id: String,
        /// Validation failure.
        reason: String,
    },
    /// A recipe or merchant offer already exists.
    #[error("definition {0:?} is already registered")]
    DuplicateDefinition(String),
    /// A recipe, offer or station rule was not found.
    #[error("unknown definition {0:?}")]
    UnknownDefinition(String),
    /// The recipe cannot currently be crafted.
    #[error("recipe {0:?} is locked, missing ingredients, or has no output capacity")]
    UnavailableRecipe(String),
    /// There is not enough stock to buy or sell the requested quantity.
    #[error("not enough stock of {item}: requested {requested}, available {available}")]
    InsufficientStock {
        /// Item id.
        item: String,
        /// Requested quantity.
        requested: u32,
        /// Quantity currently available.
        available: u32,
    },
    /// There are not enough items in the player's inventory.
    #[error("not enough {item}: requested {requested}, available {available}")]
    InsufficientItems {
        /// Item id.
        item: String,
        /// Requested quantity.
        requested: u32,
        /// Quantity currently held.
        available: u32,
    },
    /// The player or merchant cannot cover the transaction.
    #[error("transaction needs {needed} currency, but only {available} is available")]
    InsufficientFunds {
        /// Amount needed.
        needed: u64,
        /// Amount available.
        available: u64,
    },
    /// The requested item is not offered by this merchant.
    #[error("merchant does not offer {0:?}")]
    UnavailableItem(String),
    /// A processing station's queue is full.
    #[error("processing queue is full")]
    QueueFull,
    /// The player entity cannot also be the merchant entity.
    #[error("player and merchant must be different entities")]
    SameTradeEntity,
    /// A requested transaction quantity is zero.
    #[error("trade quantity must be positive")]
    InvalidQuantity,
    /// A recipe quantity multiplication overflowed.
    #[error("recipe quantity overflowed")]
    QuantityOverflow,
    /// Currency arithmetic overflowed.
    #[error("price or wallet balance overflowed")]
    PriceOverflow,
    /// A required component is absent from an entity.
    #[error("entity {entity:?} is missing component {component}")]
    MissingComponent {
        /// Entity being accessed.
        entity: rust_game_engine::Entity,
        /// Type name of the missing component.
        component: &'static str,
    },
    /// A TOML file could not be read.
    #[error("failed to read {path}: {source}")]
    Read {
        /// File path.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A TOML file could not be parsed.
    #[error("failed to parse {source_name}: {source}")]
    Parse {
        /// File or text name.
        source_name: String,
        /// TOML parser error.
        #[source]
        source: Box<toml::de::Error>,
    },
    /// An inventory operation failed.
    #[error(transparent)]
    Inventory(Box<InventoryError>),
    /// An item definition or stack operation failed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// An entity or component operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// A resource was missing or borrowed elsewhere.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// Building a gameplay menu failed.
    #[error(transparent)]
    Ui(#[from] UiError),
}

impl From<InventoryError> for EconomyError {
    fn from(error: InventoryError) -> Self {
        Self::Inventory(Box::new(error))
    }
}

/// Installs recipe and processing registries, economy events, and the
/// processing update system. Requires `ItemsPlugin` and `InventoryPlugin`.
pub struct EconomyPlugin {
    recipes: RecipeRegistry,
    processing: ProcessingRegistry,
}

impl EconomyPlugin {
    /// Creates the plugin with recipe registries.
    pub fn new(recipes: RecipeRegistry, processing: ProcessingRegistry) -> Self {
        Self {
            recipes,
            processing,
        }
    }
}

impl Plugin for EconomyPlugin {
    fn name(&self) -> &str {
        "economy"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        for required in ["items", "inventory"] {
            if !builder.has_plugin(required) {
                return Err(ResourceError::Missing(
                    "ItemsPlugin and InventoryPlugin (add them before EconomyPlugin)",
                )
                .into());
            }
        }
        let mut processing_system =
            SystemConfig::new("economy_processing", |world: &mut World| -> SystemResult {
                let delta = world
                    .resource::<crate::GameTimeDelta>()
                    .map(|delta| delta.delta)
                    .unwrap_or_else(|_| {
                        world
                            .resource::<Time>()
                            .map_or(Duration::ZERO, |time| time.delta())
                    });
                Ok(advance_processing(world, delta)?)
            })
            .stage(Stage::Update);
        if builder.has_plugin("world_simulation") {
            processing_system = processing_system.after("game_clock");
        }
        builder
            .insert_resource(self.recipes.clone())
            .insert_resource(self.processing.clone())
            .insert_resource(RecipeUnlocks::default())
            .register_event::<RecipeCrafted>()
            .register_event::<ProcessingStarted>()
            .register_event::<ProcessingCompleted>()
            .register_event::<ProcessingBlocked>()
            .register_event::<TradeCompleted>()
            .register_event::<MerchantRestocked>()
            .add_system(Phase::Frame, processing_system)?;
        Ok(())
    }
}
