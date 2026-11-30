//! Reusable UI templates: named functions that build a small piece of UI.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::{CrossAlign, Length, Placement, Ui, UiId, UiLayout, UiNode};

use super::MenuError;

/// String parameters passed to a template, such as `label = "Volume"`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TemplateArgs {
    values: BTreeMap<String, String>,
}

impl TemplateArgs {
    /// No arguments.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an argument (builder style, so calls chain).
    pub fn with(mut self, key: &str, value: impl Into<String>) -> Self {
        self.values.insert(key.to_owned(), value.into());
        self
    }

    /// An argument's value.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// An argument's value, or `default` when absent.
    pub fn get_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.get(key).unwrap_or(default)
    }

    /// An argument parsed as a number, or `default` when absent or invalid.
    pub fn number(&self, key: &str, default: f32) -> f32 {
        self.get(key)
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    }
}

type TemplateFn = Rc<dyn Fn(&mut Ui, Option<UiId>, &TemplateArgs) -> Result<UiId, crate::UiError>>;

/// A registry of named UI templates.
///
/// A template returns the node to add further children to, so a screen can
/// say "a menu panel titled X" in one line and then fill it in.
#[derive(Default)]
pub struct Templates {
    map: HashMap<String, TemplateFn>,
}

impl Templates {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with the built-in templates:
    ///
    /// - `"menu_panel"` (`title`, `width`): a centered vertical panel with a
    ///   title label.
    /// - `"labeled_row"` (`label`, `label_width`): a horizontal row starting
    ///   with a label; add the row's widget to the returned node.
    pub fn with_builtins() -> Self {
        let mut templates = Self::new();
        let mut add = |name: &str, build: TemplateFn| {
            templates.map.insert(name.to_owned(), build);
        };
        add(
            "menu_panel",
            Rc::new(|ui, parent, args| {
                let panel = ui.add_panel(
                    parent,
                    UiLayout::Vertical {
                        spacing: 6.0,
                        align: CrossAlign::Stretch,
                    },
                )?;
                if let Some(node) = ui.node_mut(panel) {
                    node.placement = Placement::centered();
                    node.size = [Length::Fixed(args.number("width", 220.0)), Length::Auto];
                }
                if let Some(title) = args.get("title") {
                    ui.add_label(Some(panel), title)?;
                }
                Ok(panel)
            }),
        );
        add(
            "labeled_row",
            Rc::new(|ui, parent, args| {
                let row = ui.add(
                    parent,
                    UiNode::new().with_layout(UiLayout::Horizontal {
                        spacing: 6.0,
                        align: CrossAlign::Center,
                    }),
                )?;
                let label = ui.add_label(Some(row), args.get_or("label", ""))?;
                if let Some(node) = ui.node_mut(label) {
                    node.size = [
                        Length::Fixed(args.number("label_width", 90.0)),
                        Length::Auto,
                    ];
                }
                Ok(row)
            }),
        );
        templates
    }

    /// Adds a template. Fails if the name is taken.
    pub fn register(
        &mut self,
        name: &str,
        build: impl Fn(&mut Ui, Option<UiId>, &TemplateArgs) -> Result<UiId, crate::UiError> + 'static,
    ) -> Result<(), MenuError> {
        if self.map.contains_key(name) {
            return Err(MenuError::DuplicateTemplate(name.to_owned()));
        }
        self.map.insert(name.to_owned(), Rc::new(build));
        Ok(())
    }

    /// Whether a template of this name exists.
    pub fn contains(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }

    /// Builds a template under `parent` and returns its main node.
    pub fn instantiate(
        &self,
        name: &str,
        ui: &mut Ui,
        parent: Option<UiId>,
        args: &TemplateArgs,
    ) -> Result<UiId, MenuError> {
        let build = self
            .map
            .get(name)
            .ok_or_else(|| MenuError::UnknownTemplate(name.to_owned()))?;
        Ok(build(ui, parent, args)?)
    }
}
