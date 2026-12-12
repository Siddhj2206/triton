//! The Notifications page.

use crate::notice_apps::NoticeApp;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::Privacy;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::{NodeKey, ViewContext};
use triton_kit::switch;
use triton_services::Urgency;

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let dnd = state.inbox.dnd;
    let silence = toggle(
        "settings-dnd",
        dnd,
        send(SettingsMsg::DoNotDisturb(!dnd)),
        state,
        ctx,
    );
    let quiet = Setting::new("Do not disturb")
        .glyph(Icon::NotificationsOff)
        .subtitle("Only show urgent notifications")
        .control(silence)
        .build(state);
    let lock = state.prefs.lock_notifications;
    let on_lock = toggle(
        "settings-lock-notifications",
        lock,
        send(SettingsMsg::Privacy(Privacy::LockNotifications(!lock))),
        state,
        ctx,
    );
    let on_lock = Setting::new("Lock screen notifications")
        .glyph(Icon::Lock)
        .subtitle("Show which apps have notifications")
        .control(on_lock)
        .build(state);
    let mut page = vec![group("", [quiet, on_lock], state)];

    // Applications appear here once they have sent something.
    for app in &state.notice_apps.apps {
        let mut line = |what: &str, subtitle: Option<&str>, on: bool, msg| {
            let control = switch(
                triton_kit::Switch {
                    key: NodeKey::named(&format!("settings-notice-{what}-{}", app.name)),
                    checked: on,
                    disabled: false,
                },
                &state.theme,
                ctx.widgets(),
                send(msg),
            );
            let row = Setting::new(what).control(control);
            match subtitle {
                Some(s) => row.subtitle(s),
                None => row,
            }
            .build(state)
        };
        let with = |change: fn(&mut NoticeApp)| {
            let mut next = app.clone();
            change(&mut next);
            SettingsMsg::NoticeApp(next)
        };
        let mut rows = vec![line(
            "Notifications",
            None,
            app.enabled,
            with(|a| a.enabled = !a.enabled),
        )];
        if app.enabled {
            rows.push(line(
                "Banners",
                None,
                app.banners,
                with(|a| a.banners = !a.banners),
            ));
            rows.push(line(
                "Keep in the list",
                Some("Off, each goes once its banner has"),
                app.history,
                with(|a| a.history = !a.history),
            ));
            let urgencies = [
                ("As sent", None),
                ("Low", Some(Urgency::Low)),
                ("Normal", Some(Urgency::Normal)),
                ("Urgent", Some(Urgency::Critical)),
            ]
            .map(|(label, urgency)| {
                let mut next = app.clone();
                next.urgency = urgency;
                let msg = SettingsMsg::NoticeApp(next);
                (label.to_owned(), app.urgency == urgency, msg)
            });
            rows.push(
                Setting::new("Urgency")
                    .subtitle("Urgent ones come through do not disturb and stay up")
                    .below(choice(
                        &format!("settings-notice-urgency-{}", app.name),
                        urgencies,
                        state,
                    ))
                    .build(state),
            );
        }
        page.push(group(&app.name, rows, state));
    }
    page
}
