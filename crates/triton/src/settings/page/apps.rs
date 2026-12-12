//! The Apps page: default apps and what starts at sign-in.

use crate::metric::settings as m;
use crate::settings::blocks::{Elements, Setting, group, picker_or};
use crate::settings::blocks::{flip, picker_row, small};
use crate::settings::{OpenList, Picking, SettingsMsg, State};
use crate::shell::AppChoice;
use crate::state::ShellState;
use triton_engine::{ViewContext, row};
use triton_kit::ButtonTone;
use triton_services::defaults::Kind;

// ── Apps ─────────────────────────────────────────────────────────────────────

pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let held = |kind: Kind| {
        state
            .catalog
            .default_apps
            .iter()
            .find(|(k, _)| *k == kind)
            .and_then(|(_, id)| id.as_deref())
    };
    let rows: Elements = Kind::ALL
        .into_iter()
        .filter_map(|kind| {
            let candidates = kind.candidates(&state.apps);
            if candidates.is_empty() {
                return None;
            }
            let options = candidates
                .into_iter()
                .map(|app| {
                    let to = SettingsMsg::Apps(AppChoice::Default(kind, app.id.clone()));
                    (app.name.clone(), held(kind) == Some(&app.id), to)
                })
                .collect();
            let which = Picking::Default(kind);
            Some(picker_or(
                "Not set",
                kind.label(),
                settings.list == Some(OpenList::Pick(which)),
                SettingsMsg::Toggle(OpenList::Pick(which)),
                options,
                state,
                ctx,
            ))
        })
        .collect();
    let mut page = vec![group("Default apps", rows, state)];

    let mut starts: Elements = state
        .catalog
        .autostart
        .iter()
        .map(|entry| {
            let id = &entry.id;
            let remove = small(
                &format!("settings-autostart-remove-{id}"),
                "Remove",
                ButtonTone::Tonal,
                SettingsMsg::Apps(AppChoice::RemoveAutostart(id.clone())),
                state,
                ctx,
            );
            let on = flip(
                &format!("settings-autostart-{id}"),
                entry.enabled,
                SettingsMsg::Apps(AppChoice::Autostart(id.clone(), !entry.enabled)),
                state,
                ctx,
            );
            Setting::new(entry.name.clone())
                .control(row().gap(m::ROW_GAP).items_center().child(remove).child(on))
                .build(state)
        })
        .collect();
    let options = state
        .apps
        .iter()
        .filter(|app| !state.catalog.autostart.iter().any(|a| a.id == app.id))
        .map(|app| {
            let to = SettingsMsg::Apps(AppChoice::AddAutostart(app.id.clone()));
            (app.name.clone(), false, to)
        })
        .collect();
    starts.push(picker_row(
        "Add app",
        "Choose",
        settings.list == Some(OpenList::Pick(Picking::Autostart)),
        Picking::Autostart,
        options,
        state,
        ctx,
    ));
    page.push(group("Start at sign-in", starts, state));
    page
}
