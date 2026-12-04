//! The Windows, Apps and Privacy pages.

use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_engine::{Element, NodeKey, ViewContext, row};
use triton_kit::{Button, ButtonSize, ButtonTone, SliderOptions, button, slider, switch};
use triton_services::apps::{App, find_by_app_id};
use triton_services::defaults::Kind;

use super::pages::{Elements, Setting, choice, group, picker_or};
use super::{OpenList, Picking, SettingsMsg, State};
use crate::housekeeping::PURGE_DAYS;
use crate::niri::layout::{Center, Column, Layout, Opens, Rule, Scope, Values};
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

    page.extend(window_rules(settings, state, width, ctx));
    page
}

fn rule_title(rule: &Rule, state: &ShellState) -> String {
    let app = if rule.app_id.is_empty() {
        "All apps".to_owned()
    } else {
        app_name(&state.apps, &rule.app_id)
    };
    match rule.scope {
        Scope::All => app,
        Scope::Tiled => format!("{app}, tiled windows"),
        Scope::Floating => format!("{app}, floating windows"),
    }
}

/// What a rule changes, in a line.
fn rule_summary(rule: &Rule) -> String {
    let mut parts = Vec::new();
    match rule.opens {
        Opens::AsUsual => {}
        Opens::Floating => parts.push("opens floating".to_owned()),
        Opens::Maximized => parts.push("opens maximized".to_owned()),
        Opens::Fullscreen => parts.push("opens fullscreen".to_owned()),
    }
    if rule.column.is_some() {
        parts.push("own width".to_owned());
    }
    if let Some(radius) = rule.radius {
        parts.push(format!("corner radius {radius}"));
    }
    if let Some(percent) = rule.opacity {
        parts.push(format!("opacity {percent}%"));
    }
    if rule.blur {
        parts.push("blur".to_owned());
    }
    if rule.hidden {
        parts.push("hidden from sharing".to_owned());
    }
    if parts.is_empty() {
        return "Changes nothing yet".to_owned();
    }
    parts.join(" · ")
}

fn window_rules(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let layout = &state.window_layout;
    let mut page = Elements::new();
    let mut listed = Elements::new();
    for (at, rule) in layout.rules.iter().enumerate() {
        let open = settings.list == Some(OpenList::Pick(Picking::EditRule(at)));
        let edit = small(
            &format!("settings-rule-edit-{at}"),
            if open { "Done" } else { "Edit" },
            SettingsMsg::Toggle(OpenList::Pick(Picking::EditRule(at))),
            state,
            ctx,
        );
        let header = Setting::new(rule_title(rule, state))
            .subtitle(rule_summary(rule))
            .control(edit)
            .build(state);
        if open {
            let mut rows = vec![header];
            rows.extend(rule_editor(at, rule, layout, state, width, ctx));
            page.push(group("", rows, state));
        } else {
            listed.push(header);
        }
    }

    // Every app, or any with a window open now.
    let mut open: Vec<&str> = state
        .windows
        .iter()
        .filter_map(|w| w.app_id.as_deref())
        .filter(|id| !id.is_empty())
        .collect();
    open.sort_unstable();
    open.dedup();
    let options = std::iter::once("")
        .chain(open)
        .map(|id| {
            let mut next = layout.clone();
            next.rules.push(Rule {
                app_id: id.to_owned(),
                // "All apps" is most often meant for the tiled ones.
                scope: if id.is_empty() {
                    Scope::Tiled
                } else {
                    Scope::All
                },
                ..Rule::default()
            });
            let label = if id.is_empty() {
                "All apps".to_owned()
            } else {
                app_name(&state.apps, id)
            };
            (label, false, SettingsMsg::Layout(Box::new(next)))
        })
        .collect();
    listed.push(picker_row(
        "Add window rule",
        "Choose",
        settings.list == Some(OpenList::Pick(Picking::Rule)),
        Picking::Rule,
        options,
        state,
        ctx,
    ));
    // The one being edited comes after the list.
    page.insert(0, group("Window rules", listed, state));
    page
}

fn rule_editor(
    at: usize,
    rule: &Rule,
    layout: &Layout,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let change = |edit: &dyn Fn(&mut Rule)| {
        let mut next = layout.clone();
        edit(&mut next.rules[at]);
        SettingsMsg::Layout(Box::new(next))
    };
    let scopes = [
        ("All", Scope::All),
        ("Tiled", Scope::Tiled),
        ("Floating", Scope::Floating),
    ]
    .map(|(label, scope)| {
        let to = change(&|r| r.scope = scope);
        (label.to_owned(), rule.scope == scope, to)
    });
    let opens = [
        ("As usual", Opens::AsUsual),
        ("Floating", Opens::Floating),
        ("Maximized", Opens::Maximized),
        ("Fullscreen", Opens::Fullscreen),
    ]
    .map(|(label, opens)| {
        let to = change(&|r| r.opens = opens);
        (label.to_owned(), rule.opens == opens, to)
    });
    let columns = [
        ("As usual", None),
        ("⅓", Some(Column::Third)),
        ("½", Some(Column::Half)),
        ("⅔", Some(Column::TwoThirds)),
        ("Full", Some(Column::Full)),
    ]
    .map(|(label, column)| {
        let to = change(&|r| r.column = column);
        (label.to_owned(), rule.column == column, to)
    });
    let opacities = [None, Some(100), Some(95), Some(90), Some(80)].map(|opacity| {
        let label = opacity.map_or_else(|| "As usual".to_owned(), |p| format!("{p}%"));
        let to = change(&|r| r.opacity = opacity);
        (label, rule.opacity == opacity, to)
    });

    let own_radius = rule.radius.is_some();
    let to = change(&|r| r.radius = (!own_radius).then_some(0));
    let mut rows = vec![
        Setting::new("Windows")
            .below(choice(&format!("rule-{at}-scope"), scopes, state))
            .build(state),
        Setting::new("Open")
            .below(choice(&format!("rule-{at}-opens"), opens, state))
            .build(state),
        Setting::new("Width")
            .below(choice(&format!("rule-{at}-width"), columns, state))
            .build(state),
        Setting::new("Opacity")
            .below(choice(&format!("rule-{at}-opacity"), opacities, state))
            .build(state),
        Setting::new("Own corner radius")
            .control(flip(
                &format!("rule-{at}-radius"),
                own_radius,
                to,
                state,
                ctx,
            ))
            .build(state),
    ];
    if let Some(radius) = rule.radius {
        let held = layout.clone();
        let control = slider(
            NodeKey::named(&format!("rule-{at}-radius-px")),
            f32::from(radius.min(32)) / 32.0,
            width - 2.0 * m::ROW_PAD,
            SliderOptions::default(),
            &state.theme,
            ctx.interaction,
            ctx.anim,
            move |v| {
                let mut next = held.clone();
                next.rules[at].radius = Some((v.clamp(0.0, 1.0) * 32.0).round() as u16);
                ShellMessage::Settings(SettingsMsg::Layout(Box::new(next)))
            },
        );
        rows.push(
            Setting::new("Corner radius")
                .subtitle(format!("{radius} px"))
                .below(control)
                .build(state),
        );
    }
    let (blur, hidden) = (rule.blur, rule.hidden);
    let to = change(&|r| r.blur = !blur);
    rows.push(
        Setting::new("Blur behind")
            .control(flip(&format!("rule-{at}-blur"), blur, to, state, ctx))
            .build(state),
    );
    let to = change(&|r| r.hidden = !hidden);
    rows.push(
        Setting::new("Hide from screen sharing")
            .control(flip(&format!("rule-{at}-hidden"), hidden, to, state, ctx))
            .build(state),
    );
    let mut without = layout.clone();
    without.rules.remove(at);
    let remove = small(
        &format!("settings-rule-remove-{at}"),
        "Remove",
        SettingsMsg::Layout(Box::new(without)),
        state,
        ctx,
    );
    rows.push(
        Setting::new("Remove this rule")
            .control(remove)
            .build(state),
    );
    rows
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
    let toggle = small(
        &key,
        label,
        SettingsMsg::Toggle(OpenList::Pick(which)),
        state,
        ctx,
    );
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
        settings.list == Some(OpenList::Pick(Picking::Autostart)),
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
                state.prefs.auto_lock,
                set(Privacy::AutoLock(!state.prefs.auto_lock)),
                state,
                ctx,
            ))
            .build(state),
    ];
    if state.prefs.auto_lock {
        let delays = LOCK_DELAYS.map(|seconds| {
            let label = match seconds {
                0 => "Instant".to_owned(),
                s if s < 60 => format!("{s} s"),
                s => format!("{} min", s / 60),
            };
            let to = set(Privacy::LockDelay(seconds));
            (label, state.prefs.lock_delay == seconds, to)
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
                state.prefs.lock_on_suspend,
                set(Privacy::LockOnSuspend(!state.prefs.lock_on_suspend)),
                state,
                ctx,
            ))
            .build(state),
    );
    vec![group("Screen lock", lock, state), purge(state, ctx)]
}

/// GNOME's Trash & Temporary Files, done by the shell's housekeeping.
fn purge(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let set = |choice| SettingsMsg::Privacy(choice);
    let held = state.prefs.purge;
    let mut rows = vec![
        Setting::new("Empty trash automatically")
            .glyph(Icon::DeleteSweep)
            .subtitle("Trash can hold personal or sensitive files")
            .control(flip(
                "settings-purge-trash",
                held.trash,
                set(Privacy::EmptyTrash(!held.trash)),
                state,
                ctx,
            ))
            .build(state),
        Setting::new("Delete temporary files automatically")
            .control(flip(
                "settings-purge-temp",
                held.temp,
                set(Privacy::DeleteTempFiles(!held.temp)),
                state,
                ctx,
            ))
            .build(state),
    ];
    if held.trash || held.temp {
        let ages = PURGE_DAYS.map(|days| {
            let label = match days {
                0 => "1 hour".to_owned(),
                1 => "1 day".to_owned(),
                d => format!("{d} days"),
            };
            (
                label,
                held.after_days == days,
                set(Privacy::DeleteAfter(days)),
            )
        });
        rows.push(
            Setting::new("Delete after")
                .below(choice("settings-purge-after", ages, state))
                .build(state),
        );
    }
    group("Trash & temporary files", rows, state)
}
