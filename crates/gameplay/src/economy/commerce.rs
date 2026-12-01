use std::collections::BTreeMap;

use rust_game_engine::{Component, Entity, World};

use crate::inventory::Inventory;

use super::EconomyError;

/// A player's spendable currency.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wallet {
    balance: u64,
}

impl Component for Wallet {}

impl Wallet {
    /// Creates a wallet with `balance` currency units.
    pub fn new(balance: u64) -> Self {
        Self { balance }
    }

    /// The current balance.
    pub fn balance(&self) -> u64 {
        self.balance
    }

    /// Adds currency, failing without changing the balance on overflow.
    pub fn deposit(&mut self, amount: u64) -> Result<(), EconomyError> {
        self.balance = self
            .balance
            .checked_add(amount)
            .ok_or(EconomyError::PriceOverflow)?;
        Ok(())
    }

    /// Removes currency, failing if the wallet cannot cover it.
    pub fn withdraw(&mut self, amount: u64) -> Result<(), EconomyError> {
        if self.balance < amount {
            return Err(EconomyError::InsufficientFunds {
                needed: amount,
                available: self.balance,
            });
        }
        self.balance -= amount;
        Ok(())
    }
}

/// A merchant's price and stock limits for one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerchantOffer {
    /// Item definition id.
    pub item: String,
    /// Base price charged per item.
    pub buy_price: u64,
    /// Base price paid per item.
    pub sell_price: u64,
    /// Maximum stock after restocking.
    pub stock_limit: u32,
    /// Quantity added during each restock.
    pub restock_quantity: u32,
}

/// A merchant's stock inventory and set of offers.
#[derive(Debug, Clone)]
pub struct Merchant {
    stock: Inventory,
    offers: BTreeMap<String, MerchantOffer>,
    balance: u64,
}

impl Component for Merchant {}

impl Merchant {
    /// Creates a merchant with stock slots and starting currency.
    pub fn new(stock_slots: usize, balance: u64) -> Self {
        Self {
            stock: Inventory::new(stock_slots),
            offers: BTreeMap::new(),
            balance,
        }
    }

    /// Adds an offer, defining prices and restocking limits for `item`.
    pub fn add_offer(
        &mut self,
        item: &str,
        buy_price: u64,
        sell_price: u64,
        stock_limit: u32,
        restock_quantity: u32,
    ) -> Result<(), EconomyError> {
        if item.is_empty() || restock_quantity > stock_limit {
            return Err(EconomyError::InvalidDefinition {
                id: item.to_owned(),
                reason: "item ids must be non-empty and restock quantity must fit stock limit"
                    .into(),
            });
        }
        if self.offers.contains_key(item) {
            return Err(EconomyError::DuplicateDefinition(item.to_owned()));
        }
        self.offers.insert(
            item.to_owned(),
            MerchantOffer {
                item: item.to_owned(),
                buy_price,
                sell_price,
                stock_limit,
                restock_quantity,
            },
        );
        Ok(())
    }

    /// The merchant's stock inventory.
    pub fn stock(&self) -> &Inventory {
        &self.stock
    }

    /// Mutable merchant stock, for initial stocking or taking purchases.
    pub fn stock_mut(&mut self) -> &mut Inventory {
        &mut self.stock
    }

    /// Configured offers.
    pub fn offers(&self) -> impl Iterator<Item = &MerchantOffer> {
        self.offers.values()
    }

    /// The merchant's available currency for buying items from players.
    pub fn balance(&self) -> u64 {
        self.balance
    }
}

/// Configurable price adjustments, expressed in basis points (10,000 = 100%).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PricingRules {
    /// Multiplier applied to the merchant's buy price.
    pub buy_markup_bps: u32,
    /// Multiplier applied to the merchant's sell price.
    pub sell_rate_bps: u32,
}

impl Default for PricingRules {
    fn default() -> Self {
        Self {
            buy_markup_bps: 10_000,
            sell_rate_bps: 10_000,
        }
    }
}

impl PricingRules {
    /// Applies a multiplier, rounding prices up to the nearest currency unit.
    pub fn buy_total(self, unit_price: u64, quantity: u32) -> Result<u64, EconomyError> {
        scaled_price(unit_price, quantity, self.buy_markup_bps, true)
    }

    /// Applies the sell rate, rounding down.
    pub fn sell_total(self, unit_price: u64, quantity: u32) -> Result<u64, EconomyError> {
        scaled_price(unit_price, quantity, self.sell_rate_bps, false)
    }
}

fn scaled_price(
    unit_price: u64,
    quantity: u32,
    rate_bps: u32,
    round_up: bool,
) -> Result<u64, EconomyError> {
    if quantity == 0 {
        return Err(EconomyError::InvalidQuantity);
    }
    let numerator = u128::from(unit_price)
        .checked_mul(u128::from(quantity))
        .and_then(|value| value.checked_mul(u128::from(rate_bps)))
        .ok_or(EconomyError::PriceOverflow)?;
    let denominator = 10_000_u128;
    let adjusted = if round_up {
        numerator
            .checked_add(denominator - 1)
            .ok_or(EconomyError::PriceOverflow)?
            / denominator
    } else {
        numerator / denominator
    };
    u64::try_from(adjusted).map_err(|_| EconomyError::PriceOverflow)
}

/// Sent after a purchase or sale commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeCompleted {
    /// Player entity.
    pub player: Entity,
    /// Merchant entity.
    pub merchant: Entity,
    /// Item traded.
    pub item: String,
    /// Quantity traded.
    pub quantity: u32,
    /// Currency transferred.
    pub total_price: u64,
    /// True for purchases, false for sales.
    pub purchase: bool,
}

/// Buys `quantity` items with an all-or-nothing inventory and wallet update.
pub fn purchase(
    world: &mut World,
    player: Entity,
    merchant_entity: Entity,
    item: &str,
    quantity: u32,
    pricing: PricingRules,
) -> Result<u64, EconomyError> {
    if player == merchant_entity {
        return Err(EconomyError::SameTradeEntity);
    }
    let mut merchant =
        world
            .get::<Merchant>(merchant_entity)
            .cloned()
            .ok_or(EconomyError::MissingComponent {
                entity: merchant_entity,
                component: std::any::type_name::<Merchant>(),
            })?;
    let mut inventory =
        world
            .get::<Inventory>(player)
            .cloned()
            .ok_or(EconomyError::MissingComponent {
                entity: player,
                component: std::any::type_name::<Inventory>(),
            })?;
    let mut wallet = *world
        .get::<Wallet>(player)
        .ok_or(EconomyError::MissingComponent {
            entity: player,
            component: std::any::type_name::<Wallet>(),
        })?;
    let offer = merchant
        .offers
        .get(item)
        .ok_or_else(|| EconomyError::UnavailableItem(item.to_owned()))?;
    let stock = merchant.stock.count(item);
    if quantity == 0 || quantity > stock {
        return Err(EconomyError::InsufficientStock {
            item: item.to_owned(),
            requested: quantity,
            available: stock,
        });
    }
    let total = pricing.buy_total(offer.buy_price, quantity)?;
    if wallet.balance < total {
        return Err(EconomyError::InsufficientFunds {
            needed: total,
            available: wallet.balance,
        });
    }
    let mut stock_after = merchant.stock.clone();
    let stacks = stock_after.remove_item(item, quantity)?;
    let items = world.resource::<crate::items::ItemRegistry>()?;
    for stack in stacks {
        inventory.try_add(&items, stack)?;
    }
    drop(items);
    merchant.stock = stock_after;
    merchant.balance = merchant
        .balance
        .checked_add(total)
        .ok_or(EconomyError::PriceOverflow)?;
    wallet.balance -= total;

    *world
        .get_mut::<Inventory>(player)
        .ok_or(EconomyError::MissingComponent {
            entity: player,
            component: std::any::type_name::<Inventory>(),
        })? = inventory;
    *world
        .get_mut::<Wallet>(player)
        .ok_or(EconomyError::MissingComponent {
            entity: player,
            component: std::any::type_name::<Wallet>(),
        })? = wallet;
    *world
        .get_mut::<Merchant>(merchant_entity)
        .ok_or(EconomyError::MissingComponent {
            entity: merchant_entity,
            component: std::any::type_name::<Merchant>(),
        })? = merchant;
    world.send_event(TradeCompleted {
        player,
        merchant: merchant_entity,
        item: item.to_owned(),
        quantity,
        total_price: total,
        purchase: true,
    })?;
    Ok(total)
}

/// Sells `quantity` items from one of the player's inventories atomically.
pub fn sell(
    world: &mut World,
    player: Entity,
    player_inventory: crate::inventory::InventoryRef,
    merchant_entity: Entity,
    item: &str,
    quantity: u32,
    pricing: PricingRules,
) -> Result<u64, EconomyError> {
    if player == merchant_entity {
        return Err(EconomyError::SameTradeEntity);
    }
    let mut merchant =
        world
            .get::<Merchant>(merchant_entity)
            .cloned()
            .ok_or(EconomyError::MissingComponent {
                entity: merchant_entity,
                component: std::any::type_name::<Merchant>(),
            })?;
    let mut inventory = crate::inventory::inventory(world, player_inventory)
        .cloned()
        .ok_or(EconomyError::MissingComponent {
            entity: player_inventory.entity,
            component: "inventory",
        })?;
    let mut wallet = *world
        .get::<Wallet>(player)
        .ok_or(EconomyError::MissingComponent {
            entity: player,
            component: std::any::type_name::<Wallet>(),
        })?;
    let offer = merchant
        .offers
        .get(item)
        .ok_or_else(|| EconomyError::UnavailableItem(item.to_owned()))?;
    if quantity == 0 || inventory.count(item) < quantity {
        return Err(EconomyError::InsufficientItems {
            item: item.to_owned(),
            requested: quantity,
            available: inventory.count(item),
        });
    }
    let total = pricing.sell_total(offer.sell_price, quantity)?;
    if merchant.balance < total {
        return Err(EconomyError::InsufficientFunds {
            needed: total,
            available: merchant.balance,
        });
    }

    let mut merchant_stock = merchant.stock.clone();
    let current = merchant_stock.count(item);
    if current.saturating_add(quantity) > offer.stock_limit {
        return Err(EconomyError::InsufficientStock {
            item: item.to_owned(),
            requested: quantity,
            available: offer.stock_limit.saturating_sub(current),
        });
    }
    let removed = inventory.remove_item(item, quantity)?;
    let items = world.resource::<crate::items::ItemRegistry>()?;
    for stack in removed {
        merchant_stock.try_add(&items, stack)?;
    }
    drop(items);
    merchant.stock = merchant_stock;
    merchant.balance -= total;
    wallet.balance = wallet
        .balance
        .checked_add(total)
        .ok_or(EconomyError::PriceOverflow)?;

    match player_inventory.kind {
        crate::inventory::InventoryKind::Backpack => {
            *world.get_mut::<Inventory>(player_inventory.entity).ok_or(
                EconomyError::MissingComponent {
                    entity: player_inventory.entity,
                    component: std::any::type_name::<Inventory>(),
                },
            )? = inventory;
        }
        crate::inventory::InventoryKind::Equipment => {
            let equipment = world
                .get_mut::<crate::inventory::EquipmentInventory>(player_inventory.entity)
                .ok_or(EconomyError::MissingComponent {
                    entity: player_inventory.entity,
                    component: std::any::type_name::<crate::inventory::EquipmentInventory>(),
                })?;
            **equipment = inventory;
        }
    }
    *world
        .get_mut::<Wallet>(player)
        .ok_or(EconomyError::MissingComponent {
            entity: player,
            component: std::any::type_name::<Wallet>(),
        })? = wallet;
    *world
        .get_mut::<Merchant>(merchant_entity)
        .ok_or(EconomyError::MissingComponent {
            entity: merchant_entity,
            component: std::any::type_name::<Merchant>(),
        })? = merchant;
    world.send_event(TradeCompleted {
        player,
        merchant: merchant_entity,
        item: item.to_owned(),
        quantity,
        total_price: total,
        purchase: false,
    })?;
    Ok(total)
}

/// Restocks each offer by its configured amount, without exceeding its limit.
pub fn restock_merchant(world: &mut World, entity: Entity) -> Result<(), EconomyError> {
    let mut merchant =
        world
            .get::<Merchant>(entity)
            .cloned()
            .ok_or(EconomyError::MissingComponent {
                entity,
                component: std::any::type_name::<Merchant>(),
            })?;
    let items = world.resource::<crate::items::ItemRegistry>()?;
    for offer in merchant.offers.values() {
        let current = merchant.stock.count(&offer.item);
        let amount = offer
            .restock_quantity
            .min(offer.stock_limit.saturating_sub(current));
        if amount == 0 {
            continue;
        }
        let definition = items
            .get(&offer.item)
            .ok_or_else(|| crate::items::ItemError::UnknownItem(offer.item.clone()))?;
        let mut remaining = amount;
        while remaining > 0 {
            let count = remaining.min(definition.max_stack);
            let stack = items.create_stack(&offer.item, count)?;
            merchant.stock.try_add(&items, stack)?;
            remaining -= count;
        }
    }
    drop(items);
    *world
        .get_mut::<Merchant>(entity)
        .ok_or(EconomyError::MissingComponent {
            entity,
            component: std::any::type_name::<Merchant>(),
        })? = merchant;
    world.send_event(MerchantRestocked { merchant: entity })?;
    Ok(())
}

/// Sent after a merchant's inventory has been restocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MerchantRestocked {
    /// Merchant entity.
    pub merchant: Entity,
}
