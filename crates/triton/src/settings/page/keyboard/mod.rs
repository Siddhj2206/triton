//! Drawing the Keyboard page.

pub(crate) mod draft;

use crate::keyboard::{Change, Choice, DELAY_RANGE, Keyboard, MAX_LAYOUTS, RATE_RANGE, Rules};
use crate::keys::KeyPress;
use crate::settings::blocks::{Elements, Setting, group, picker, send, toggle};
use crate::settings::{KeyboardMsg, KeyboardPart, OpenList, SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, ListFill, SearchField, SearchMode, SliderOptions,
    button, icon_button, list_group, list_row, list_row_text, search_field, slider,
};

type Message = Element<ShellMessage>;

/// Matches listed under the search field.
const MATCHES: usize = 8;

fn msg(msg: KeyboardMsg) -> SettingsMsg {
    SettingsMsg::Keyboard(msg)
}

fn change(change: Change) -> SettingsMsg {
    msg(KeyboardMsg::Change(change))
}

fn small(
    key: &str,
    glyph: Icon,
    on: Change,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(key),
            icon: glyph,
            toggled: false,
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(send(change(on)))),
        },
    )
}

fn layouts(
    settings: &State,
    keyboard: &Keyboard,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let rules = Rules::system();
    let count = keyboard.layouts.len();
    let mut rows = Elements::new();
    for (i, layout) in keyboard.layouts.iter().enumerate() {
        let mut buttons = row().gap(m::HEADING_GAP);
        if i > 0 {
            let key = format!("settings-layout-up-{i}");
            buttons = buttons.child(small(&key, Icon::ExpandLess, Change::Raise(i), state, ctx));
        }
        if count > 1 {
            let key = format!("settings-layout-remove-{i}");
            buttons = buttons.child(small(&key, Icon::Close, Change::Remove(i), state, ctx));
        }
        let mut setting = Setting::new(rules.name(layout)).control(buttons);
        if i == 0 && count > 1 {
            setting = setting.subtitle("Default");
        }
        rows.push(setting.build(state));
    }
    if count < MAX_LAYOUTS {
        rows.push(add(settings, keyboard, state, ctx));
    }
    group("Layouts", rows, state)
}

/// The row that adds a layout, with its search.
fn add(
    settings: &State,
    keyboard: &Keyboard,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let draft = &settings.keyboard;
    let open = settings.list == Some(OpenList::Keyboard(KeyboardPart::AddLayout));
    let toggle = msg(KeyboardMsg::Open(KeyboardPart::AddLayout));
    let control = button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named("settings-layout-add"),
            label: if open { "Cancel" } else { "Add" }.to_owned(),
            tone: ButtonTone::Tonal,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(send(toggle))),
            ..Button::default()
        },
    );
    let mut setting = Setting::new("Add layout").control(control);
    if open {
        let theme = &state.theme;
        let field = search_field(
            theme,
            ctx.interaction,
            ctx.text,
            &draft.search,
            SearchField {
                key: NodeKey::named("settings-layout-search"),
                placeholder: "Language or country".to_owned(),
                mode: SearchMode::Search,
                keycap_hint: None,
                on_clear: None,
                on_event: Some(Box::new(|event: &InputEvent| {
                    let press = KeyPress::from_event(event)?;
                    let typed = msg(KeyboardMsg::Search(press));
                    Some(ShellMessage::Settings(typed))
                })),
            },
        );
        let mut below = col().gap(m::HEADING_GAP).child(field);
        let query = draft.search.value.trim();
        if !query.is_empty() {
            let found: Vec<Message> = Rules::system()
                .find(query)
                .filter(|(layout, _)| !keyboard.layouts.contains(layout))
                .take(MATCHES)
                .map(|(layout, name)| {
                    let key = format!("settings-layout-{}-{}", layout.code, layout.variant);
                    list_row(
                        NodeKey::named(&key),
                        ListFill::Raised,
                        false,
                        theme,
                        Some(ClickHandler::new(send(change(Change::Add(layout.clone()))))),
                        [list_row_text(name, None, false, theme)],
                    )
                })
                .collect();
            below = below.child(if found.is_empty() {
                text(
                    "No matching layouts",
                    TypeStyle::BODY_S,
                    theme.scheme.on_surface_variant,
                )
            } else {
                list_group(ListFill::Raised, theme, found)
            });
        }
        setting = setting.below(below);
    }
    setting.build(state)
}

fn choose(
    title: &str,
    choice: Choice,
    settings: &State,
    keyboard: &Keyboard,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let part = KeyboardPart::Choice(choice);
    let held = keyboard.chosen(choice);
    let options = choice
        .offered()
        .iter()
        .map(|&(option, label)| {
            let msg = change(Change::Option(choice, option));
            (label.to_owned(), option == held, msg)
        })
        .collect();
    picker(
        title,
        settings.list == Some(OpenList::Keyboard(part)),
        msg(KeyboardMsg::Open(part)),
        options,
        state,
        ctx,
    )
}

/// A slider over `range` (first, last, step).
#[allow(
    clippy::too_many_arguments,
    reason = "a page view takes the window context positionally, like a kit widget"
)]
fn stepped(
    key: &str,
    title: &str,
    value: u32,
    said: String,
    range: (u32, u32, u32),
    with: fn(u32) -> Change,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let (low, high, step) = range;
    let span = (high - low) as f32;
    let control = slider(
        NodeKey::named(key),
        value.saturating_sub(low).min(high - low) as f32 / span,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let steps = (v.clamp(0.0, 1.0) * span / step as f32).round() as u32;
            ShellMessage::Settings(change(with((low + steps * step).min(high))))
        },
    );
    Setting::new(title)
        .subtitle(said)
        .below(control)
        .build(state)
}

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let keyboard = Keyboard::of(&state.input, &state.system_layout);
    let mut page = Elements::new();
    if let Some(file) = &keyboard.keymap_file {
        let row = Setting::new("Using a custom keymap file")
            .glyph(Icon::Description)
            .subtitle(file.clone())
            .build(state);
        page.push(group("", [row], state));
    } else {
        page.push(layouts(settings, &keyboard, state, ctx));
        let mut rows = Elements::new();
        if keyboard.layouts.len() > 1 || !keyboard.chosen(Choice::Switching).is_empty() {
            let title = "Layout switching";
            rows.push(choose(
                title,
                Choice::Switching,
                settings,
                &keyboard,
                state,
                ctx,
            ));
        }
        for (title, choice) in [
            ("Compose key", Choice::Compose),
            ("Caps Lock key", Choice::CapsLock),
        ] {
            rows.push(choose(title, choice, settings, &keyboard, state, ctx));
        }
        page.push(group("Special keys", rows, state));
    }

    let delay = stepped(
        "settings-repeat-delay",
        "Repeat delay",
        keyboard.repeat_delay,
        format!("{} ms", keyboard.repeat_delay),
        DELAY_RANGE,
        Change::RepeatDelay,
        width,
        state,
        ctx,
    );
    let rate = stepped(
        "settings-repeat-rate",
        "Repeat rate",
        keyboard.repeat_rate,
        format!("{} per second", keyboard.repeat_rate),
        RATE_RANGE,
        Change::RepeatRate,
        width,
        state,
        ctx,
    );
    let on = keyboard.numlock;
    let numlock = send(change(Change::NumLock(!on)));
    let numlock = Setting::new("Num Lock on startup")
        .control(toggle("settings-numlock", on, numlock, state, ctx))
        .build(state);
    page.push(group("Typing", [delay, rate, numlock], state));
    page
}
