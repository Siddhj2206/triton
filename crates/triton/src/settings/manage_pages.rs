//! The Windows, Apps and Privacy pages.

use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_engine::{Element, NodeKey, ViewContext, row};
use triton_kit::{Button, ButtonSize, ButtonTone, SliderOptions, button, slider, switch};
use triton_services::apps::{App, find_by_app_id};
use triton_services::defaults::Kind;

use super::pages::{Elements, Setting, choice, group, picker_or};
use super::{Picking, SettingsMsg, State};
use crate::niri_layout::{Center, Column, Layout, Rule, Values};
use crate::prefs::LOCK_DELAYS;
use crate::shell::{AppChoice, Privacy, ShellMessage};
use crate::state::ShellState;

type Message = Element<ShellMessage>;

/// A focus ring or border: its title and key, whether it is on and how wide,
/// and how to change those.
type Outline = (
    (&'static str, &'static str, Option<bool>, Option<u16>),
    fn(&mut Values, bool),
    fn(&mut Values, u16),
);

fn msg(msg: SettingsMsg) -> impl Fn() -> ShellMessage + 'static {
    move || ShellMessage::Settings(msg.clone())
}

fn flip(
    key: &str,
    on: bool,
    to: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    switch(
        NodeKey::named(key),
        on,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        msg(to),
    )
}

fn small(
    key: &str,
    label: &str,
    to: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(Box::new(msg(to))),
            ..Button::default()
        },
    )
}

// ── Windows ──────────────────────────────────────────────────────────────────

/// The layout with one setting of ours changed.
fn with(layout: &Layout, change: impl FnOnce(&mut Values)) -> SettingsMsg {
    let mut next = layout.clone();
    change(&mut next.ours);
    SettingsMsg::Layout(Box::new(next))
}

/// A slider over whole pixels.
#[allow(clippy::too_many_arguments)]
fn pixels(
    key: &str,
    title: &str,
    held: u16,
    (low, high): (u16, u16),
    layout: &Layout,
    set: fn(&mut Values, u16),
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let span = f32::from(high - low);
    let layout = layout.clone();
    let control = slider(
        NodeKey::named(key),
        f32::from(held.clamp(low, high) - low) / span,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let value = low + (v.clamp(0.0, 1.0) * span).round() as u16;
            ShellMessage::Settings(with(&layout, |values| set(values, value)))
        },
    );
    Setting::new(title)
        .subtitle(format!("{held} px"))
        .below(control)
        .build(state)
}

fn app_name(apps: &[App], app_id: &str) -> String {
    find_by_app_id(apps, app_id).map_or_else(|| app_id.to_owned(), |app| app.name.clone())
}

pub(super) fn windows(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let layout = &state.window_layout;
    let now = layout.effective();
    let mut page = Elements::new();

    let columns = Column::ALL.map(|column| {
        let label = match column {
            Column::Third => "⅓",
            Column::Half => "½",
            Column::TwoThirds => "⅔",
            Column::Full => "Full",
            Column::Window => "Auto",
        };
        let to = with(layout, |v| v.column = Some(column));
        (label.to_owned(), now.column == Some(column), to)
    });
    let centers = Center::ALL.map(|center| {
        let label = match center {
            Center::Never => "Never",
            Center::Always => "Always",
            Center::OnOverflow => "When needed",
        };
        let to = with(layout, |v| v.center = Some(center));
        (label.to_owned(), now.center == Some(center), to)
    });
    let rows = [
        pixels(
            "settings-gaps",
            "Gaps",
            now.gaps.unwrap_or(0),
            (0, 48),
            layout,
            |v, n| v.gaps = Some(n),
            width,
            state,
            ctx,
        ),
        pixels(
            "settings-radius",
            "Corner radius",
            now.radius.unwrap_or(0),
            (0, 32),
            layout,
            |v, n| v.radius = Some(n),
            width,
            state,
            ctx,
        ),
        Setting::new("New window width")
            .below(choice("settings-column", columns, state))
            .build(state),
        Setting::new("Center focused column")
            .below(choice("settings-center", centers, state))
            .build(state),
    ];
    page.push(group("Layout", rows, state));

    let lines: [Outline; 2] = [
        (
            ("Focus ring", "settings-ring", now.ring, now.ring_width),
            |v, on| v.ring = Some(on),
            |v, n| v.ring_width = Some(n),
        ),
        (
            ("Border", "settings-border", now.border, now.border_width),
            |v, on| v.border = Some(on),
            |v, n| v.border_width = Some(n),
        ),
    ];
    for ((title, key, on, wide), set_on, set_width) in lines {
        let on = on == Some(true);
        let to = with(layout, |v| set_on(v, !on));
        let mut rows = vec![
            Setting::new(title)
                .control(flip(key, on, to, state, ctx))
                .build(state),
        ];
        if on {
            rows.push(pixels(
                &format!("{key}-width"),
                &format!("{title} width"),
                wide.unwrap_or(4),
                (1, 12),
                layout,
                set_width,
                width,
                state,
                ctx,
            ));
        }
        page.push(group("", rows, state));
    }

    for (at, rule) in layout.rules.iter().enumerate() {
        let change = |edit: fn(&mut Rule)| {
            let mut next = layout.clone();
            edit(&mut next.rules[at]);
            SettingsMsg::Layout(Box::new(next))
        };
        let mut without = layout.clone();
        without.rules.remove(at);
        let id = &rule.app_id;
        let remove = small(
            &format!("settings-rule-remove-{id}"),
            "Remove",
            SettingsMsg::Layout(Box::new(without)),
            state,
            ctx,
        );
        let rows = [
            Setting::new("Open floating")
                .control(flip(
                    &format!("settings-rule-floating-{id}"),
                    rule.floating,
                    change(|r| r.floating = !r.floating),
                    state,
                    ctx,
                ))
                .build(state),
            Setting::new("Open maximized")
                .control(flip(
                    &format!("settings-rule-maximized-{id}"),
                    rule.maximized,
                    change(|r| r.maximized = !r.maximized),
                    state,
                    ctx,
                ))
                .build(state),
            Setting::new(app_name(&state.apps, id))
                .subtitle(id.clone())
                .control(remove)
                .build(state),
        ];
        page.push(group(&app_name(&state.apps, id), rows, state));
    }

    // A rule can be made for anything with a window open now.
    let mut open: Vec<&str> = state
        .windows
        .iter()
        .filter_map(|w| w.app_id.as_deref())
        .filter(|id| !id.is_empty() && !layout.rules.iter().any(|r| r.app_id == *id))
        .collect();
    open.sort_unstable();
    open.dedup();
    let options = open
        .into_iter()
        .map(|id| {
            let mut next = layout.clone();
            next.rules.push(Rule {
                app_id: id.to_owned(),
                floating: true,
                maximized: false,
            });
            let label = app_name(&state.apps, id);
            (label, false, SettingsMsg::Layout(Box::new(next)))
        })
        .collect();
    let add = picker_row(
        "Add window rule",
        "Choose",
        settings.picking == Some(Picking::Rule),
        Picking::Rule,
        options,
        state,
        ctx,
    );
    page.push(group("Window rules", [add], state));
    page
}

/// A row whose button opens a list of things to add.
fn picker_row(
    title: &str,
    label: &str,
    open: bool,
    which: Picking,
    options: Vec<(String, bool, SettingsMsg)>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let key = format!("settings-add-{title}");
    let toggle = small(&key, label, SettingsMsg::Pick(which), state, ctx);
    let mut setting = Setting::new(title).control(toggle);
    if open {
        setting = setting.below(super::pages::options(options, state));
    }
    setting.build(state)
}

// ── Apps ─────────────────────────────────────────────────────────────────────

pub(super) fn apps(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let held = |kind: Kind| {
        state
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
                settings.picking == Some(which),
                SettingsMsg::Pick(which),
                options,
                state,
                ctx,
            ))
        })
        .collect();
    let mut page = vec![group("Default apps", rows, state)];

    let mut starts: Elements = state
        .autostart
        .iter()
        .map(|entry| {
            let id = &entry.id;
            let remove = small(
                &format!("settings-autostart-remove-{id}"),
                "Remove",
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
        .filter(|app| !state.autostart.iter().any(|a| a.id == app.id))
        .map(|app| {
            let to = SettingsMsg::Apps(AppChoice::AddAutostart(app.id.clone()));
            (app.name.clone(), false, to)
        })
        .collect();
    starts.push(picker_row(
        "Add app",
        "Choose",
        settings.picking == Some(Picking::Autostart),
        Picking::Autostart,
        options,
        state,
        ctx,
    ));
    page.push(group("Start at sign-in", starts, state));
    page
}

// ── Privacy ──────────────────────────────────────────────────────────────────

pub(super) fn privacy(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let set = |choice| SettingsMsg::Privacy(choice);
    let mut lock = vec![
        Setting::new("Automatic screen lock")
            .glyph(Icon::Lock)
            .subtitle("Lock after the screen turns off")
            .control(flip(
                "settings-auto-lock",
                state.auto_lock,
                set(Privacy::AutoLock(!state.auto_lock)),
                state,
                ctx,
            ))
            .build(state),
    ];
    if state.auto_lock {
        let delays = LOCK_DELAYS.map(|seconds| {
            let label = match seconds {
                0 => "Instant".to_owned(),
                s if s < 60 => format!("{s} s"),
                s => format!("{} min", s / 60),
            };
            let to = set(Privacy::LockDelay(seconds));
            (label, state.lock_delay == seconds, to)
        });
        lock.push(
            Setting::new("Lock delay")
                .below(choice("settings-lock-delay", delays, state))
                .build(state),
        );
    }
    lock.push(
        Setting::new("Lock on suspend")
            .control(flip(
                "settings-lock-suspend",
                state.lock_on_suspend,
                set(Privacy::LockOnSuspend(!state.lock_on_suspend)),
                state,
                ctx,
            ))
            .build(state),
    );
    vec![group("Screen lock", lock, state)]
}
