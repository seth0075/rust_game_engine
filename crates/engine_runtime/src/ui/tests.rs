use std::time::Duration;

use super::render::clip_sprite;
use super::*;
use crate::{KeyCode, MouseButton, Sprite, Texture};

fn ui() -> Ui {
    let mut ui = Ui::new();
    ui.set_screen([200, 100]);
    ui
}

fn boxed(w: f32, h: f32) -> UiNode {
    UiNode::new().with_fixed_size(w, h)
}

fn at(x: f32, y: f32) -> UiInput {
    UiInput {
        pointer: Some([x, y]),
        ..UiInput::default()
    }
}

fn click_at(ui: &mut Ui, x: f32, y: f32, button: MouseButton, ms: u64) -> Vec<UiEvent> {
    let elapsed = Duration::from_millis(ms);
    let mut down = at(x, y);
    down.pressed = vec![button];
    down.elapsed = elapsed;
    let mut events = ui.update(&down, None).events;
    let mut up = at(x, y);
    up.released = vec![button];
    up.elapsed = elapsed;
    events.extend(ui.update(&up, None).events);
    events
}

fn kinds(events: &[UiEvent], receiver: UiId) -> Vec<UiEventKind> {
    events
        .iter()
        .filter(|event| event.receiver == receiver)
        .map(|event| event.kind)
        .collect()
}

#[test]
fn ids_are_generational() {
    let mut ui = ui();
    let a = ui.add(None, boxed(10.0, 10.0)).unwrap();
    assert!(ui.remove(a));
    let b = ui.add(None, boxed(10.0, 10.0)).unwrap();
    assert_ne!(a, b);
    assert!(!ui.contains(a));
    assert!(ui.contains(b));
    assert!(matches!(
        ui.add(Some(a), UiNode::new()),
        Err(UiError::UnknownNode(_))
    ));
}

#[test]
fn removing_a_node_removes_its_subtree() {
    let mut ui = ui();
    let parent = ui.add(None, boxed(50.0, 50.0)).unwrap();
    let child = ui.add(Some(parent), boxed(10.0, 10.0)).unwrap();
    ui.remove(parent);
    assert!(!ui.contains(child));
    assert!(ui.roots().is_empty());
}

#[test]
fn reparenting_rejects_cycles() {
    let mut ui = ui();
    let a = ui.add(None, UiNode::new()).unwrap();
    let b = ui.add(Some(a), UiNode::new()).unwrap();
    assert!(matches!(ui.set_parent(a, Some(b)), Err(UiError::Cycle)));
    ui.set_parent(b, None).unwrap();
    assert_eq!(ui.parent(b), None);
    assert!(ui.children(a).is_empty());
}

#[test]
fn hidden_nodes_hide_descendants() {
    let mut ui = ui();
    let parent = ui.add(None, boxed(50.0, 50.0)).unwrap();
    let child = ui.add(Some(parent), boxed(10.0, 10.0)).unwrap();
    ui.set_visible(parent, false);
    assert!(!ui.is_visible(child));
    assert!(!ui.paint_order().contains(&child));
    ui.set_visible(parent, true);
    assert!(ui.paint_order().contains(&child));
}

#[test]
fn paint_order_follows_z_then_insertion() {
    let mut ui = ui();
    let a = ui.add(None, boxed(10.0, 10.0).with_z(1)).unwrap();
    let b = ui.add(None, boxed(10.0, 10.0)).unwrap();
    let c = ui.add(None, boxed(10.0, 10.0)).unwrap();
    assert_eq!(ui.paint_order(), vec![b, c, a]);
}

#[test]
fn absolute_anchor_margin_and_padding() {
    let mut ui = ui();
    let root = ui
        .add(
            None,
            boxed(100.0, 50.0)
                .with_placement(Placement::absolute(10.0, 20.0))
                .with_padding(UiEdges::all(5.0)),
        )
        .unwrap();
    let corner = ui
        .add(
            Some(root),
            boxed(10.0, 10.0).with_placement(Placement::anchored(
                Anchor::BOTTOM_RIGHT,
                Anchor::BOTTOM_RIGHT,
                [0.0, 0.0],
            )),
        )
        .unwrap();
    let margined = ui
        .add(Some(root), boxed(10.0, 10.0).with_margin(UiEdges::all(3.0)))
        .unwrap();
    ui.layout(None);
    assert_eq!(ui.rect(root), Some(UiRect::new(10.0, 20.0, 100.0, 50.0)));
    // Anchored to the bottom-right of the padded area.
    assert_eq!(ui.rect(corner), Some(UiRect::new(95.0, 55.0, 10.0, 10.0)));
    assert_eq!(ui.rect(margined), Some(UiRect::new(18.0, 28.0, 10.0, 10.0)));
}

#[test]
fn horizontal_and_vertical_layouts() {
    let mut ui = ui();
    let row = ui
        .add(
            None,
            UiNode::new()
                .with_layout(UiLayout::horizontal(2.0))
                .with_size(Length::Fixed(100.0), Length::Fixed(20.0)),
        )
        .unwrap();
    let a = ui.add(Some(row), boxed(10.0, 5.0)).unwrap();
    let b = ui.add(Some(row), boxed(10.0, 5.0)).unwrap();
    let column = ui
        .add(
            None,
            UiNode::new()
                .with_layout(UiLayout::vertical(1.0))
                .with_placement(Placement::absolute(0.0, 50.0)),
        )
        .unwrap();
    let c = ui.add(Some(column), boxed(10.0, 5.0)).unwrap();
    let d = ui.add(Some(column), boxed(10.0, 5.0)).unwrap();
    ui.layout(None);
    assert_eq!(ui.rect(a).unwrap().x, 0.0);
    assert_eq!(ui.rect(b).unwrap().x, 12.0);
    assert_eq!(ui.rect(d).unwrap().y - ui.rect(c).unwrap().y, 6.0);
    // The column sizes itself to its children.
    assert_eq!(ui.rect(column).unwrap().height, 11.0);
}

#[test]
fn fill_shares_leftover_space_by_weight() {
    let mut ui = ui();
    let row = ui
        .add(
            None,
            UiNode::new()
                .with_layout(UiLayout::horizontal(0.0))
                .with_size(Length::Fixed(100.0), Length::Fixed(10.0)),
        )
        .unwrap();
    let fixed = ui.add(Some(row), boxed(40.0, 10.0)).unwrap();
    let one = ui
        .add(
            Some(row),
            UiNode::new().with_size(Length::Fill(1.0), Length::Fixed(10.0)),
        )
        .unwrap();
    let two = ui
        .add(
            Some(row),
            UiNode::new().with_size(Length::Fill(2.0), Length::Fixed(10.0)),
        )
        .unwrap();
    ui.layout(None);
    assert_eq!(ui.rect(fixed).unwrap().width, 40.0);
    assert_eq!(ui.rect(one).unwrap().width, 20.0);
    assert_eq!(ui.rect(two).unwrap().width, 40.0);
}

#[test]
fn grid_layout_places_cells_in_rows() {
    let mut ui = ui();
    let grid = ui
        .add(None, UiNode::new().with_layout(UiLayout::grid(2, 1.0)))
        .unwrap();
    let cells: Vec<UiId> = (0..3)
        .map(|_| ui.add(Some(grid), boxed(10.0, 8.0)).unwrap())
        .collect();
    ui.layout(None);
    assert_eq!(ui.rect(cells[0]).unwrap().x, 0.0);
    assert_eq!(ui.rect(cells[1]).unwrap().x, 11.0);
    assert_eq!(ui.rect(cells[2]).unwrap().x, 0.0);
    assert_eq!(ui.rect(cells[2]).unwrap().y, 9.0);
    assert_eq!(ui.rect(grid).unwrap().width, 21.0);
}

#[test]
fn min_and_max_sizes_clamp() {
    let mut ui = ui();
    let big = ui
        .add(None, boxed(500.0, 10.0).with_max_size(80.0, 100.0))
        .unwrap();
    let small = ui
        .add(None, boxed(5.0, 10.0).with_min_size(20.0, 0.0))
        .unwrap();
    ui.layout(None);
    assert_eq!(ui.rect(big).unwrap().width, 80.0);
    assert_eq!(ui.rect(small).unwrap().width, 20.0);
}

#[test]
fn stretch_and_percent_follow_the_parent() {
    let mut ui = ui();
    let fill = ui
        .add(None, UiNode::new().with_placement(Placement::fill()))
        .unwrap();
    let half = ui
        .add(
            Some(fill),
            UiNode::new().with_size(Length::Percent(0.5), Length::Percent(0.5)),
        )
        .unwrap();
    ui.layout(None);
    assert_eq!(ui.rect(fill), Some(UiRect::new(0.0, 0.0, 200.0, 100.0)));
    assert_eq!(ui.rect(half).unwrap().width, 100.0);
    assert_eq!(ui.rect(half).unwrap().height, 50.0);
}

#[test]
fn reference_scaling_fits_the_screen() {
    let mut ui = ui();
    ui.set_scaling(UiScaling::Reference {
        size: [100.0, 100.0],
    });
    assert_eq!(ui.scale(), 1.0);
    ui.set_screen([400, 300]);
    assert_eq!(ui.scale(), 3.0);
    assert_eq!(ui.canvas_size(), [400.0 / 3.0, 100.0]);
}

#[test]
fn hit_test_prefers_topmost_and_respects_clipping() {
    let mut ui = ui();
    let clip = ui
        .add(
            None,
            boxed(20.0, 20.0)
                .with_clip_children()
                .with_input(UiInputMode::Block),
        )
        .unwrap();
    let inside = ui
        .add(Some(clip), boxed(40.0, 40.0).with_input(UiInputMode::Block))
        .unwrap();
    let ghost = ui.add(None, boxed(100.0, 100.0)).unwrap();
    ui.layout(None);
    assert_eq!(ui.hit_test([10.0, 10.0]), Some(inside));
    // Outside the clip rectangle the oversized child is not hittable.
    assert_eq!(ui.hit_test([30.0, 30.0]), None);
    // `Ignore` nodes never get hit.
    assert_ne!(ui.hit_test([10.0, 10.0]), Some(ghost));
}

#[test]
fn hover_enter_and_leave() {
    let mut ui = ui();
    let node = ui
        .add(None, boxed(20.0, 20.0).with_input(UiInputMode::Block))
        .unwrap();
    let out = ui.update(&at(5.0, 5.0), None);
    assert_eq!(kinds(&out.events, node), vec![UiEventKind::PointerEnter]);
    assert!(out.pointer_consumed);
    assert!(ui.is_hovered(node));
    let out = ui.update(&at(50.0, 50.0), None);
    assert_eq!(kinds(&out.events, node), vec![UiEventKind::PointerLeave]);
    assert!(!out.pointer_consumed);
}

#[test]
fn click_double_click_and_right_click() {
    let mut ui = ui();
    let node = ui
        .add(None, boxed(20.0, 20.0).with_input(UiInputMode::Block))
        .unwrap();
    let first = click_at(&mut ui, 5.0, 5.0, MouseButton::Left, 0);
    assert!(kinds(&first, node).contains(&UiEventKind::Click(MouseButton::Left)));
    assert!(!kinds(&first, node).contains(&UiEventKind::DoubleClick(MouseButton::Left)));
    let second = click_at(&mut ui, 5.0, 5.0, MouseButton::Left, 200);
    assert!(kinds(&second, node).contains(&UiEventKind::DoubleClick(MouseButton::Left)));
    // Too slow: a plain click again.
    let slow = click_at(&mut ui, 5.0, 5.0, MouseButton::Left, 2000);
    assert!(!kinds(&slow, node).contains(&UiEventKind::DoubleClick(MouseButton::Left)));
    let right = click_at(&mut ui, 5.0, 5.0, MouseButton::Right, 2100);
    assert!(kinds(&right, node).contains(&UiEventKind::Click(MouseButton::Right)));
}

#[test]
fn release_elsewhere_is_not_a_click() {
    let mut ui = ui();
    let node = ui
        .add(None, boxed(20.0, 20.0).with_input(UiInputMode::Block))
        .unwrap();
    let mut down = at(5.0, 5.0);
    down.pressed = vec![MouseButton::Left];
    ui.update(&down, None);
    let mut up = at(100.0, 80.0);
    up.released = vec![MouseButton::Left];
    let out = ui.update(&up, None);
    assert!(!kinds(&out.events, node).contains(&UiEventKind::Click(MouseButton::Left)));
    // The press began on the UI, so that release is still UI-owned.
    assert!(out.pointer_consumed);
}

#[test]
fn propagation_modes() {
    let mut ui = ui();
    let outer = ui
        .add(None, boxed(50.0, 50.0).with_input(UiInputMode::Block))
        .unwrap();
    let bubbling = ui
        .add(
            Some(outer),
            boxed(40.0, 40.0).with_input(UiInputMode::Bubble),
        )
        .unwrap();
    let ignoring = ui.add(Some(bubbling), boxed(30.0, 30.0)).unwrap();
    let leaf = ui
        .add(
            Some(ignoring),
            boxed(20.0, 20.0).with_input(UiInputMode::Bubble),
        )
        .unwrap();
    // Leaf, then bubbling; the ignoring node is skipped; outer blocks.
    assert_eq!(ui.propagation_path(leaf), vec![leaf, bubbling, outer]);
    let blocker = ui
        .add(
            Some(outer),
            boxed(10.0, 10.0).with_input(UiInputMode::Block),
        )
        .unwrap();
    assert_eq!(ui.propagation_path(blocker), vec![blocker]);
}

#[test]
fn capture_receives_events_outside_the_node() {
    let mut ui = ui();
    let node = ui
        .add(
            None,
            boxed(20.0, 20.0)
                .with_input(UiInputMode::Block)
                .with_capture_on_press(),
        )
        .unwrap();
    let mut down = at(5.0, 5.0);
    down.pressed = vec![MouseButton::Left];
    ui.update(&down, None);
    assert_eq!(ui.captured(), Some(node));
    let out = ui.update(&at(120.0, 60.0), None);
    assert!(out.pointer_consumed);
    assert!(kinds(&out.events, node).iter().any(|kind| matches!(
        kind,
        UiEventKind::PointerMove { delta, .. } if *delta == [115.0, 55.0]
    )));
    let mut up = at(120.0, 60.0);
    up.released = vec![MouseButton::Left];
    ui.update(&up, None);
    assert_eq!(ui.captured(), None);
}

#[test]
fn focus_click_tab_and_keys() {
    let mut ui = ui();
    let a = ui
        .add(
            None,
            boxed(20.0, 20.0)
                .with_input(UiInputMode::Block)
                .with_focusable(),
        )
        .unwrap();
    let b = ui
        .add(
            None,
            boxed(20.0, 20.0)
                .with_placement(Placement::absolute(50.0, 0.0))
                .with_input(UiInputMode::Block)
                .with_focusable(),
        )
        .unwrap();
    let out = ui.update(
        &UiInput {
            keys_pressed: vec![KeyCode::Tab],
            ..UiInput::default()
        },
        None,
    );
    assert_eq!(ui.focused(), Some(a));
    assert!(out.keyboard_consumed);
    assert!(kinds(&out.events, a).contains(&UiEventKind::FocusGained));
    ui.update(
        &UiInput {
            keys_pressed: vec![KeyCode::Tab],
            ..UiInput::default()
        },
        None,
    );
    assert_eq!(ui.focused(), Some(b));
    let out = ui.update(
        &UiInput {
            keys_pressed: vec![KeyCode::Tab],
            shift: true,
            ..UiInput::default()
        },
        None,
    );
    assert_eq!(ui.focused(), Some(a));
    assert!(kinds(&out.events, b).contains(&UiEventKind::FocusLost));
    let out = ui.update(
        &UiInput {
            keys_pressed: vec![KeyCode::Enter, KeyCode::ArrowDown],
            ..UiInput::default()
        },
        None,
    );
    assert!(kinds(&out.events, a).contains(&UiEventKind::Click(MouseButton::Left)));
    assert!(kinds(&out.events, a).contains(&UiEventKind::KeyPressed(KeyCode::ArrowDown)));
    // Clicking the game world clears focus; so does Escape.
    click_at(&mut ui, 150.0, 90.0, MouseButton::Left, 0);
    assert_eq!(ui.focused(), None);
    click_at(&mut ui, 5.0, 5.0, MouseButton::Left, 10);
    assert_eq!(ui.focused(), Some(a));
    ui.update(
        &UiInput {
            keys_pressed: vec![KeyCode::Escape],
            ..UiInput::default()
        },
        None,
    );
    assert_eq!(ui.focused(), None);
}

#[test]
fn hiding_a_focused_node_drops_focus() {
    let mut ui = ui();
    let a = ui.add(None, boxed(20.0, 20.0).with_focusable()).unwrap();
    ui.set_focus(Some(a));
    ui.set_visible(a, false);
    let out = ui.update(&UiInput::default(), None);
    assert_eq!(ui.focused(), None);
    assert!(!out.keyboard_consumed);
}

#[test]
fn scaled_ui_hit_tests_in_logical_pixels() {
    let mut ui = ui();
    ui.set_scaling(UiScaling::Fixed(2.0));
    let node = ui
        .add(None, boxed(20.0, 20.0).with_input(UiInputMode::Block))
        .unwrap();
    ui.layout(None);
    // Pointer coordinates are in screen pixels; 30 px is 15 logical px.
    let out = ui.update(&at(30.0, 30.0), None);
    assert!(kinds(&out.events, node).contains(&UiEventKind::PointerEnter));
    let out = ui.update(&at(50.0, 50.0), None);
    assert!(!out.pointer_consumed);
}

#[test]
fn clip_sprite_crops_geometry_and_texture() {
    let texture = Texture::from_rgba8([10, 10], vec![255; 400]).unwrap();
    let mut sprite = Sprite::new(texture);
    sprite.origin = [0.0, 0.0];
    sprite.position = [0.0, 0.0];
    sprite.size = [10.0, 10.0];
    // Keep the right half and the top half (y up: y from 5 to 10).
    let clipped = clip_sprite(sprite.clone(), &UiRect::new(5.0, 5.0, 100.0, 100.0)).unwrap();
    assert_eq!(clipped.position, [5.0, 5.0]);
    assert_eq!(clipped.size, [5.0, 5.0]);
    assert_eq!(clipped.region.x, 5);
    assert_eq!(clipped.region.width, 5);
    assert_eq!(clipped.region.y, 0);
    assert_eq!(clipped.region.height, 5);
    assert!(clip_sprite(sprite.clone(), &UiRect::new(20.0, 20.0, 5.0, 5.0)).is_none());
    assert_eq!(
        clip_sprite(sprite.clone(), &UiRect::new(-5.0, -5.0, 50.0, 50.0)),
        Some(sprite)
    );
}

#[test]
fn rect_helpers() {
    let rect = UiRect::new(0.0, 0.0, 10.0, 10.0);
    assert!(rect.contains([5.0, 5.0]));
    assert!(!rect.contains([10.0, 5.0]));
    assert!(rect.intersect(&UiRect::new(20.0, 0.0, 5.0, 5.0)).is_empty());
}

// ----- Chapter 21: widgets -------------------------------------------------

use super::render::nine_slice_cells;
use super::textedit::TextField;
use crate::Fonts;

fn themed() -> (Ui, Fonts) {
    let mut fonts = Fonts::new();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/PressStart2P-Regular.ttf"
    );
    let font = fonts.load(path).unwrap();
    let mut ui = ui();
    let mut theme = Theme::new(font);
    theme.crisp_text = true;
    ui.set_theme(theme);
    (ui, fonts)
}

// Runs one update with the given input.
fn step(ui: &mut Ui, fonts: &Fonts, input: UiInput) -> UiOutput {
    ui.update(&input, Some(fonts))
}

fn middle(ui: &Ui, id: UiId) -> [f32; 2] {
    let rect = ui.rect(id).unwrap();
    [rect.x + rect.width / 2.0, rect.y + rect.height / 2.0]
}

// Presses and releases the left button over `id`; returns widget events.
fn tap(ui: &mut Ui, fonts: &Fonts, id: UiId) -> Vec<WidgetEvent> {
    let [x, y] = middle(ui, id);
    let mut events = Vec::new();
    let mut down = at(x, y);
    down.pressed = vec![MouseButton::Left];
    events.extend(step(ui, fonts, down).widget_events);
    let mut up = at(x, y);
    up.released = vec![MouseButton::Left];
    events.extend(step(ui, fonts, up).widget_events);
    events
}

fn key(ui: &mut Ui, fonts: &Fonts, key: KeyCode) -> UiOutput {
    step(
        ui,
        fonts,
        UiInput {
            keys_pressed: vec![key],
            ..UiInput::default()
        },
    )
}

fn column(ui: &mut Ui) -> UiId {
    ui.add_panel(None, UiLayout::vertical(4.0)).unwrap()
}

fn kinds_of(events: &[WidgetEvent], widget: UiId) -> Vec<WidgetEventKind> {
    events
        .iter()
        .filter(|event| event.widget == widget)
        .map(|event| event.kind.clone())
        .collect()
}

#[test]
fn widgets_need_a_theme() {
    let mut ui = ui();
    assert!(matches!(
        ui.add_button(None, "x"),
        Err(UiError::MissingTheme)
    ));
}

#[test]
fn text_field_edits_by_character_not_byte() {
    let mut field = TextField::default();
    assert!(field.insert("héllo", None));
    field.left();
    field.left();
    assert!(field.backspace());
    assert_eq!(field.text(), "hélo");
    assert!(field.delete());
    assert_eq!(field.text(), "héo");
    field.home();
    assert!(!field.backspace());
    field.end();
    assert_eq!(field.before_cursor(), "héo");
}

#[test]
fn text_field_filters_control_characters_and_limits_length() {
    let mut field = TextField::default();
    assert!(field.insert("a\nb\u{8}c", Some(2)));
    assert_eq!(field.text(), "ab");
    assert!(!field.insert("z", Some(2)));
    assert!(!field.insert("\n", None));
}

#[test]
fn nine_slice_keeps_corners_and_stretches_the_middle() {
    let texture = Texture::from_rgba8([8, 8], vec![255; 256]).unwrap();
    let skin = NineSlice::new(texture, [2.0, 2.0, 2.0, 2.0]);
    let cells = nine_slice_cells(&skin, UiRect::new(10.0, 20.0, 40.0, 30.0));
    assert_eq!(cells.len(), 9);
    // Top-left corner is 2x2; the center takes the rest.
    assert_eq!(cells[0].0, UiRect::new(10.0, 20.0, 2.0, 2.0));
    assert_eq!(cells[0].1.width, 2);
    assert_eq!(cells[4].0, UiRect::new(12.0, 22.0, 36.0, 26.0));
    assert_eq!(cells[4].1.width, 4);
    assert_eq!(cells[8].0, UiRect::new(48.0, 48.0, 2.0, 2.0));
    assert_eq!(cells[8].1.x, 6);
}

#[test]
fn nine_slice_shrinks_borders_in_a_small_rectangle() {
    let texture = Texture::from_rgba8([8, 8], vec![255; 256]).unwrap();
    let skin = NineSlice::new(texture, [3.0, 3.0, 3.0, 3.0]);
    let cells = nine_slice_cells(&skin, UiRect::new(0.0, 0.0, 4.0, 10.0));
    // No room for a middle column: 6 cells, borders squeezed to 2 each.
    assert_eq!(cells.len(), 6);
    assert_eq!(cells[0].0.width, 2.0);
    let width: f32 = cells.iter().take(2).map(|(rect, _)| rect.width).sum();
    assert_eq!(width, 4.0);
    // An image with no borders is just one stretched cell.
    let plain = NineSlice::stretched(Texture::from_rgba8([2, 2], vec![255; 16]).unwrap());
    assert_eq!(
        nine_slice_cells(&plain, UiRect::new(0.0, 0.0, 9.0, 9.0)).len(),
        1
    );
}

#[test]
fn themes_load_from_toml_with_derived_states_and_cached_textures() {
    let source = r#"
        font_size = 10.0
        [button.normal]
        background = [1.0, 0.0, 0.0, 1.0]
        [button.hover]
        background = [0.0, 1.0, 0.0, 1.0]
        [button.pressed.skin]
        texture = "skin.png"
        insets = [2.0, 2.0, 2.0, 2.0]
        [button.focused.skin]
        texture = "skin.png"
        insets = [1.0, 1.0, 1.0, 1.0]
    "#;
    let mut fonts = Fonts::new();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/PressStart2P-Regular.ttf"
    );
    let font = fonts.load(path).unwrap();
    let mut loads = 0;
    let theme = Theme::from_toml(source, font, &mut |_| {
        loads += 1;
        Ok(Texture::from_rgba8([4, 4], vec![255; 64]).unwrap())
    })
    .unwrap();
    assert_eq!(loads, 1);
    assert_eq!(theme.font_size, 10.0);
    assert_eq!(theme.button.normal.background, Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(theme.button.hover.background, Some([0.0, 1.0, 0.0, 1.0]));
    assert!(theme.button.pressed.skin.is_some());
    // Disabled is derived: the normal look at half opacity.
    assert_eq!(theme.button.disabled.background, Some([1.0, 0.0, 0.0, 0.5]));
    // Widgets the file does not mention keep the defaults.
    assert_eq!(theme.panel, Theme::new(font).panel);

    let bad = Theme::from_toml("colour = 1", font, &mut |_| unreachable!());
    assert!(matches!(bad, Err(UiError::Theme(_))));
}

#[test]
fn buttons_report_presses_and_follow_the_theme() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let button = ui.add_button(Some(panel), "Go").unwrap();
    step(&mut ui, &fonts, UiInput::default());
    let normal = ui.node(button).unwrap().background;

    let [x, y] = middle(&ui, button);
    step(&mut ui, &fonts, at(x, y));
    let hover = ui.node(button).unwrap().background;
    assert_ne!(normal, hover);

    let events = tap(&mut ui, &fonts, button);
    assert_eq!(kinds_of(&events, button), vec![WidgetEventKind::Pressed]);
}

#[test]
fn disabled_widgets_ignore_input_and_focus() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let button = ui.add_button(Some(panel), "Go").unwrap();
    let other = ui.add_button(Some(panel), "Other").unwrap();
    ui.set_enabled(button, false);
    step(&mut ui, &fonts, UiInput::default());
    assert!(tap(&mut ui, &fonts, button).is_empty());
    assert_eq!(ui.focused(), None);
    key(&mut ui, &fonts, KeyCode::Tab);
    assert_eq!(ui.focused(), Some(other));
    assert_eq!(
        ui.node(button).unwrap().background,
        ui.theme().unwrap().button.disabled.background
    );
}

#[test]
fn checkboxes_toggle_by_click_and_keyboard() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let check = ui.add_checkbox(Some(panel), "Sound", false).unwrap();
    step(&mut ui, &fonts, UiInput::default());
    let events = tap(&mut ui, &fonts, check);
    assert_eq!(
        kinds_of(&events, check),
        vec![WidgetEventKind::Toggled(true)]
    );
    assert_eq!(ui.checked(check), Some(true));
    // Clicking focused it; Space toggles back.
    let out = key(&mut ui, &fonts, KeyCode::Space);
    assert_eq!(
        kinds_of(&out.widget_events, check),
        vec![WidgetEventKind::Toggled(false)]
    );
    assert!(ui.set_checked(panel, true).is_err());
}

#[test]
fn sliders_follow_the_pointer_and_keys() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let slider = ui
        .add_slider(Some(panel), [0.0, 10.0], 1.0, 0.0, 100.0)
        .unwrap();
    step(&mut ui, &fonts, UiInput::default());
    let rect = ui.rect(slider).unwrap();
    let y = rect.y + rect.height / 2.0;

    let mut down = at(rect.x + rect.width * 0.5, y);
    down.pressed = vec![MouseButton::Left];
    let out = step(&mut ui, &fonts, down);
    assert_eq!(ui.slider_value(slider), Some(5.0));
    assert_eq!(
        kinds_of(&out.widget_events, slider),
        vec![WidgetEventKind::ValueChanged(5.0)]
    );
    // Dragging past the end clamps, even outside the slider.
    step(&mut ui, &fonts, at(rect.right() + 50.0, y + 30.0));
    assert_eq!(ui.slider_value(slider), Some(10.0));
    let mut up = at(rect.right() + 50.0, y + 30.0);
    up.released = vec![MouseButton::Left];
    step(&mut ui, &fonts, up);

    key(&mut ui, &fonts, KeyCode::ArrowLeft);
    assert_eq!(ui.slider_value(slider), Some(9.0));
    // The fill and handle track the value.
    let fill = ui.children(slider)[0];
    assert!((ui.rect(fill).unwrap().width - 88.0).abs() < 1.5);
}

#[test]
fn progress_bars_clamp() {
    let (mut ui, fonts) = themed();
    let bar = ui.add_progress_bar(None, 0.5, 100.0).unwrap();
    step(&mut ui, &fonts, UiInput::default());
    let fill = ui.children(bar)[0];
    assert!((ui.rect(fill).unwrap().width - 49.0).abs() < 1.5);
    ui.set_progress(bar, 3.0).unwrap();
    assert_eq!(ui.progress(bar), Some(1.0));
}

#[test]
fn text_inputs_type_edit_and_submit() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let input = ui
        .add_text_input(Some(panel), "name", 120.0, Some(8))
        .unwrap();
    step(&mut ui, &fonts, UiInput::default());
    tap(&mut ui, &fonts, input);
    assert_eq!(ui.focused(), Some(input));

    let out = step(
        &mut ui,
        &fonts,
        UiInput {
            text: "héy".to_owned(),
            ..UiInput::default()
        },
    );
    assert_eq!(
        kinds_of(&out.widget_events, input),
        vec![WidgetEventKind::TextChanged("héy".to_owned())]
    );
    key(&mut ui, &fonts, KeyCode::Backspace);
    assert_eq!(ui.text_value(input), Some("hé"));
    // Space and Enter go to the field instead of clicking it.
    let out = key(&mut ui, &fonts, KeyCode::Enter);
    assert_eq!(
        kinds_of(&out.widget_events, input),
        vec![WidgetEventKind::TextSubmitted("hé".to_owned())]
    );
    // The caret sits after the text and the keyboard is reserved for the UI.
    assert!(out.keyboard_consumed);
    let caret = ui.children(input)[1];
    assert!(ui.rect(caret).unwrap().x > ui.rect(input).unwrap().x);
    // The limit also applies to API writes.
    ui.set_text_value(input, "123456789").unwrap();
    assert_eq!(ui.text_value(input), Some("12345678"));
}

#[test]
fn scroll_views_scroll_with_the_wheel_and_clamp() {
    let (mut ui, fonts) = themed();
    let view = ui.add_scroll_view(None, [100.0, 40.0]).unwrap();
    for index in 0..6 {
        ui.add_label(Some(view.content), &format!("Row {index}"))
            .unwrap();
    }
    step(&mut ui, &fonts, UiInput::default());
    let [x, y] = middle(&ui, view.root);
    let wheel = |scroll: f32| UiInput {
        pointer: Some([x, y]),
        scroll,
        ..UiInput::default()
    };
    step(&mut ui, &fonts, wheel(-1.0));
    assert_eq!(ui.scroll_offset(view.root), Some(20.0));
    step(&mut ui, &fonts, wheel(-100.0));
    let max = ui.scroll_offset(view.root).unwrap();
    step(&mut ui, &fonts, wheel(-1.0));
    assert_eq!(ui.scroll_offset(view.root), Some(max));
    step(&mut ui, &fonts, wheel(100.0));
    assert_eq!(ui.scroll_offset(view.root), Some(0.0));
    // The scrollbar shows because the content overflows.
    assert!(ui.is_visible(ui.children(view.root)[1]));
}

#[test]
fn tabs_show_one_page_at_a_time() {
    let (mut ui, fonts) = themed();
    let tabs = ui.add_tabs(None, &["One", "Two"], [100.0, 40.0]).unwrap();
    step(&mut ui, &fonts, UiInput::default());
    assert!(ui.is_visible(tabs.pages[0]));
    assert!(!ui.is_visible(tabs.pages[1]));
    let bar = ui.children(tabs.root)[0];
    let second = ui.children(bar)[1];
    let events = tap(&mut ui, &fonts, second);
    assert_eq!(
        kinds_of(&events, tabs.root),
        vec![WidgetEventKind::TabSelected(1)]
    );
    assert!(!ui.is_visible(tabs.pages[0]));
    assert!(ui.is_visible(tabs.pages[1]));
    // Left on the focused tab button goes back.
    key(&mut ui, &fonts, KeyCode::ArrowLeft);
    assert_eq!(ui.selected_tab(tabs.root), Some(0));
}

#[test]
fn dropdowns_open_select_and_close_on_outside_click() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let menu = ui
        .add_dropdown(Some(panel), &["Low", "High"], 0, 80.0)
        .unwrap();
    step(&mut ui, &fonts, UiInput::default());
    tap(&mut ui, &fonts, menu);
    let list = ui.roots()[1];
    assert!(ui.is_visible(list));
    // Opening focuses the selected item.
    assert_eq!(ui.focused(), Some(ui.children(list)[0]));
    let second = ui.children(list)[1];
    let events = tap(&mut ui, &fonts, second);
    assert_eq!(
        kinds_of(&events, menu),
        vec![WidgetEventKind::OptionSelected(1)]
    );
    assert!(!ui.is_visible(list));
    assert_eq!(ui.focused(), Some(menu));

    // Open again, then click elsewhere.
    tap(&mut ui, &fonts, menu);
    assert!(ui.is_visible(list));
    let mut away = at(190.0, 90.0);
    away.pressed = vec![MouseButton::Left];
    step(&mut ui, &fonts, away);
    assert!(!ui.is_visible(list));
    // Removing the header removes its list too.
    ui.remove(menu);
    assert!(!ui.contains(list));
}

#[test]
fn dialogs_are_modal_and_close_with_escape_or_a_button() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let behind = ui.add_button(Some(panel), "Behind").unwrap();
    let dialog = ui
        .add_dialog("Quit?", "Really quit?", &["Yes", "No"])
        .unwrap();
    step(&mut ui, &fonts, UiInput::default());
    let behind_center = middle(&ui, behind);

    ui.open_dialog(dialog.root);
    let out = step(&mut ui, &fonts, UiInput::default());
    assert!(out.keyboard_consumed);
    let first = ui.focused().unwrap();
    assert!(ui.is_within(first, dialog.root));
    // The overlay swallows clicks meant for the UI behind it.
    let mut down = at(behind_center[0], behind_center[1]);
    down.pressed = vec![MouseButton::Left];
    let mut up = at(behind_center[0], behind_center[1]);
    up.released = vec![MouseButton::Left];
    let mut events = step(&mut ui, &fonts, down).widget_events;
    events.extend(step(&mut ui, &fonts, up).widget_events);
    assert!(kinds_of(&events, behind).is_empty());
    // Tab stays inside the dialog.
    for _ in 0..5 {
        key(&mut ui, &fonts, KeyCode::Tab);
        assert!(ui.is_within(ui.focused().unwrap(), dialog.root));
    }

    let out = key(&mut ui, &fonts, KeyCode::Escape);
    assert_eq!(
        kinds_of(&out.widget_events, dialog.root),
        vec![WidgetEventKind::DialogClosed(None)]
    );
    assert!(!ui.is_dialog_open(dialog.root));
    assert!(!step(&mut ui, &fonts, UiInput::default()).keyboard_consumed);

    ui.open_dialog(dialog.root);
    step(&mut ui, &fonts, UiInput::default());
    let buttons: Vec<UiId> = {
        let row = ui.children(dialog.panel)[2];
        ui.children(row).to_vec()
    };
    let events = tap(&mut ui, &fonts, buttons[1]);
    assert_eq!(
        kinds_of(&events, dialog.root),
        vec![WidgetEventKind::DialogClosed(Some(1))]
    );
}

#[test]
fn tooltips_appear_after_a_delay_and_a_press_dismisses_them() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let button = ui.add_button(Some(panel), "Hover me").unwrap();
    ui.set_tooltip(button, Some("Helpful"));
    step(&mut ui, &fonts, UiInput::default());
    let [x, y] = middle(&ui, button);
    let hover = |ms: u64| UiInput {
        elapsed: Duration::from_millis(ms),
        ..at(x, y)
    };
    let shown = |ui: &Ui| {
        ui.roots()
            .iter()
            .any(|id| ui.node(*id).is_some_and(|n| n.z == 2500 && n.visible))
    };
    step(&mut ui, &fonts, hover(0));
    assert!(!shown(&ui));
    step(&mut ui, &fonts, hover(600));
    assert!(shown(&ui));
    let mut press = hover(700);
    press.pressed = vec![MouseButton::Left];
    step(&mut ui, &fonts, press);
    assert!(!shown(&ui));
}

#[test]
fn dragging_drops_on_accepting_targets_only() {
    let (mut ui, fonts) = themed();
    let item = ui
        .add(None, boxed(20.0, 20.0).with_background([1.0; 4]))
        .unwrap();
    let slot = ui
        .add(
            None,
            boxed(20.0, 20.0).with_placement(Placement::absolute(100.0, 0.0)),
        )
        .unwrap();
    let wrong = ui
        .add(
            None,
            boxed(20.0, 20.0).with_placement(Placement::absolute(100.0, 40.0)),
        )
        .unwrap();
    ui.make_draggable(item, 7, 99).unwrap();
    ui.make_drop_target(slot, &[7]).unwrap();
    ui.make_drop_target(wrong, &[1]).unwrap();
    step(&mut ui, &fonts, UiInput::default());

    let drag_to = |ui: &mut Ui, target: UiId| {
        let mut down = at(10.0, 10.0);
        down.pressed = vec![MouseButton::Left];
        let mut events = step(ui, &fonts, down).widget_events;
        // Moving past the threshold starts the drag.
        let [x, y] = middle(ui, target);
        events.extend(step(ui, &fonts, at(x, y)).widget_events);
        assert_eq!(ui.dragging(), Some(item));
        let hovered = ui.drop_hover();
        let mut up = at(x, y);
        up.released = vec![MouseButton::Left];
        events.extend(step(ui, &fonts, up).widget_events);
        assert_eq!(ui.dragging(), None);
        (events, hovered)
    };

    let (events, hovered) = drag_to(&mut ui, slot);
    assert_eq!(hovered, Some(slot));
    assert_eq!(kinds_of(&events, item), vec![WidgetEventKind::DragStarted]);
    assert_eq!(
        kinds_of(&events, slot),
        vec![WidgetEventKind::Dropped {
            source: item,
            kind: 7,
            data: 99
        }]
    );

    let (events, hovered) = drag_to(&mut ui, wrong);
    assert_eq!(hovered, None);
    assert!(
        kinds_of(&events, item).contains(&WidgetEventKind::DropRejected {
            target: Some(wrong),
            kind: 7,
            data: 99
        })
    );
    // The preview is gone.
    assert_eq!(ui.roots().len(), 3);
}

#[test]
fn escape_cancels_a_drag_and_a_short_press_is_a_click() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let button = ui.add_button(Some(panel), "Drag").unwrap();
    ui.make_draggable(button, 1, 0).unwrap();
    step(&mut ui, &fonts, UiInput::default());
    // Without moving, the draggable button still clicks.
    let events = tap(&mut ui, &fonts, button);
    assert_eq!(kinds_of(&events, button), vec![WidgetEventKind::Pressed]);

    let [x, y] = middle(&ui, button);
    let mut down = at(x, y);
    down.pressed = vec![MouseButton::Left];
    step(&mut ui, &fonts, down);
    step(&mut ui, &fonts, at(x + 30.0, y + 30.0));
    assert_eq!(ui.dragging(), Some(button));
    let out = key(&mut ui, &fonts, KeyCode::Escape);
    assert_eq!(
        kinds_of(&out.widget_events, button),
        vec![WidgetEventKind::DragCancelled]
    );
    // Releasing afterwards is not a click.
    let mut up = at(x, y);
    up.released = vec![MouseButton::Left];
    assert!(step(&mut ui, &fonts, up).widget_events.is_empty());
}

#[test]
fn arrow_keys_and_the_dpad_move_focus_spatially() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let top = ui.add_button(Some(panel), "Top").unwrap();
    let bottom = ui.add_button(Some(panel), "Bottom").unwrap();
    step(&mut ui, &fonts, UiInput::default());

    // Keyboard arrows belong to the game until something has focus.
    key(&mut ui, &fonts, KeyCode::ArrowDown);
    assert_eq!(ui.focused(), None);
    // A D-pad press focuses the first focusable node, then moves.
    step(
        &mut ui,
        &fonts,
        UiInput {
            nav: vec![UiNav::Down],
            ..UiInput::default()
        },
    );
    assert_eq!(ui.focused(), Some(top));
    key(&mut ui, &fonts, KeyCode::ArrowDown);
    assert_eq!(ui.focused(), Some(bottom));
    // Nothing further down; focus stays.
    key(&mut ui, &fonts, KeyCode::ArrowDown);
    assert_eq!(ui.focused(), Some(bottom));
    key(&mut ui, &fonts, KeyCode::ArrowUp);
    assert_eq!(ui.focused(), Some(top));
    // Confirm activates.
    let out = step(
        &mut ui,
        &fonts,
        UiInput {
            nav: vec![UiNav::Confirm],
            ..UiInput::default()
        },
    );
    assert_eq!(
        kinds_of(&out.widget_events, top),
        vec![WidgetEventKind::Pressed]
    );
}

#[test]
fn sliders_keep_arrow_keys_for_themselves() {
    let (mut ui, fonts) = themed();
    let panel = column(&mut ui);
    let slider = ui
        .add_slider(Some(panel), [0.0, 1.0], 0.0, 0.5, 80.0)
        .unwrap();
    let button = ui.add_button(Some(panel), "Next").unwrap();
    step(&mut ui, &fonts, UiInput::default());
    ui.set_focus(Some(slider));
    key(&mut ui, &fonts, KeyCode::ArrowRight);
    assert_eq!(ui.focused(), Some(slider));
    assert!(ui.slider_value(slider).unwrap() > 0.5);
    key(&mut ui, &fonts, KeyCode::ArrowDown);
    assert_eq!(ui.focused(), Some(button));
}

#[test]
fn plain_modal_roots_report_cancel_and_stop_when_unset() {
    let (mut ui, fonts) = themed();
    let root = ui
        .add(
            None,
            UiNode::new()
                .with_placement(Placement::fill())
                .with_input(UiInputMode::Block),
        )
        .unwrap();
    ui.add_button(Some(root), "OK").unwrap();
    ui.set_modal(root, true);
    step(&mut ui, &fonts, UiInput::default());
    let out = key(&mut ui, &fonts, KeyCode::Escape);
    assert_eq!(
        kinds_of(&out.widget_events, root),
        vec![WidgetEventKind::Cancelled]
    );
    assert!(out.keyboard_consumed);

    ui.set_modal(root, false);
    let out = key(&mut ui, &fonts, KeyCode::Escape);
    assert!(kinds_of(&out.widget_events, root).is_empty());
}

#[test]
fn keyboard_capture_hides_keys_from_the_ui() {
    let (mut ui, fonts) = themed();
    let button = ui.add_button(None, "OK").unwrap();
    step(&mut ui, &fonts, UiInput::default());
    ui.set_focus(Some(button));
    ui.set_keyboard_capture(true);
    let out = key(&mut ui, &fonts, KeyCode::Enter);
    assert!(out.widget_events.is_empty());
    assert!(out.keyboard_consumed);
    ui.set_keyboard_capture(false);
    let out = key(&mut ui, &fonts, KeyCode::Enter);
    assert_eq!(
        kinds_of(&out.widget_events, button),
        vec![WidgetEventKind::Pressed]
    );
}

#[test]
fn opacity_multiplies_down_the_tree() {
    let (mut ui, _fonts) = themed();
    let parent = ui.add(None, boxed(50.0, 50.0).with_opacity(0.5)).unwrap();
    let child = ui
        .add(Some(parent), boxed(10.0, 10.0).with_opacity(0.5))
        .unwrap();
    assert_eq!(ui.effective_opacity(child), 0.25);
    assert_eq!(ui.effective_opacity(parent), 0.5);
}
