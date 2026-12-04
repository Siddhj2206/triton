//! Drawing the Printers page: GNOME's, smallest: each printer with its state,
//! its jobs and what can be done to it, then printers found on the network to
//! add without a driver.

use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, group, placeholder, send};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, ViewContext, row};
use triton_kit::{Button, ButtonSize, ButtonTone, button};
use triton_services::{Command, Printer, PrinterState};

type Message = Element<ShellMessage>;

fn small(
    key: &str,
    label: &str,
    tone: ButtonTone,
    command: Command,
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
            tone,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(send(SettingsMsg::Service(command)))),
            ..Button::default()
        },
    )
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} B"),
    }
}

/// What it is doing, where it is, and whether it is the default.
fn status(printer: &Printer) -> String {
    let mut words = vec![match (printer.state, &printer.reason) {
        (PrinterState::Idle, _) => "Ready".to_owned(),
        (PrinterState::Printing, _) => "Printing".to_owned(),
        (PrinterState::Stopped, Some(reason)) => format!("Stopped: {reason}"),
        (PrinterState::Stopped, None) => "Stopped".to_owned(),
    }];
    if !printer.accepting {
        words.push("Not taking jobs".to_owned());
    }
    if !printer.location.is_empty() {
        words.push(printer.location.clone());
    }
    if printer.default {
        words.push("Default".to_owned());
    }
    words.join(" · ")
}

fn printer(printer: &Printer, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let name = &printer.name;
    let title = if printer.description.is_empty() {
        name.clone()
    } else {
        printer.description.clone()
    };
    let stopped = printer.state == PrinterState::Stopped;
    let (label, pause) = if stopped {
        ("Resume", false)
    } else {
        ("Pause", true)
    };
    let mut actions = row().gap(m::HEADING_GAP);
    if !printer.default {
        actions = actions.child(small(
            &format!("settings-printer-default-{name}"),
            "Make default",
            ButtonTone::Tonal,
            Command::SetDefaultPrinter(name.clone()),
            state,
            ctx,
        ));
    }
    actions = actions
        .child(small(
            &format!("settings-printer-test-{name}"),
            "Test page",
            ButtonTone::Tonal,
            Command::PrintTestPage(name.clone()),
            state,
            ctx,
        ))
        .child(small(
            &format!("settings-printer-remove-{name}"),
            "Remove",
            ButtonTone::Outlined,
            Command::RemovePrinter(name.clone()),
            state,
            ctx,
        ));
    let mut rows = vec![
        Setting::new(title)
            .glyph(Icon::Print)
            .subtitle(status(printer))
            .control(small(
                &format!("settings-printer-pause-{name}"),
                label,
                ButtonTone::Tonal,
                Command::PausePrinter(name.clone(), pause),
                state,
                ctx,
            ))
            .below(actions)
            .build(state),
    ];
    for job in &printer.jobs {
        let row = Setting::new(format!("Job {}", job.id))
            .subtitle(format!("{} · {}", job.owner, size(job.size)))
            .control(small(
                &format!("settings-job-cancel-{}", job.id),
                "Cancel",
                ButtonTone::Tonal,
                Command::CancelPrintJob(job.id),
                state,
                ctx,
            ));
        rows.push(row.build(state));
    }
    rows
}

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let Some(printers) = &state.system.printers else {
        return placeholder(Icon::Print, "Printing is not running", state);
    };
    let mut page = Elements::new();
    if printers.list.is_empty() {
        let none = Setting::new("No printers")
            .glyph(Icon::Print)
            .subtitle("Add one found on the network below")
            .build(state);
        page.push(group("Printers", [none], state));
    }
    for each in &printers.list {
        let rows = printer(each, state, ctx);
        page.push(group("", rows, state));
    }

    let (label, subtitle) = if printers.searching {
        ("Searching…", "Listening for printers on the network")
    } else {
        ("Search", "Printers that need no driver")
    };
    let mut add = vec![
        Setting::new("Find printers")
            .subtitle(subtitle)
            .control(small(
                "settings-printers-find",
                label,
                ButtonTone::Filled,
                Command::FindPrinters,
                state,
                ctx,
            ))
            .build(state),
    ];
    match &printers.found {
        Some(found) if found.is_empty() && !printers.searching => {
            add.push(Setting::new("Nothing found").build(state));
        }
        Some(found) => {
            for printer in found {
                let mut row = Setting::new(printer.info.clone()).glyph(Icon::Print);
                if let Some(model) = &printer.model {
                    row = row.subtitle(model.clone());
                }
                let to = Command::AddPrinter {
                    uri: printer.uri.clone(),
                    info: printer.info.clone(),
                };
                let key = format!("settings-printer-add-{}", printer.uri);
                row = row.control(small(&key, "Add", ButtonTone::Tonal, to, state, ctx));
                add.push(row.build(state));
            }
        }
        None => {}
    }
    page.push(group("Add a printer", add, state));
    page
}
