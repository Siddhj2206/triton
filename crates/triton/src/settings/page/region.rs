//! The Region & Language page.

use super::system::{note, searched};
use crate::locale::Measure;
use crate::settings::SystemField as Field;
use crate::settings::blocks::{Elements, Setting, choice, group, placeholder};
use crate::settings::{SettingsMsg, State};
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::ViewContext;

pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let locales = &state.catalog.locales;
    if locales.all.is_empty() {
        return placeholder(Icon::Language, "No languages to choose from", state);
    }
    let all = || {
        locales
            .all
            .iter()
            .map(|(code, name)| (code.as_str(), name.clone()))
    };
    let rows = [
        searched(
            Field::Language,
            "Language",
            locales.name(&locales.language),
            all(),
            |code| SettingsMsg::Locale(code.to_owned(), locales.formats.clone()),
            settings,
            state,
            ctx,
        ),
        searched(
            Field::Formats,
            "Formats",
            locales.name(&locales.formats),
            all(),
            |code| SettingsMsg::Locale(locales.language.clone(), code.to_owned()),
            settings,
            state,
            ctx,
        ),
    ];
    let units = [
        ("Follow formats", Measure::Formats),
        ("Metric", Measure::Metric),
        ("Imperial", Measure::Imperial),
    ]
    .map(|(label, measure)| {
        (
            label.to_owned(),
            locales.measure == measure,
            SettingsMsg::Measure(measure),
        )
    });
    let units = Setting::new("Units")
        .subtitle("Temperature, distance and other measurements")
        .below(choice("settings-units", units, state))
        .build(state);
    let mut page = vec![group("", rows.into_iter().chain([units]), state)];
    page.push(note(
        "Changes apply the next time you sign in.",
        false,
        state,
    ));
    page
}
