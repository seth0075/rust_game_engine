use std::collections::BTreeMap;

use rust_game_engine::{Ui, UiId, UiLayout, WidgetEvent, WidgetEventKind};

use crate::inventory::Inventory;
use crate::items::ItemRegistry;

use super::EconomyError;
use super::commerce::{Merchant, PricingRules, Wallet};
use super::processing::{ProcessingRegistry, ProcessingStation};
use super::recipe::{
    RecipeAvailability, RecipeRegistry, RecipeUnlocks, apply_outputs, recipe_availability,
};

/// An action represented by a gameplay menu button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    /// Craft a recipe.
    Craft(String),
    /// Queue a recipe at a station.
    QueueProcessing(String),
    /// Purchase an item. Use [`GameplayMenu::quantity`] for the selected count.
    Purchase(String),
    /// Sell an item. Use [`GameplayMenu::quantity`] for the selected count.
    Sell(String),
}

/// Quantity control shared by crafting and commerce menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuantitySelection {
    quantity: u32,
    maximum: u32,
}

impl QuantitySelection {
    /// Creates a selector clamped to at least one.
    pub fn new(maximum: u32) -> Self {
        Self {
            quantity: 1,
            maximum: maximum.max(1),
        }
    }

    /// Selected quantity.
    pub fn quantity(self) -> u32 {
        self.quantity
    }

    /// Highest selectable quantity.
    pub fn maximum(self) -> u32 {
        self.maximum
    }

    /// Sets the selected quantity, clamping it to the valid range.
    pub fn set(&mut self, quantity: u32) {
        self.quantity = quantity.clamp(1, self.maximum);
    }

    /// Moves to the next quantity, if possible.
    pub fn increment(&mut self) {
        self.set(self.quantity.saturating_add(1));
    }

    /// Moves to the previous quantity, if possible.
    pub fn decrement(&mut self) {
        self.set(self.quantity.saturating_sub(1));
    }
}

/// UI node ids and button actions for one crafting, processing or shop menu.
#[derive(Debug, Clone)]
pub struct GameplayMenu {
    root: UiId,
    actions: BTreeMap<UiId, MenuAction>,
    quantity_widget: Option<UiId>,
    quantity: QuantitySelection,
}

impl GameplayMenu {
    /// Root panel, for positioning or removing the menu.
    pub fn root(&self) -> UiId {
        self.root
    }

    /// Current selected quantity.
    pub fn quantity(&self) -> u32 {
        self.quantity.quantity()
    }

    /// Sets the selected quantity.
    pub fn set_quantity(&mut self, quantity: u32) {
        self.quantity.set(quantity);
    }

    /// Reads widget events produced by the engine UI and returns activated
    /// actions. Quantity dropdown changes are applied before later events.
    pub fn handle_events(&mut self, events: &[WidgetEvent]) -> Vec<MenuAction> {
        let mut actions = Vec::new();
        for event in events {
            if Some(event.widget) == self.quantity_widget
                && let WidgetEventKind::OptionSelected(index) = &event.kind
            {
                self.quantity.set(*index as u32 + 1);
            } else if event.kind == WidgetEventKind::Pressed
                && let Some(action) = self.actions.get(&event.widget)
            {
                actions.push(action.clone());
            }
        }
        actions
    }
}

/// Builds a crafting menu, showing unavailable recipes disabled with the
/// reason they cannot currently be crafted.
pub fn build_crafting_menu(
    ui: &mut Ui,
    recipes: &RecipeRegistry,
    inventory: &Inventory,
    items: &ItemRegistry,
    unlocks: &RecipeUnlocks,
) -> Result<GameplayMenu, EconomyError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    let quantities: Vec<_> = (1..=10).map(|amount| amount.to_string()).collect();
    let quantity_labels: Vec<_> = quantities.iter().map(String::as_str).collect();
    let quantity_widget = ui.add_dropdown(Some(root), &quantity_labels, 0, 100.0)?;
    let mut actions = BTreeMap::new();
    for recipe in recipes.iter() {
        let status = recipe_availability(inventory, items, unlocks, recipe)?;
        let row = ui.add_panel(Some(root), UiLayout::horizontal(6.0))?;
        let inputs = recipe
            .ingredients
            .iter()
            .map(|entry| format!("{} x{}", entry.item, entry.quantity))
            .collect::<Vec<_>>()
            .join(" + ");
        let outputs = recipe
            .outputs
            .iter()
            .map(|entry| format!("{} x{}", entry.item, entry.quantity))
            .collect::<Vec<_>>()
            .join(" + ");
        ui.add_label(
            Some(row),
            &format!("{}: {inputs} -> {outputs}", recipe.id.as_str()),
        )?;
        ui.add_label(Some(row), &recipe_status_text(&status))?;
        let button = ui.add_button(Some(row), "Craft")?;
        ui.set_enabled(button, status == RecipeAvailability::Available);
        actions.insert(button, MenuAction::Craft(recipe.id.as_str().to_owned()));
    }
    Ok(GameplayMenu {
        root,
        actions,
        quantity_widget: Some(quantity_widget),
        quantity: QuantitySelection::new(10),
    })
}

fn recipe_status_text(status: &RecipeAvailability) -> String {
    match status {
        RecipeAvailability::Available => "Ready".into(),
        RecipeAvailability::Locked(flags) => format!("Locked: {}", flags.join(", ")),
        RecipeAvailability::MissingIngredients(ingredients) => format!(
            "Need {}",
            ingredients
                .iter()
                .map(|ingredient| format!("{} x{}", ingredient.item, ingredient.quantity))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        RecipeAvailability::OutputCapacity => "No output space".into(),
    }
}

/// Builds a station menu with progress, queued work and disabled recipe
/// actions while the queue is full.
pub fn build_processing_menu(
    ui: &mut Ui,
    station: &ProcessingStation,
    recipes: &ProcessingRegistry,
) -> Result<GameplayMenu, EconomyError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    if let Some(active) = station.active() {
        let progress = station.progress(recipes) * 100.0;
        ui.add_label(
            Some(root),
            &format!("Processing {}: {progress:.0}%", active.recipe()),
        )?;
    } else {
        ui.add_label(Some(root), "Idle")?;
    }
    ui.add_label(Some(root), &format!("Queued jobs: {}", station.queued()))?;
    ui.add_label(
        Some(root),
        &format!("Input: {}", inventory_summary(station.input())),
    )?;
    ui.add_label(
        Some(root),
        &format!("Output: {}", inventory_summary(station.output())),
    )?;
    let is_full =
        station.queued() + usize::from(station.active().is_some()) >= station.queue_capacity();
    let mut actions = BTreeMap::new();
    for recipe in recipes.iter() {
        let row = ui.add_panel(Some(root), UiLayout::horizontal(6.0))?;
        let has_input = station
            .input()
            .contains(&recipe.input.item, recipe.input.quantity);
        let can_queue = !is_full && has_input;
        ui.add_label(
            Some(row),
            &format!(
                "{}: {} x{} -> {} x{}",
                recipe.id,
                recipe.input.item,
                recipe.input.quantity,
                recipe.output.item,
                recipe.output.quantity
            ),
        )?;
        let button = ui.add_button(Some(row), "Queue")?;
        let availability = if is_full {
            "Queue full"
        } else if !has_input {
            "Missing input"
        } else {
            "Available"
        };
        ui.add_label(Some(row), availability)?;
        ui.set_enabled(button, can_queue);
        actions.insert(button, MenuAction::QueueProcessing(recipe.id.clone()));
    }
    Ok(GameplayMenu {
        root,
        actions,
        quantity_widget: None,
        quantity: QuantitySelection::new(1),
    })
}

/// Builds a shop menu with stock, prices and enabled/disabled buy and sell
/// actions. A dropdown chooses quantities from 1 through `max_quantity`.
pub fn build_shop_menu(
    ui: &mut Ui,
    merchant: &Merchant,
    inventory: &Inventory,
    wallet: Wallet,
    items: &ItemRegistry,
    pricing: PricingRules,
    max_quantity: u32,
) -> Result<GameplayMenu, EconomyError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    ui.add_label(Some(root), &format!("Currency: {}", wallet.balance()))?;
    let max_quantity = max_quantity.clamp(1, 10);
    let labels: Vec<_> = (1..=max_quantity)
        .map(|amount| amount.to_string())
        .collect();
    let label_refs: Vec<_> = labels.iter().map(String::as_str).collect();
    let quantity_widget = ui.add_dropdown(Some(root), &label_refs, 0, 100.0)?;
    let mut actions = BTreeMap::new();

    for offer in merchant.offers() {
        let row = ui.add_panel(Some(root), UiLayout::horizontal(6.0))?;
        let stock = merchant.stock().count(&offer.item);
        let held = inventory.count(&offer.item);
        let buy_cost = pricing.buy_total(offer.buy_price, 1)?;
        let sell_value = pricing.sell_total(offer.sell_price, 1)?;
        let has_room = one_item_fits(inventory, items, &offer.item)?;
        ui.add_label(
            Some(row),
            &format!(
                "{} (stock {stock}, held {held}; buy {buy_cost}, sell {sell_value})",
                offer.item
            ),
        )?;
        let buy_button = ui.add_button(Some(row), "Buy")?;
        let buy_reason = if stock == 0 {
            "Out of stock"
        } else if wallet.balance() < buy_cost {
            "Not enough currency"
        } else if !has_room {
            "No inventory space"
        } else {
            "Available"
        };
        ui.add_label(Some(row), buy_reason)?;
        ui.set_enabled(buy_button, buy_reason == "Available");
        actions.insert(buy_button, MenuAction::Purchase(offer.item.clone()));

        let sell_button = ui.add_button(Some(row), "Sell")?;
        let sell_available =
            held > 0 && merchant.balance() >= sell_value && stock < offer.stock_limit;
        let sell_reason = if held == 0 {
            "Nothing to sell"
        } else if merchant.balance() < sell_value {
            "Merchant cannot afford"
        } else if stock >= offer.stock_limit {
            "Merchant stock full"
        } else {
            "Available"
        };
        ui.add_label(Some(row), sell_reason)?;
        ui.set_enabled(sell_button, sell_available);
        actions.insert(sell_button, MenuAction::Sell(offer.item.clone()));
    }
    Ok(GameplayMenu {
        root,
        actions,
        quantity_widget: Some(quantity_widget),
        quantity: QuantitySelection::new(max_quantity),
    })
}

fn inventory_summary(inventory: &Inventory) -> String {
    let contents: Vec<_> = inventory
        .iter()
        .map(|(_, stack)| format!("{} x{}", stack.item(), stack.quantity()))
        .collect();
    if contents.is_empty() {
        "Empty".to_owned()
    } else {
        contents.join(", ")
    }
}

fn one_item_fits(
    inventory: &Inventory,
    items: &ItemRegistry,
    item: &str,
) -> Result<bool, EconomyError> {
    let mut simulated = inventory.clone();
    let simulated_items = items.clone();
    let stack = simulated_items.create_stack(item, 1)?;
    match apply_outputs(
        &mut simulated,
        &simulated_items,
        &[super::recipe::RecipeOutput::new(item, stack.quantity())],
    ) {
        Ok(_) => Ok(true),
        Err(EconomyError::Inventory(_)) => Ok(false),
        Err(error) => Err(error),
    }
}
