//! On-screen inventory panels: slot widgets with icons, quantities and
//! tooltips, selection, drag and drop, stack splitting and quick transfer.
//!
//! The panels are plain [`Ui`] nodes. [`InventoryUi`] keeps a small cache of
//! what each slot last showed, so a refresh only touches the nodes whose
//! item or quantity actually changed.

use std::collections::HashMap;
use std::ops::Range;

use rust_game_engine::{
    Anchor, EventCursor, FontId, Input, KeyCode, MouseButton, Placement, SystemResult, TextStyle,
    Ui, UiContent, UiEdges, UiEvent, UiEventKind, UiId, UiImage, UiInputMode, UiLayout, UiNode,
    UiText, WidgetEvent, WidgetEventKind, World,
};

use super::container::Inventory;
use super::ecs::{inventory, move_between, transfer, with_inventory, with_registry};
use super::hotbar::Hotbar;
use super::slot::SlotRestriction;
use super::visuals::ItemSprites;
use super::{InventoryError, InventoryRef};
use crate::items::{ItemId, ItemRegistry};

// The drag "kind" shared by every inventory slot, so slots only accept drops
// from other slots.
const SLOT_DRAG_KIND: u32 = 0x1A7E;

/// Colors and sizes shared by all inventory panels.
#[derive(Debug, Clone)]
pub struct InventoryUiStyle {
    /// Font for quantities, titles and key numbers.
    pub font: FontId,
    /// Text size in UI pixels.
    pub font_size: f32,
    /// Width and height of a slot in UI pixels.
    pub slot_size: f32,
    /// Gap between slots and panel padding.
    pub spacing: f32,
    /// Panel background.
    pub panel_color: [f32; 4],
    /// Slot background.
    pub slot_color: [f32; 4],
    /// Slot border.
    pub border_color: [f32; 4],
    /// Border of the active hotbar slot.
    pub active_color: [f32; 4],
    /// Border of the selected slot.
    pub selected_color: [f32; 4],
}

impl InventoryUiStyle {
    /// A dark style using `font`.
    pub fn new(font: FontId) -> Self {
        Self {
            font,
            font_size: 8.0,
            slot_size: 20.0,
            spacing: 2.0,
            panel_color: [0.08, 0.08, 0.12, 0.9],
            slot_color: [0.2, 0.2, 0.27, 1.0],
            border_color: [0.35, 0.35, 0.45, 1.0],
            active_color: [1.0, 1.0, 1.0, 1.0],
            selected_color: [1.0, 0.8, 0.2, 1.0],
        }
    }
}

/// Describes a panel to add with [`InventoryUi::add_panel`].
#[derive(Debug, Clone)]
pub struct PanelSpec {
    source: InventoryRef,
    slots: Vec<usize>,
    columns: usize,
    title: Option<String>,
    parent: Option<UiId>,
    placement: Placement,
    hotbar: bool,
}

impl PanelSpec {
    /// A panel showing every slot of `source`, in rows of 4.
    pub fn new(source: InventoryRef) -> Self {
        Self {
            source,
            slots: Vec::new(),
            columns: 4,
            title: None,
            parent: None,
            placement: Placement::default(),
            hotbar: false,
        }
    }

    /// Shows only these slots instead of all of them.
    pub fn slots(mut self, slots: Range<usize>) -> Self {
        self.slots = slots.collect();
        self
    }

    /// Slots per row.
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.max(1);
        self
    }

    /// A heading above the slots.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The UI node to put the panel under (the screen if not set).
    pub fn parent(mut self, parent: UiId) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Where the panel sits in its parent.
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// Makes this a hotbar panel: it shows the slots the source's
    /// [`Hotbar`] points at, in one row, numbered, with the active one
    /// highlighted. Clicking a slot makes it active.
    pub fn hotbar(mut self) -> Self {
        self.hotbar = true;
        self
    }
}

/// Identifies a panel added to an [`InventoryUi`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PanelId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Highlight {
    None,
    Active,
    Selected,
}

// One slot widget: its nodes and what it last displayed.
struct SlotView {
    node: UiId,
    icon: UiId,
    quantity: UiId,
    slot: usize,
    // Outer `None`: never drawn yet. Inner `None`: drawn as empty.
    shown: Option<Option<(ItemId, u32)>>,
    highlight: Highlight,
}

struct Panel {
    source: InventoryRef,
    root: UiId,
    hotbar: bool,
    slots: Vec<SlotView>,
}

/// Inventory panels and the input handling for them.
///
/// Store it as a world resource and add [`InventoryPlugin`](super::InventoryPlugin)
/// so [`update`](Self::update) runs every frame.
pub struct InventoryUi {
    style: InventoryUiStyle,
    panels: Vec<Panel>,
    // Slot node -> (panel index, slot view index).
    lookup: HashMap<UiId, (usize, usize)>,
    selected: Option<(usize, usize)>,
    ui_events: EventCursor<UiEvent>,
    widget_events: EventCursor<WidgetEvent>,
}

// Fixed-size text for a label node, or nothing for an empty string.
fn label(text: &str, style: &InventoryUiStyle) -> UiContent {
    if text.is_empty() {
        UiContent::Empty
    } else {
        UiContent::Text(UiText::new(
            text,
            TextStyle::new(style.font, style.font_size),
        ))
    }
}

// A node that draws `content`.
fn content_node(content: UiContent) -> UiNode {
    let mut node = UiNode::new();
    node.content = content;
    node
}

fn restriction_text(restriction: &SlotRestriction) -> Option<String> {
    match restriction {
        SlotRestriction::Any => None,
        SlotRestriction::Category(category) => Some(format!("{category:?} slot")),
        SlotRestriction::Tag(tag) => Some(format!("{tag} slot")),
        SlotRestriction::EquipSlot(name) => Some(format!("{name} slot")),
    }
}

// A refused action (full chest, wrong slot, ...) is normal play, not an error.
fn forgive(result: Result<(), InventoryError>) -> Result<(), InventoryError> {
    match result {
        Err(
            InventoryError::Restricted { .. }
            | InventoryError::NoSpace { .. }
            | InventoryError::EmptySlot(_)
            | InventoryError::NotEnough { .. }
            | InventoryError::SameInventory
            | InventoryError::Item(_),
        ) => Ok(()),
        other => other,
    }
}

impl InventoryUi {
    /// An interface with no panels.
    pub fn new(style: InventoryUiStyle) -> Self {
        Self {
            style,
            panels: Vec::new(),
            lookup: HashMap::new(),
            selected: None,
            ui_events: EventCursor::new(),
            widget_events: EventCursor::new(),
        }
    }

    /// Builds a panel in the world's [`Ui`].
    pub fn add_panel(&mut self, world: &World, spec: PanelSpec) -> Result<PanelId, InventoryError> {
        let slots = if spec.hotbar {
            world
                .get::<Hotbar>(spec.source.entity)
                .map(|hotbar| hotbar.slots().to_vec())
                .ok_or(InventoryError::MissingHotbar)?
        } else if spec.slots.is_empty() {
            let capacity = inventory(world, spec.source)
                .ok_or(InventoryError::MissingInventory(spec.source))?
                .capacity();
            (0..capacity).collect()
        } else {
            spec.slots.clone()
        };
        let style = self.style.clone();
        let columns = if spec.hotbar {
            slots.len().max(1)
        } else {
            spec.columns
        };
        let panel_index = self.panels.len();

        let mut ui = world.resource_mut::<Ui>()?;
        let root = ui.add(
            spec.parent,
            UiNode::new()
                .with_placement(spec.placement)
                .with_layout(UiLayout::vertical(style.spacing))
                .with_padding(UiEdges::all(style.spacing))
                .with_background(style.panel_color)
                .with_input(UiInputMode::Block),
        )?;
        if let Some(title) = &spec.title {
            ui.add(Some(root), content_node(label(title, &style)))?;
        }
        let grid = ui.add(
            Some(root),
            UiNode::new().with_layout(UiLayout::grid(columns, style.spacing)),
        )?;

        let mut views = Vec::new();
        for (position, slot) in slots.into_iter().enumerate() {
            let node = ui.add(
                Some(grid),
                UiNode::new()
                    .with_fixed_size(style.slot_size, style.slot_size)
                    .with_background(style.slot_color)
                    .with_border(1.0, style.border_color)
                    .with_input(UiInputMode::Block)
                    .with_focusable(),
            )?;
            let icon = ui.add(
                Some(node),
                UiNode::new()
                    .with_placement(Placement::fill())
                    .with_padding(UiEdges::all(2.0)),
            )?;
            let quantity = ui.add(
                Some(node),
                UiNode::new().with_placement(Placement::anchored(
                    Anchor::BOTTOM_RIGHT,
                    Anchor::BOTTOM_RIGHT,
                    [-1.0, -1.0],
                )),
            )?;
            if spec.hotbar {
                let number = (position + 1) % 10;
                ui.add(Some(node), {
                    let mut number_node = content_node(label(&number.to_string(), &style));
                    number_node.placement =
                        Placement::anchored(Anchor::TOP_LEFT, Anchor::TOP_LEFT, [1.0, 1.0]);
                    number_node
                })?;
            }
            ui.make_draggable(
                node,
                SLOT_DRAG_KIND,
                ((panel_index as u64) << 32) | position as u64,
            )?;
            ui.make_drop_target(node, &[SLOT_DRAG_KIND])?;
            self.lookup.insert(node, (panel_index, position));
            views.push(SlotView {
                node,
                icon,
                quantity,
                slot,
                shown: None,
                highlight: Highlight::None,
            });
        }
        drop(ui);

        self.panels.push(Panel {
            source: spec.source,
            root,
            hotbar: spec.hotbar,
            slots: views,
        });
        Ok(PanelId(panel_index))
    }

    /// Shows or hides a panel.
    pub fn set_visible(
        &self,
        world: &World,
        panel: PanelId,
        visible: bool,
    ) -> Result<(), InventoryError> {
        let root = self.panels[panel.0].root;
        world.resource_mut::<Ui>()?.set_visible(root, visible);
        Ok(())
    }

    /// Whether a panel is shown.
    pub fn is_visible(&self, world: &World, panel: PanelId) -> bool {
        let root = self.panels[panel.0].root;
        world
            .resource::<Ui>()
            .ok()
            .and_then(|ui| ui.node(root).map(|node| node.visible))
            .unwrap_or(false)
    }

    /// The panel's root node.
    pub fn panel_root(&self, panel: PanelId) -> UiId {
        self.panels[panel.0].root
    }

    /// The node of the `index`th slot shown by a panel.
    pub fn slot_node(&self, panel: PanelId, index: usize) -> Option<UiId> {
        Some(self.panels.get(panel.0)?.slots.get(index)?.node)
    }

    /// The selected slot: which inventory and which of its slots.
    pub fn selected(&self) -> Option<(InventoryRef, usize)> {
        let (panel, view) = self.selected?;
        let panel = &self.panels[panel];
        Some((panel.source, panel.slots[view].slot))
    }

    /// Handles slot clicks and drops since the last call, then redraws any
    /// slot whose contents changed. Does nothing without a [`Ui`] resource.
    pub fn update(&mut self, world: &mut World) -> Result<(), InventoryError> {
        if !world.has_resource::<Ui>() {
            return Ok(());
        }
        let clicks: Vec<(UiId, MouseButton)> = match world.events::<UiEvent>() {
            Ok(events) => events
                .read(&mut self.ui_events)
                .filter_map(|event| match event.kind {
                    UiEventKind::Click(button) if event.receiver == event.target => {
                        Some((event.receiver, button))
                    }
                    _ => None,
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        let drops: Vec<(UiId, UiId)> = match world.events::<WidgetEvent>() {
            Ok(events) => events
                .read(&mut self.widget_events)
                .filter_map(|event| match event.kind {
                    WidgetEventKind::Dropped { source, kind, .. } if kind == SLOT_DRAG_KIND => {
                        Some((source, event.widget))
                    }
                    _ => None,
                })
                .collect(),
            Err(_) => Vec::new(),
        };

        let shift = world
            .resource::<Input>()
            .map(|input| input.key_held(KeyCode::ShiftLeft) || input.key_held(KeyCode::ShiftRight))
            .unwrap_or(false);
        for (node, button) in clicks {
            if let Some(&(panel, view)) = self.lookup.get(&node) {
                forgive(self.on_click(world, panel, view, button, shift))?;
            }
        }
        for (source, target) in drops {
            if let (Some(&from), Some(&to)) = (self.lookup.get(&source), self.lookup.get(&target)) {
                forgive(self.on_drop(world, from, to))?;
            }
        }
        self.refresh(world)
    }

    fn on_click(
        &mut self,
        world: &mut World,
        panel: usize,
        view: usize,
        button: MouseButton,
        shift: bool,
    ) -> Result<(), InventoryError> {
        let source = self.panels[panel].source;
        let slot = self.panels[panel].slots[view].slot;
        match button {
            MouseButton::Left if shift => {
                let Some(target) = self.next_target(world, panel) else {
                    return Ok(());
                };
                transfer(world, source, slot, target, None).map(|_| ())
            }
            MouseButton::Left => {
                self.selected = Some((panel, view));
                if self.panels[panel].hotbar
                    && let Some(hotbar) = world.get_mut::<Hotbar>(source.entity)
                {
                    hotbar.select(view);
                }
                Ok(())
            }
            MouseButton::Right => with_registry(world, |world, registry| {
                with_inventory(world, source, |inventory| {
                    let half = inventory.get(slot).map_or(0, |stack| stack.quantity() / 2);
                    inventory.split(registry, slot, half).map(|_| ())
                })
                .and_then(|inner| inner)
            })
            .and_then(|inner| inner),
            _ => Ok(()),
        }
    }

    // The next visible panel (after `from`, wrapping) showing a different
    // inventory: where shift-click sends items.
    fn next_target(&self, world: &World, from: usize) -> Option<InventoryRef> {
        let count = self.panels.len();
        (1..count)
            .map(|step| &self.panels[(from + step) % count])
            .find(|panel| {
                panel.source != self.panels[from].source && self.is_visible_root(world, panel.root)
            })
            .map(|panel| panel.source)
    }

    fn is_visible_root(&self, world: &World, root: UiId) -> bool {
        world
            .resource::<Ui>()
            .ok()
            .and_then(|ui| ui.node(root).map(|node| node.visible))
            .unwrap_or(false)
    }

    fn on_drop(
        &mut self,
        world: &mut World,
        from: (usize, usize),
        to: (usize, usize),
    ) -> Result<(), InventoryError> {
        if from == to {
            return Ok(());
        }
        let (source, from_slot) = (
            self.panels[from.0].source,
            self.panels[from.0].slots[from.1].slot,
        );
        let (target, to_slot) = (self.panels[to.0].source, self.panels[to.0].slots[to.1].slot);
        move_between(world, source, from_slot, target, to_slot).map(|_| ())
    }

    /// Redraws every slot whose contents or highlight changed.
    pub fn refresh(&mut self, world: &World) -> Result<(), InventoryError> {
        let (Ok(registry), Ok(sprites)) = (
            world.resource::<ItemRegistry>(),
            world.resource::<ItemSprites>(),
        ) else {
            return Ok(());
        };
        let mut ui = world.resource_mut::<Ui>()?;
        let style = &self.style;
        let selected = self.selected;

        for (panel_index, panel) in self.panels.iter_mut().enumerate() {
            let held: Option<&Inventory> = inventory(world, panel.source);
            let active = if panel.hotbar {
                world.get::<Hotbar>(panel.source.entity).map(Hotbar::active)
            } else {
                None
            };
            for (view_index, view) in panel.slots.iter_mut().enumerate() {
                let wanted = held
                    .and_then(|inventory| inventory.get(view.slot))
                    .map(|stack| (stack.item().clone(), stack.quantity()));
                if view.shown.as_ref() != Some(&wanted) {
                    let restriction = held
                        .and_then(|inventory| inventory.slot(view.slot).ok())
                        .and_then(|slot| restriction_text(slot.restriction()));
                    draw_slot(
                        &mut ui,
                        style,
                        view,
                        &wanted,
                        restriction,
                        &registry,
                        &sprites,
                    )?;
                    view.shown = Some(wanted);
                }
                let highlight = if selected == Some((panel_index, view_index)) {
                    Highlight::Selected
                } else if active == Some(view_index) {
                    Highlight::Active
                } else {
                    Highlight::None
                };
                if highlight != view.highlight {
                    let color = match highlight {
                        Highlight::None => style.border_color,
                        Highlight::Active => style.active_color,
                        Highlight::Selected => style.selected_color,
                    };
                    let width = if highlight == Highlight::None {
                        1.0
                    } else {
                        2.0
                    };
                    if let Some(node) = ui.node_mut(view.node) {
                        node.border = Some((width, color));
                    }
                    view.highlight = highlight;
                }
            }
        }
        Ok(())
    }
}

// Shows `wanted` (or an empty slot) in one slot widget.
fn draw_slot(
    ui: &mut Ui,
    style: &InventoryUiStyle,
    view: &SlotView,
    wanted: &Option<(ItemId, u32)>,
    restriction: Option<String>,
    registry: &ItemRegistry,
    sprites: &ItemSprites,
) -> Result<(), InventoryError> {
    let definition = wanted
        .as_ref()
        .and_then(|(item, _)| registry.get(item.as_str()));
    let image = definition
        .and_then(|definition| definition.sprite.as_ref())
        .and_then(|sprite| sprites.lookup(sprite))
        .map(|(texture, region)| UiImage {
            region: Some(region),
            ..UiImage::new(texture)
        });

    if let Some(node) = ui.node_mut(view.icon) {
        node.content = image.clone().map_or(UiContent::Empty, UiContent::Image);
    }
    let quantity = match wanted {
        Some((_, quantity)) if *quantity > 1 => quantity.to_string(),
        _ => String::new(),
    };
    if let Some(node) = ui.node_mut(view.quantity) {
        node.content = label(&quantity, style);
    }

    let tooltip = match (definition, wanted) {
        (Some(definition), Some((_, quantity))) => {
            let mut text = definition.name.clone();
            if !definition.description.is_empty() {
                text.push('\n');
                text.push_str(&definition.description);
            }
            if *quantity > 1 {
                text.push_str(&format!("\nQuantity: {quantity}"));
            }
            Some(text)
        }
        _ => restriction,
    };
    ui.set_tooltip(view.node, tooltip.as_deref());

    // While dragging, show just the icon rather than a copy of the slot.
    if let Some(image) = image {
        ui.set_drag_preview(
            view.node,
            UiNode::new()
                .with_fixed_size(style.slot_size, style.slot_size)
                .with_image(image),
        )?;
    }
    Ok(())
}

/// Runs [`InventoryUi::update`] for the world's `InventoryUi` resource, if it
/// has one.
pub(super) fn inventory_ui_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<InventoryUi>() {
        return Ok(());
    }
    world.resource_scope::<InventoryUi, _>(|world, ui| ui.update(world))??;
    Ok(())
}
