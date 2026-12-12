//! The weather on the Bar & Shell page.

use crate::keys::KeyPress;
use crate::metric::settings as m;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Setting, choice, group, send};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::weather::Units;
use triton_design::icon::Icon;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, Key, NodeKey, ViewContext, col, text};
use triton_kit::{
    ListFill, TextInput, TextInputAction, TextInputState, list_group, list_row, list_row_text,
    switch, text_input,
};
use triton_services::Place;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeatherMsg {
    Show(bool),
    Automatic(bool),
    Units(Units),
    Typed(KeyPress),
    /// Search for the typed name.
    Search,
    Choose(Place),
}

/// The city being looked for.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub name: TextInputState,
    /// What was last searched for, whose answer is shown.
    pub asked: Option<String>,
}

impl Draft {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Take a key; the name to search for, once it is entered.
    pub fn update(&mut self, msg: WeatherMsg) -> Option<String> {
        if let WeatherMsg::Typed(press) = msg {
            if press.key == Key::Escape {
                self.clear();
                return None;
            }
            if self.name.apply_key(&press.to_event()) != Some(TextInputAction::Submit) {
                return None;
            }
        }
        let name = self.name.value.trim();
        self.asked = (!name.is_empty()).then(|| name.to_owned());
        self.asked.clone()
    }
}

fn weather(msg: WeatherMsg) -> SettingsMsg {
    SettingsMsg::Weather(msg)
}

fn flip(
    key: &str,
    on: bool,
    to: WeatherMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    switch(
        triton_kit::Switch {
            key: NodeKey::named(key),
            checked: on,
            disabled: false,
        },
        &state.theme,
        ctx.widgets(),
        send(weather(to)),
    )
}

/// What the search found, or why there is nothing to choose.
fn found(draft: &Draft, state: &ShellState) -> Option<Element<ShellMessage>> {
    let asked = draft.asked.as_ref()?;
    let theme = &state.theme;
    let note = |words: &str| {
        Some(text(
            words.to_owned(),
            TypeStyle::BODY_S,
            theme.scheme.on_surface_variant,
        ))
    };
    let Some(places) = state.system.places.as_ref().filter(|p| p.query == *asked) else {
        return note("Searching…");
    };
    match &places.found {
        None => note("Could not search"),
        Some(found) if found.is_empty() => note("No place of that name"),
        Some(found) => Some(list_group(
            ListFill::Raised,
            theme,
            found.iter().enumerate().map(|(at, place)| {
                let msg = weather(WeatherMsg::Choose(place.clone()));
                list_row(
                    triton_kit::ListRow {
                        key: Some(NodeKey::named(&format!("settings-place-{at}"))),
                        selected: false,
                        on_click: Some(ClickHandler::new(send(msg))),
                        below: None,
                    },
                    theme,
                    [list_row_text(
                        &place.name,
                        Some(&place.region),
                        false,
                        theme,
                    )],
                )
            }),
        )),
    }
}

pub(super) fn section(
    draft: &Draft,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let prefs = &state.weather;
    let show = flip(
        "settings-weather",
        prefs.show,
        WeatherMsg::Show(!prefs.show),
        state,
        ctx,
    );
    let mut rows = vec![
        Setting::new("Show weather")
            .subtitle("Beside the clock, from Open-Meteo")
            .control(show)
            .build(state),
    ];
    if prefs.show {
        let held = match &prefs.place {
            Some(place) if place.region.is_empty() => place.name.clone(),
            Some(place) => format!("{}, {}", place.name, place.region),
            None if prefs.automatic => "Finding this computer…".to_owned(),
            None => "Not set".to_owned(),
        };
        let field = text_input(
            &state.theme,
            ctx.interaction,
            &draft.name,
            TextInput {
                key: NodeKey::named("settings-weather-city"),
                placeholder: "Search for a city".to_owned(),
                lead_icon: None,
                radius: triton_design::shape::RADII.full,
                error: None,
                on_event: Some(Box::new(|event: &InputEvent| {
                    let press = KeyPress::from_event(event)?;
                    Some(ShellMessage::Settings(weather(WeatherMsg::Typed(press))))
                })),
            },
        );
        let mut below = col().gap(m::HEADING_GAP).child(field);
        below = below.child_opt(found(draft, state));
        rows.push(
            Setting::new("Location")
                .glyph(Icon::NearMe)
                .subtitle(held)
                .below(below)
                .build(state),
        );
        let automatic = flip(
            "settings-weather-automatic",
            prefs.automatic,
            WeatherMsg::Automatic(!prefs.automatic),
            state,
            ctx,
        );
        rows.push(
            Setting::new("Automatic location")
                .subtitle("Ask the system where this computer is")
                .control(automatic)
                .build(state),
        );
        let units = [
            ("Follow region", Units::Region),
            ("°C", Units::Celsius),
            ("°F", Units::Fahrenheit),
        ]
        .map(|(label, units)| {
            (
                label.to_owned(),
                prefs.units == units,
                weather(WeatherMsg::Units(units)),
            )
        });
        rows.push(
            Setting::new("Units")
                .below(choice("settings-weather-units", units, state))
                .build(state),
        );
    }
    group("Weather", rows, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_made_of_what_was_typed() {
        let mut draft = Draft {
            name: TextInputState::new("  ".to_owned()),
            asked: None,
        };
        assert_eq!(draft.update(WeatherMsg::Search), None);
        draft.name = TextInputState::new(" Goa ".to_owned());
        assert_eq!(draft.update(WeatherMsg::Search).as_deref(), Some("Goa"));
        assert_eq!(draft.asked.as_deref(), Some("Goa"));
    }
}
