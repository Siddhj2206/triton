//! State and draft logic for the Windows page's window-rules modal and reset flow.

use crate::keys::KeyPress;
use crate::niri::window_rules::{Opens, RuleWidth, Scope, WindowRule, default_window_rules};
use triton_engine::Key;
use triton_kit::TextInputState;

/// Default fixed width (px) when switching a rule's width to `Fixed`.
pub const DEFAULT_FIXED_WIDTH: u16 = 920;
/// Default custom height (px) when enabling height on a floating rule.
pub const DEFAULT_FIXED_HEIGHT: u16 = 640;
/// Default corner radius (px) when enabling custom radius on a rule.
pub const DEFAULT_RADIUS: u16 = 12;
/// Default opacity (%) when enabling custom opacity on a rule.
pub const DEFAULT_OPACITY: u8 = 90;

/// Which text field inside the Add/Edit window-rule modal received a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleField {
    AppFilter,
    AppId,
    Title,
}

/// Messages produced by the Window Rules section and its modal dialogs.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowRuleMsg {
    /// Open the modal to add a new window rule.
    OpenAdd,
    /// Open the modal to edit `rules[index]`.
    OpenEdit(usize),
    /// Delete `rules[index]`.
    Delete(usize),
    /// Open the destructive confirmation dialog for resetting defaults.
    RequestReset,
    /// Confirm resetting rules to [`default_window_rules`].
    ConfirmReset,
    /// Close whichever modal is open without saving.
    Dismiss,
    /// Persist the active modal's draft rule.
    Save,
    /// A key press routed to one of the modal's text fields.
    Typed(RuleField, KeyPress),
    /// Clear the installed-apps filter box.
    ClearAppFilter,
    /// Quick-pick an open window (`app_id`, plus optional `title` to offer).
    PickWindow { app_id: String, title: String },
    /// Fill the Title field with the quick-picked window's title.
    ApplyPickedTitle,
    /// Pick an installed app (or empty string for "All windows").
    PickApp(String),
    /// Toggle regular-expression matching for App ID and Title.
    SetRegex(bool),
    /// Set window-state match (`Any` / `Tiled` / `Floating`).
    SetScope(Scope),
    /// Set open mode (`Normal` / `Floating` / `Maximized` / `Fullscreen`).
    SetOpens(Opens),
    /// Set default column width override.
    SetWidth(Option<RuleWidth>),
    /// Set default window height override.
    SetHeight(Option<u16>),
    /// Set corner radius override (`0..=32` px).
    SetRadius(Option<u16>),
    /// Set opacity override (`20..=100` %).
    SetOpacity(Option<u8>),
    /// Toggle blur behind the window.
    SetBlur(bool),
    /// Toggle hiding the window from screen sharing.
    SetHidden(bool),
    /// Toggle opening unfocused (`true` => `Some(false)`, `false` => `None`).
    SetOpenUnfocused(bool),
    /// Expand or collapse the inline application picker.
    TogglePicker,
    /// Expand or collapse advanced matching options (App ID, regex, window state).
    ToggleAdvanced,
}

/// Whether `rule` actually changes at least one window property.
pub fn has_overrides(rule: &WindowRule) -> bool {
    rule.opens != Opens::AsUsual
        || rule.open_focused.is_some()
        || rule.column_width.is_some()
        || rule.window_height.is_some()
        || rule.radius.is_some()
        || rule.opacity.is_some()
        || rule.blur
        || rule.draw_border_with_background.is_some()
        || rule.hidden
}

/// Editable draft inside the Add / Edit Window Rule modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleEditor {
    /// `None` when adding a new rule, `Some(index)` when editing an existing one.
    pub target: Option<usize>,
    /// Working copy of the rule's properties (text fields live in `app_id`/`title`).
    pub rule: WindowRule,
    /// Filter query for the installed-apps strip.
    pub app_filter: TextInputState,
    /// Exact or regex App ID input.
    pub app_id: TextInputState,
    /// Exact or regex Title input.
    pub title: TextInputState,
    /// Whether `app_id` and `title` are treated as raw regular expressions.
    pub regex: bool,
    /// Title of the open window the user just quick-picked, if non-empty.
    pub picked_title: Option<String>,
    /// Whether the inline application picker is expanded.
    pub picker_open: bool,
    /// Whether advanced matching (App ID, regex, window state) is expanded.
    pub advanced_open: bool,
}

impl RuleEditor {
    /// Start a blank draft for a new window rule.
    pub fn new_empty() -> Self {
        Self {
            target: None,
            rule: WindowRule::default(),
            app_filter: TextInputState::new(""),
            app_id: TextInputState::new(""),
            title: TextInputState::new(""),
            regex: false,
            picked_title: None,
            picker_open: true,
            advanced_open: false,
        }
    }

    /// Start an editor prefilled from `rules[index]`.
    pub fn editing(index: usize, rule: &WindowRule) -> Self {
        let regex = rule.app_id_regex || rule.title_regex;
        Self {
            target: Some(index),
            rule: rule.clone(),
            app_filter: TextInputState::new(""),
            app_id: TextInputState::new(&rule.app_id),
            title: TextInputState::new(&rule.title),
            regex,
            picked_title: None,
            picker_open: false,
            advanced_open: regex || rule.scope != Scope::All,
        }
    }

    /// Assemble the resulting [`WindowRule`] from the draft's fields.
    pub fn build(&self) -> WindowRule {
        let app_id = self.app_id.value.trim().to_owned();
        let title = self.title.value.trim().to_owned();
        WindowRule {
            app_id_regex: self.regex && !app_id.is_empty(),
            title_regex: self.regex && !title.is_empty(),
            app_id,
            title,
            ..self.rule.clone()
        }
    }

    /// Whether the Save button should be enabled (at least one override set).
    pub fn can_save(&self) -> bool {
        has_overrides(&self.rule)
    }

    /// Whether the Height section should be shown (floating rules or already set).
    pub fn shows_height(&self) -> bool {
        self.rule.opens == Opens::Floating
            || self.rule.scope == Scope::Floating
            || self.rule.window_height.is_some()
    }
}

/// Which modal is currently open on the Windows page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowRulesModal {
    Editor(Box<RuleEditor>),
    ConfirmReset,
}

/// Ephemeral UI state for the Window Rules section on `Page::Windows`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowRulesDraft {
    pub modal: Option<WindowRulesModal>,
}

impl WindowRulesDraft {
    /// Whether any modal (editor or reset confirmation) is currently open.
    pub fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    /// Close any open modal without saving.
    pub fn close_modal(&mut self) {
        self.modal = None;
    }

    /// Handle a [`WindowRuleMsg`], returning the updated rule list if it should be saved.
    pub fn update(&mut self, msg: WindowRuleMsg, rules: &[WindowRule]) -> Option<Vec<WindowRule>> {
        match msg {
            WindowRuleMsg::OpenAdd => {
                self.modal = Some(WindowRulesModal::Editor(Box::new(RuleEditor::new_empty())));
                None
            }
            WindowRuleMsg::OpenEdit(index) => {
                let rule = rules.get(index)?;
                self.modal = Some(WindowRulesModal::Editor(Box::new(RuleEditor::editing(
                    index, rule,
                ))));
                None
            }
            WindowRuleMsg::Delete(index) => {
                if index >= rules.len() {
                    return None;
                }
                let mut next = rules.to_vec();
                next.remove(index);
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    match editor.target {
                        Some(target) if target == index => self.modal = None,
                        Some(target) if target > index => editor.target = Some(target - 1),
                        _ => {}
                    }
                }
                Some(next)
            }
            WindowRuleMsg::RequestReset => {
                self.modal = Some(WindowRulesModal::ConfirmReset);
                None
            }
            WindowRuleMsg::ConfirmReset => {
                if !matches!(self.modal, Some(WindowRulesModal::ConfirmReset)) {
                    return None;
                }
                self.modal = None;
                let defaults = default_window_rules();
                (defaults != rules).then_some(defaults)
            }
            WindowRuleMsg::Dismiss => {
                self.modal = None;
                None
            }
            WindowRuleMsg::Save => {
                let Some(WindowRulesModal::Editor(editor)) = &self.modal else {
                    return None;
                };
                let built = editor.build();
                if !has_overrides(&built) {
                    return None;
                }
                let mut next = rules.to_vec();
                match editor.target {
                    Some(index) if index < next.len() => next[index] = built,
                    _ => next.push(built),
                }
                self.modal = None;
                Some(next)
            }
            WindowRuleMsg::Typed(field, press) => {
                let Some(WindowRulesModal::Editor(editor)) = &mut self.modal else {
                    return None;
                };
                if press.key == Key::Escape {
                    if field == RuleField::AppFilter && !editor.app_filter.value.is_empty() {
                        editor.app_filter = TextInputState::new("");
                    } else {
                        self.modal = None;
                    }
                    return None;
                }
                let target = match field {
                    RuleField::AppFilter => &mut editor.app_filter,
                    RuleField::AppId => &mut editor.app_id,
                    RuleField::Title => &mut editor.title,
                };
                let _ = target.apply_key(&press.to_event());
                None
            }
            WindowRuleMsg::ClearAppFilter => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.app_filter = TextInputState::new("");
                }
                None
            }
            WindowRuleMsg::PickWindow { app_id, title } => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.app_id = TextInputState::new(app_id);
                    editor.regex = false;
                    editor.picked_title = (!title.trim().is_empty()).then_some(title);
                    editor.picker_open = false;
                }
                None
            }
            WindowRuleMsg::ApplyPickedTitle => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal
                    && let Some(title) = editor.picked_title.clone()
                {
                    editor.title = TextInputState::new(title);
                    editor.regex = false;
                }
                None
            }
            WindowRuleMsg::PickApp(app_id) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.app_id = TextInputState::new(&app_id);
                    editor.regex = false;
                    editor.picker_open = false;
                    if app_id.is_empty() {
                        editor.title = TextInputState::new("");
                        editor.picked_title = None;
                    }
                }
                None
            }
            WindowRuleMsg::SetRegex(on) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.regex = on;
                }
                None
            }
            WindowRuleMsg::SetScope(scope) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.scope = scope;
                }
                None
            }
            WindowRuleMsg::SetOpens(opens) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.opens = opens;
                }
                None
            }
            WindowRuleMsg::SetWidth(width) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.column_width = width;
                }
                None
            }
            WindowRuleMsg::SetHeight(height) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.window_height = height;
                }
                None
            }
            WindowRuleMsg::SetRadius(radius) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.radius = radius.map(|r| r.min(32));
                }
                None
            }
            WindowRuleMsg::SetOpacity(opacity) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.opacity = opacity.map(|p| p.clamp(20, 100));
                }
                None
            }
            WindowRuleMsg::SetBlur(on) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.blur = on;
                }
                None
            }
            WindowRuleMsg::SetHidden(on) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.hidden = on;
                }
                None
            }
            WindowRuleMsg::SetOpenUnfocused(on) => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.rule.open_focused = on.then_some(false);
                }
                None
            }
            WindowRuleMsg::TogglePicker => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.picker_open = !editor.picker_open;
                }
                None
            }
            WindowRuleMsg::ToggleAdvanced => {
                if let Some(WindowRulesModal::Editor(editor)) = &mut self.modal {
                    editor.advanced_open = !editor.advanced_open;
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::niri::layout::Column;

    #[test]
    fn add_pick_window_toggle_overrides_and_save_appends() {
        let mut draft = WindowRulesDraft::default();
        let mut rules = default_window_rules();
        let initial_len = rules.len();

        // Opening Add does not mutate rules, and Save is blocked until an override is set.
        assert_eq!(draft.update(WindowRuleMsg::OpenAdd, &rules), None);
        assert!(draft.has_modal());
        assert_eq!(draft.update(WindowRuleMsg::Save, &rules), None);
        assert!(draft.has_modal());

        // Quick-pick an open window and also apply its title (e.g. Picture-in-Picture).
        draft.update(
            WindowRuleMsg::PickWindow {
                app_id: "firefox".to_owned(),
                title: "Picture-in-Picture".to_owned(),
            },
            &rules,
        );
        draft.update(WindowRuleMsg::ApplyPickedTitle, &rules);
        draft.update(WindowRuleMsg::SetOpens(Opens::Floating), &rules);
        draft.update(WindowRuleMsg::SetWidth(Some(RuleWidth::Fixed(640))), &rules);
        draft.update(WindowRuleMsg::SetHeight(Some(360)), &rules);
        draft.update(WindowRuleMsg::SetOpenUnfocused(true), &rules);

        let saved = draft
            .update(WindowRuleMsg::Save, &rules)
            .expect("rule with overrides saves");
        assert!(!draft.has_modal());
        assert_eq!(saved.len(), initial_len + 1);
        let added = saved.last().expect("appended rule");
        assert_eq!(added.app_id, "firefox");
        assert!(!added.app_id_regex);
        assert_eq!(added.title, "Picture-in-Picture");
        assert!(!added.title_regex);
        assert_eq!(added.opens, Opens::Floating);
        assert_eq!(added.column_width, Some(RuleWidth::Fixed(640)));
        assert_eq!(added.window_height, Some(360));
        assert_eq!(added.open_focused, Some(false));
        rules = saved;
        assert_eq!(rules.len(), initial_len + 1);
    }

    #[test]
    fn add_pick_installed_app_and_cancel_does_not_mutate() {
        let mut draft = WindowRulesDraft::default();
        let rules = default_window_rules();

        draft.update(WindowRuleMsg::OpenAdd, &rules);
        draft.update(
            WindowRuleMsg::PickApp("org.gnome.Nautilus".to_owned()),
            &rules,
        );
        draft.update(WindowRuleMsg::SetBlur(true), &rules);
        assert_eq!(draft.update(WindowRuleMsg::Dismiss, &rules), None);
        assert!(!draft.has_modal());
        assert_eq!(rules, default_window_rules());
    }

    #[test]
    fn edit_updates_in_place_and_delete_removes() {
        let mut draft = WindowRulesDraft::default();
        let rules = vec![
            WindowRule {
                app_id: "foot".to_owned(),
                opacity: Some(90),
                ..WindowRule::default()
            },
            WindowRule {
                app_id: "firefox".to_owned(),
                opens: Opens::Maximized,
                ..WindowRule::default()
            },
        ];

        assert_eq!(draft.update(WindowRuleMsg::OpenEdit(0), &rules), None);
        draft.update(
            WindowRuleMsg::SetWidth(Some(RuleWidth::Proportion(Column::Half))),
            &rules,
        );
        draft.update(WindowRuleMsg::SetHidden(true), &rules);
        let updated = draft
            .update(WindowRuleMsg::Save, &rules)
            .expect("edit saves in place");
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[0].app_id, "foot");
        assert_eq!(updated[0].opacity, Some(90));
        assert_eq!(
            updated[0].column_width,
            Some(RuleWidth::Proportion(Column::Half))
        );
        assert!(updated[0].hidden);
        assert_eq!(updated[1], rules[1]);

        let after_delete = draft
            .update(WindowRuleMsg::Delete(0), &updated)
            .expect("delete removes rule");
        assert_eq!(after_delete.len(), 1);
        assert_eq!(after_delete[0].app_id, "firefox");
    }

    #[test]
    fn reset_defaults_requires_confirmation() {
        let mut draft = WindowRulesDraft::default();
        let custom = vec![WindowRule {
            app_id: "foot".to_owned(),
            blur: true,
            ..WindowRule::default()
        }];

        // Confirming without requesting first is a no-op.
        assert_eq!(draft.update(WindowRuleMsg::ConfirmReset, &custom), None);

        // Requesting opens the confirmation modal without mutating rules.
        assert_eq!(draft.update(WindowRuleMsg::RequestReset, &custom), None);
        assert_eq!(draft.modal, Some(WindowRulesModal::ConfirmReset));

        // Dismissing cancels the reset.
        assert_eq!(draft.update(WindowRuleMsg::Dismiss, &custom), None);
        assert!(!draft.has_modal());

        // Request -> Confirm restores default_window_rules().
        draft.update(WindowRuleMsg::RequestReset, &custom);
        let restored = draft
            .update(WindowRuleMsg::ConfirmReset, &custom)
            .expect("confirm restores defaults");
        assert!(!draft.has_modal());
        assert_eq!(restored, default_window_rules());
    }
}
