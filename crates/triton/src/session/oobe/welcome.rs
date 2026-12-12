use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WelcomeMsg {
    ToggleWelcomePicker(WelcomePicker),
    LangSearchKey(KeyPress),
    KbSearchKey(KeyPress),
    SelectLocale(String),
    SelectLayout { code: String, variant: String },
    KeyboardTestKey(KeyPress),
}

pub(super) struct WelcomeState {
    pub(super) locales: Vec<(String, String)>,
    pub(super) selected_locale: String,
    pub(super) selected_layout: Layout,
    pub(super) open_picker: Option<WelcomePicker>,
    pub(super) lang_search: TextInputState,
    pub(super) kb_search: TextInputState,
    pub(super) keyboard_test: TextInputState,
}

impl OobeApp {
    pub(super) fn update_welcome(&mut self, msg: WelcomeMsg) -> bool {
        let mut refocus = false;
        match msg {
            WelcomeMsg::ToggleWelcomePicker(picker) => {
                if self.welcome.open_picker == Some(picker) {
                    self.welcome.open_picker = None;
                } else {
                    self.welcome.open_picker = Some(picker);
                }
                refocus = true;
            }
            WelcomeMsg::LangSearchKey(press) => {
                self.welcome.lang_search.apply_key(&press.to_event());
            }
            WelcomeMsg::KbSearchKey(press) => {
                self.welcome.kb_search.apply_key(&press.to_event());
            }
            WelcomeMsg::SelectLocale(code) => {
                self.welcome.selected_locale = code.clone();
                self.welcome.open_picker = None;
                self.welcome.lang_search = TextInputState::new("");
                (self.dispatch)(OobeTask::SetLocale(code));
                refocus = true;
            }
            WelcomeMsg::SelectLayout { code, variant } => {
                self.welcome.selected_layout = Layout::new(&code, &variant);
                self.welcome.open_picker = None;
                self.welcome.kb_search = TextInputState::new("");
                (self.dispatch)(OobeTask::SetKeyboard { code, variant });
                refocus = true;
            }
            WelcomeMsg::KeyboardTestKey(press) => {
                self.welcome.keyboard_test.apply_key(&press.to_event());
            }
        }
        refocus
    }
}
