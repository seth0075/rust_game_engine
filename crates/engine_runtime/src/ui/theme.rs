//! Skins, per-state styles and reusable themes for widgets.
//!
//! A [`Theme`] answers "what does a button look like when hovered?" for every
//! widget kind. Widgets do not store their own colors; they name a
//! [`StyleRole`], and the UI looks the role up in the current theme each
//! frame. Swapping the theme with [`Ui::set_theme`](crate::Ui::set_theme)
//! restyles everything.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use super::UiError;
use crate::{FontId, TextStyle, Texture, TextureRegion};

/// A texture stretched over a rectangle without distorting its corners and
/// edges ("nine-slice" or "nine-patch").
///
/// The `insets` cut the image into a 3x3 grid. Corners keep their size, the
/// edges stretch along one axis, and the center stretches along both. That
/// lets one small bordered image skin buttons of any size.
#[derive(Debug, Clone, PartialEq)]
pub struct NineSlice {
    /// Source texture.
    pub texture: Texture,
    /// The part of the texture to use; `None` is all of it.
    pub region: Option<TextureRegion>,
    /// Border thickness in texels: `[left, top, right, bottom]`.
    pub insets: [f32; 4],
    /// UI pixels per texel for the borders. 1 draws borders at their natural
    /// size; 2 doubles them for chunky pixel art.
    pub scale: f32,
    /// RGBA multiplier.
    pub tint: [f32; 4],
}

impl NineSlice {
    /// A skin using the whole texture with natural-size borders.
    pub fn new(texture: Texture, insets: [f32; 4]) -> Self {
        Self {
            texture,
            region: None,
            insets,
            scale: 1.0,
            tint: [1.0; 4],
        }
    }

    /// A plain stretched image: a nine-slice with no borders. Handy for
    /// "hover" and "pressed" button textures.
    pub fn stretched(texture: Texture) -> Self {
        Self::new(texture, [0.0; 4])
    }

    /// Sets the UI pixels per border texel.
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}

/// How a widget looks in one interaction state. Every field is optional:
/// `None` draws nothing (or the theme's default text color).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct StateStyle {
    /// Solid RGBA fill.
    pub background: Option<[f32; 4]>,
    /// Border thickness (UI pixels) and RGBA color.
    pub border: Option<(f32, [f32; 4])>,
    /// A textured skin, drawn over the fill.
    pub skin: Option<NineSlice>,
    /// Text color for text the widget shows itself.
    pub text_color: Option<[f32; 4]>,
}

impl StateStyle {
    /// A flat fill with a 1 pixel border.
    pub fn flat(background: [f32; 4], border: [f32; 4]) -> Self {
        Self {
            background: Some(background),
            border: Some((1.0, border)),
            ..Self::default()
        }
    }

    /// Sets the fill.
    pub fn with_background(mut self, color: [f32; 4]) -> Self {
        self.background = Some(color);
        self
    }

    /// Sets the border.
    pub fn with_border(mut self, width: f32, color: [f32; 4]) -> Self {
        self.border = Some((width, color));
        self
    }

    /// Sets the skin.
    pub fn with_skin(mut self, skin: NineSlice) -> Self {
        self.skin = Some(skin);
        self
    }

    /// Sets the text color.
    pub fn with_text_color(mut self, color: [f32; 4]) -> Self {
        self.text_color = Some(color);
        self
    }

    /// A washed-out copy for disabled widgets: half the opacity, with the
    /// given text color.
    pub fn dimmed(&self, text_color: [f32; 4]) -> Self {
        let fade = |color: [f32; 4]| [color[0], color[1], color[2], color[3] * 0.5];
        let mut style = self.clone();
        style.background = style.background.map(fade);
        style.border = style.border.map(|(width, color)| (width, fade(color)));
        if let Some(skin) = &mut style.skin {
            skin.tint = fade(skin.tint);
        }
        style.text_color = Some(text_color);
        style
    }
}

/// The interaction state a widget is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetState {
    /// Idle.
    Normal,
    /// The pointer is over it (or a draggable item that it accepts is).
    Hovered,
    /// A mouse button is held down on it.
    Pressed,
    /// It has keyboard focus.
    Focused,
    /// It, or an ancestor, is disabled.
    Disabled,
}

/// A [`StateStyle`] for each [`WidgetState`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WidgetStyle {
    /// Idle look.
    pub normal: StateStyle,
    /// Pointer-over look.
    pub hover: StateStyle,
    /// Mouse-down look.
    pub pressed: StateStyle,
    /// Keyboard-focus look.
    pub focused: StateStyle,
    /// Disabled look.
    pub disabled: StateStyle,
}

impl WidgetStyle {
    /// The same look in every state.
    pub fn uniform(style: StateStyle) -> Self {
        Self {
            normal: style.clone(),
            hover: style.clone(),
            pressed: style.clone(),
            focused: style.clone(),
            disabled: style,
        }
    }

    /// The style for `state`.
    pub fn state(&self, state: WidgetState) -> &StateStyle {
        match state {
            WidgetState::Normal => &self.normal,
            WidgetState::Hovered => &self.hover,
            WidgetState::Pressed => &self.pressed,
            WidgetState::Focused => &self.focused,
            WidgetState::Disabled => &self.disabled,
        }
    }
}

/// Which part of the theme a node takes its look from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StyleRole {
    /// Containers, windows and dialogs.
    Panel,
    /// Buttons and menu items.
    Button,
    /// Text boxes, dropdown headers and checkbox boxes.
    Field,
    /// The groove behind sliders, progress bars and scrollbars.
    Track,
    /// The filled part of progress bars and sliders, and check marks.
    Fill,
    /// Slider handles and scrollbar thumbs.
    Thumb,
    /// The selected tab's button.
    TabSelected,
    /// Tooltip bubbles.
    Tooltip,
    /// Plain text: only the text color is themed.
    Label,
}

/// Fonts, colors and widget styles shared by a whole UI.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Font for widget text.
    pub font: FontId,
    /// Text size in UI pixels.
    pub font_size: f32,
    /// Use hard-edged glyphs (for pixel-art fonts).
    pub crisp_text: bool,
    /// Default text color.
    pub text_color: [f32; 4],
    /// Text color of disabled widgets and placeholders.
    pub disabled_text_color: [f32; 4],
    /// Space inside widgets, in UI pixels.
    pub padding: f32,
    /// Space between widgets in containers.
    pub spacing: f32,
    /// The dim layer behind modal dialogs.
    pub overlay: [f32; 4],
    /// Containers.
    pub panel: WidgetStyle,
    /// Buttons.
    pub button: WidgetStyle,
    /// Text boxes and dropdown headers.
    pub field: WidgetStyle,
    /// Slider, progress and scrollbar grooves.
    pub track: WidgetStyle,
    /// Progress fill and check marks.
    pub fill: WidgetStyle,
    /// Slider handles and scrollbar thumbs.
    pub thumb: WidgetStyle,
    /// The selected tab button.
    pub tab_selected: WidgetStyle,
    /// Tooltip bubbles.
    pub tooltip: WidgetStyle,
    /// Labels.
    pub label: WidgetStyle,
}

impl Theme {
    /// A dark, flat theme using `font`.
    pub fn new(font: FontId) -> Self {
        let text_color = [0.93, 0.94, 0.97, 1.0];
        let disabled_text_color = [0.5, 0.52, 0.58, 1.0];
        let edge = [0.45, 0.5, 0.66, 1.0];
        let accent = [0.5, 0.72, 1.0, 1.0];

        let button_normal = StateStyle::flat([0.2, 0.25, 0.4, 1.0], edge);
        let button = WidgetStyle {
            hover: StateStyle::flat([0.29, 0.37, 0.58, 1.0], accent),
            pressed: StateStyle::flat([0.13, 0.17, 0.29, 1.0], accent),
            focused: StateStyle::flat([0.2, 0.25, 0.4, 1.0], [1.0; 4]),
            disabled: button_normal.dimmed(disabled_text_color),
            normal: button_normal,
        };
        let field_normal = StateStyle::flat([0.04, 0.05, 0.09, 1.0], edge);
        let field = WidgetStyle {
            hover: StateStyle::flat([0.06, 0.08, 0.14, 1.0], accent),
            pressed: field_normal.clone(),
            focused: StateStyle::flat([0.06, 0.08, 0.14, 1.0], accent),
            disabled: field_normal.dimmed(disabled_text_color),
            normal: field_normal,
        };
        let thumb_normal = StateStyle::flat([0.55, 0.65, 0.9, 1.0], [1.0; 4]);
        let thumb = WidgetStyle {
            hover: StateStyle::flat([0.7, 0.8, 1.0, 1.0], [1.0; 4]),
            pressed: StateStyle::flat([0.4, 0.5, 0.8, 1.0], [1.0; 4]),
            focused: StateStyle::flat([0.7, 0.8, 1.0, 1.0], [1.0; 4]),
            disabled: thumb_normal.dimmed(disabled_text_color),
            normal: thumb_normal,
        };
        let selected = StateStyle::flat([0.35, 0.6, 0.95, 1.0], [1.0; 4]);
        let track = StateStyle::flat([0.04, 0.05, 0.09, 1.0], edge);
        let fill = StateStyle::default().with_background([0.35, 0.6, 0.95, 1.0]);
        let label = WidgetStyle {
            disabled: StateStyle::default().with_text_color(disabled_text_color),
            ..WidgetStyle::default()
        };
        Self {
            font,
            font_size: 8.0,
            crisp_text: false,
            text_color,
            disabled_text_color,
            padding: 4.0,
            spacing: 4.0,
            overlay: [0.0, 0.0, 0.0, 0.6],
            panel: WidgetStyle::uniform(StateStyle::flat([0.08, 0.09, 0.15, 0.94], edge)),
            button,
            field,
            track: WidgetStyle::uniform(track.clone()),
            fill: WidgetStyle::uniform(fill.clone()),
            thumb,
            tab_selected: WidgetStyle::uniform(selected),
            tooltip: WidgetStyle::uniform(StateStyle::flat([0.02, 0.02, 0.05, 0.96], edge)),
            label,
        }
    }

    /// The text style widgets use for their own text.
    pub fn text_style(&self) -> TextStyle {
        let style = TextStyle::new(self.font, self.font_size).with_color(self.text_color);
        if self.crisp_text {
            style.crisp()
        } else {
            style
        }
    }

    /// The widget style a role maps to.
    pub fn style(&self, role: StyleRole) -> &WidgetStyle {
        match role {
            StyleRole::Panel => &self.panel,
            StyleRole::Button => &self.button,
            StyleRole::Field => &self.field,
            StyleRole::Track => &self.track,
            StyleRole::Fill => &self.fill,
            StyleRole::Thumb => &self.thumb,
            StyleRole::TabSelected => &self.tab_selected,
            StyleRole::Tooltip => &self.tooltip,
            StyleRole::Label => &self.label,
        }
    }

    /// Reads a theme from TOML text. Anything the file leaves out keeps the
    /// [`Theme::new`] default. See the README for the file format.
    ///
    /// `load_texture` turns a texture path from the file into a texture; each
    /// path is loaded once.
    pub fn from_toml(
        source: &str,
        font: FontId,
        load_texture: &mut dyn FnMut(&str) -> Result<Texture, UiError>,
    ) -> Result<Self, UiError> {
        let file: ThemeFile =
            toml::from_str(source).map_err(|error| UiError::Theme(error.to_string()))?;
        let mut loader = TextureLoader {
            load: load_texture,
            cache: HashMap::new(),
        };
        let mut theme = Self::new(font);
        file.apply(&mut theme, &mut loader)?;
        Ok(theme)
    }

    /// Reads a theme from a TOML file.
    pub fn load(
        path: impl AsRef<Path>,
        font: FontId,
        load_texture: &mut dyn FnMut(&str) -> Result<Texture, UiError>,
    ) -> Result<Self, UiError> {
        let path = path.as_ref();
        let source = std::fs::read_to_string(path)
            .map_err(|error| UiError::Theme(format!("{}: {error}", path.display())))?;
        Self::from_toml(&source, font, load_texture)
            .map_err(|error| UiError::Theme(format!("{}: {error}", path.display())))
    }
}

struct TextureLoader<'a> {
    load: &'a mut dyn FnMut(&str) -> Result<Texture, UiError>,
    cache: HashMap<String, Texture>,
}

impl TextureLoader<'_> {
    fn get(&mut self, path: &str) -> Result<Texture, UiError> {
        if let Some(texture) = self.cache.get(path) {
            return Ok(texture.clone());
        }
        let texture = (self.load)(path)?;
        self.cache.insert(path.to_owned(), texture.clone());
        Ok(texture)
    }
}

// The file format. Unknown keys are rejected so typos are noticed.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ThemeFile {
    font_size: Option<f32>,
    crisp_text: Option<bool>,
    text_color: Option<[f32; 4]>,
    disabled_text_color: Option<[f32; 4]>,
    padding: Option<f32>,
    spacing: Option<f32>,
    overlay: Option<[f32; 4]>,
    panel: Option<WidgetFile>,
    button: Option<WidgetFile>,
    field: Option<WidgetFile>,
    track: Option<WidgetFile>,
    fill: Option<WidgetFile>,
    thumb: Option<WidgetFile>,
    tab_selected: Option<WidgetFile>,
    tooltip: Option<WidgetFile>,
    label: Option<WidgetFile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WidgetFile {
    normal: Option<StateFile>,
    hover: Option<StateFile>,
    pressed: Option<StateFile>,
    focused: Option<StateFile>,
    disabled: Option<StateFile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFile {
    background: Option<[f32; 4]>,
    border_width: Option<f32>,
    border_color: Option<[f32; 4]>,
    text_color: Option<[f32; 4]>,
    skin: Option<SkinFile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkinFile {
    texture: String,
    insets: [f32; 4],
    // [x, y, width, height] in texels.
    region: Option<[u32; 4]>,
    scale: Option<f32>,
    tint: Option<[f32; 4]>,
}

impl SkinFile {
    fn build(self, loader: &mut TextureLoader) -> Result<NineSlice, UiError> {
        if self
            .insets
            .iter()
            .any(|inset| !inset.is_finite() || *inset < 0.0)
        {
            return Err(UiError::Theme(format!(
                "skin {}: insets must be finite and not negative",
                self.texture
            )));
        }
        Ok(NineSlice {
            texture: loader.get(&self.texture)?,
            region: self.region.map(|[x, y, width, height]| TextureRegion {
                x,
                y,
                width,
                height,
            }),
            insets: self.insets,
            scale: self.scale.unwrap_or(1.0),
            tint: self.tint.unwrap_or([1.0; 4]),
        })
    }
}

impl StateFile {
    fn build(self, loader: &mut TextureLoader) -> Result<StateStyle, UiError> {
        Ok(StateStyle {
            background: self.background,
            border: self
                .border_color
                .map(|color| (self.border_width.unwrap_or(1.0), color)),
            skin: self.skin.map(|skin| skin.build(loader)).transpose()?,
            text_color: self.text_color,
        })
    }
}

impl WidgetFile {
    // States the file leaves out come from its `normal` state when it has
    // one (disabled is a dimmed copy), otherwise from the existing theme.
    fn build(
        self,
        base: &WidgetStyle,
        disabled_text: [f32; 4],
        loader: &mut TextureLoader,
    ) -> Result<WidgetStyle, UiError> {
        let derived = self.normal.is_some();
        let normal = match self.normal {
            Some(state) => state.build(loader)?,
            None => base.normal.clone(),
        };
        let mut state = |given: Option<StateFile>,
                         existing: &StateStyle,
                         derived_default: StateStyle|
         -> Result<StateStyle, UiError> {
            match given {
                Some(file) => file.build(loader),
                None if derived => Ok(derived_default),
                None => Ok(existing.clone()),
            }
        };
        Ok(WidgetStyle {
            hover: state(self.hover, &base.hover, normal.clone())?,
            pressed: state(self.pressed, &base.pressed, normal.clone())?,
            focused: state(self.focused, &base.focused, normal.clone())?,
            disabled: state(self.disabled, &base.disabled, normal.dimmed(disabled_text))?,
            normal,
        })
    }
}

impl ThemeFile {
    fn apply(self, theme: &mut Theme, loader: &mut TextureLoader) -> Result<(), UiError> {
        if let Some(value) = self.font_size {
            theme.font_size = value;
        }
        if let Some(value) = self.crisp_text {
            theme.crisp_text = value;
        }
        if let Some(value) = self.text_color {
            theme.text_color = value;
        }
        if let Some(value) = self.disabled_text_color {
            theme.disabled_text_color = value;
        }
        if let Some(value) = self.padding {
            theme.padding = value;
        }
        if let Some(value) = self.spacing {
            theme.spacing = value;
        }
        if let Some(value) = self.overlay {
            theme.overlay = value;
        }
        // Each widget style is merged against the theme built so far.
        macro_rules! merge {
            ($field:ident) => {
                if let Some(file) = self.$field {
                    let style = file.build(&theme.$field, theme.disabled_text_color, loader)?;
                    theme.$field = style;
                }
            };
        }
        merge!(panel);
        merge!(button);
        merge!(field);
        merge!(track);
        merge!(fill);
        merge!(thumb);
        merge!(tab_selected);
        merge!(tooltip);
        merge!(label);
        Ok(())
    }
}
