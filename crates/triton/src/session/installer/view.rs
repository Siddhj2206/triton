//! View for `triton installer` using Triton's two-pane Material 3 Futura
//! window grammar (`nav_item` rail, `page_heading`, `section`, `list_group`,
//! `list_row_text`, `tag`, `switch`, `wavy_progress`).

use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::{TypeStyle, Weight};
use triton_engine::ui::ClickHandler;
use triton_engine::{Edges, Element, FontSpec, NodeKey, ViewContext, box_, col, icon, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CapsHint, IconButton, ListFill, PasswordField, PasswordStatus,
    PasswordStyle, PillStatus, Progress, SectionStyle, TagSize, TextInput, button, card,
    icon_button, list_group, list_row, list_row_text, password_field, row_inks, section,
    section_header, switch, tag, text_input, wavy_progress,
};

use super::{InstallerApp, InstallerMsg, Step, confirm_key, hostname_key, passphrase_key};
use crate::keys::KeyPress;
use crate::session::face::rgba;
use crate::session::setup::{
    self, BannerTone, PartitionSlice, RAIL_WIDTH, SHEET_WIDTH, STAGE_PAD_X, SetupPower, SetupShell,
    SliceTone, StepRailItem, format_bytes, info_banner, partition_bar, strength_meter,
};

type Part = Element<InstallerMsg>;

pub(super) fn screen(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let os = &app.os_name;
    let (title, subtitle) = match &app.step {
        Step::Disk => (
            format!("Install {os}"),
            "Choose a drive. Everything on it will be erased.",
        ),
        Step::Encryption => (
            "Encryption & review".to_owned(),
            "Optionally lock the drive with a passphrase, then confirm.",
        ),
        Step::Progress => (
            format!("Installing {os}"),
            "Writing the system image. Do not turn off this device.",
        ),
        Step::Complete { .. } => (
            "Installed".to_owned(),
            "Remove the installation media and restart.",
        ),
    };

    let rail = vec![
        StepRailItem {
            key: NodeKey::named("installer-rail-disk"),
            icon: Icon::HardDrive,
            label: "Target drive",
            selected: matches!(app.step, Step::Disk),
            done: !matches!(app.step, Step::Disk),
            detail: app.selected().map(|d| format_bytes(d.size_bytes)),
            on_click: matches!(app.step, Step::Encryption)
                .then(|| ClickHandler::new(|| InstallerMsg::Back)),
        },
        StepRailItem {
            key: NodeKey::named("installer-rail-encryption"),
            icon: Icon::Lock,
            label: "Encryption",
            selected: matches!(app.step, Step::Encryption),
            done: matches!(app.step, Step::Progress | Step::Complete { .. }),
            detail: app.encrypt.then(|| "LUKS2".to_owned()),
            on_click: None,
        },
        StepRailItem {
            key: NodeKey::named("installer-rail-install"),
            icon: Icon::Download,
            label: "Install",
            selected: matches!(app.step, Step::Progress | Step::Complete { .. }),
            done: matches!(app.step, Step::Complete { .. }),
            detail: matches!(app.step, Step::Progress).then(|| format!("{}%", app.percent)),
            on_click: None,
        },
    ];

    let body = match &app.step {
        Step::Disk => disk_step(app, ctx),
        Step::Encryption => encryption_step(app, ctx),
        Step::Progress => progress_step(app, ctx),
        Step::Complete {
            disk,
            encrypted,
            wifi_profiles_copied,
        } => complete_step(app, disk, *encrypted, *wifi_profiles_copied),
    };

    let (footer_left, footer_right) = footer_buttons(app, ctx);

    setup::setup_screen(
        &app.theme,
        &app.backdrop,
        ctx,
        SetupShell {
            root_key: "triton-installer",
            os_name: os,
            brand_tag: "Live installer",
            mock: app.mock,
            rail,
            title: &title,
            subtitle,
            error: app.error.as_deref(),
            power: Some(SetupPower {
                open: app.power_open,
                on_toggle: InstallerMsg::PowerMenu,
                on_close: InstallerMsg::CloseMenus,
                on_restart: InstallerMsg::Restart,
                on_shutdown: InstallerMsg::ShutDown,
            }),
            on_key: Box::new(InstallerMsg::Key),
            body,
            footer_left,
            footer_right,
        },
    )
}

fn disk_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let stage_w = SHEET_WIDTH - RAIL_WIDTH - STAGE_PAD_X * 2.0;

    let disks_body = if app.loading_disks {
        card(&app.theme)
            .w_full()
            .py(24.0)
            .gap(12.0)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("installer-disks-loading"),
                (stage_w * 0.5).max(180.0),
                4.0,
                Progress::Indeterminate,
                &app.theme,
                ctx.anim,
            ))
            .child(text(
                "Scanning storage devices…",
                FontSpec::from_type_style(TypeStyle::BODY_M),
                rgba(s.on_surface_variant),
            ))
    } else if app.disks.is_empty() {
        info_banner(
            &app.theme,
            Icon::Warning,
            BannerTone::Warning,
            "No eligible installation drives found",
            Some("Connect a drive and click Rescan."),
        )
    } else {
        let rows = app.disks.iter().enumerate().map(|(idx, disk)| {
            let selected = app.selected_disk == Some(idx);
            let name = if disk.model.trim().is_empty() {
                disk.name.clone()
            } else {
                disk.model.clone()
            };
            let media = if disk.rotational { "HDD" } else { "SSD" };
            let transport = disk.transport.trim().to_uppercase();
            let parts = match disk.partitions.len() {
                0 => "Empty".to_owned(),
                1 => "1 partition".to_owned(),
                n => format!("{n} partitions"),
            };
            let detail = format!("{} · {}", disk.path, parts);
            let (fg, _) = row_inks(selected, &app.theme);
            let mut row_items: Vec<Part> = vec![
                icon(
                    Icon::HardDrive,
                    if selected {
                        IconStyle::Filled
                    } else {
                        IconStyle::Outlined
                    },
                    SIZE.icon_m,
                    fg,
                ),
                list_row_text(&name, Some(&detail), selected, &app.theme),
            ];
            if disk.removable {
                row_items.push(tag(
                    "USB",
                    None,
                    PillStatus::Attention,
                    TagSize::S,
                    &app.theme,
                ));
            }
            if !transport.is_empty() {
                row_items.push(tag(
                    &transport,
                    None,
                    if selected {
                        PillStatus::Primary
                    } else {
                        PillStatus::Neutral
                    },
                    TagSize::S,
                    &app.theme,
                ));
            }
            row_items.push(tag(
                media,
                None,
                PillStatus::Neutral,
                TagSize::S,
                &app.theme,
            ));
            row_items.push(text(
                format_bytes(disk.size_bytes),
                FontSpec::from_type_style(TypeStyle::TITLE_M).weight(Weight::Semibold),
                fg,
            ));
            row_items.push(if selected {
                icon(
                    Icon::CheckCircle,
                    IconStyle::Filled,
                    SIZE.icon_m,
                    rgba(s.primary),
                )
            } else {
                box_().size(SIZE.icon_m, SIZE.icon_m)
            });
            list_row(
                NodeKey::named(&format!("installer-disk-row-{idx}")),
                ListFill::Container,
                selected,
                &app.theme,
                Some(ClickHandler::new(move || InstallerMsg::SelectDisk(idx))),
                row_items,
            )
        });
        list_group(ListFill::Container, &app.theme, rows)
    };

    let drives_header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(section_header("Drives", SectionStyle::Group, &app.theme))
        .child(icon_button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            IconButton {
                key: NodeKey::named("installer-refresh-disks"),
                icon: Icon::Sync,
                tone: ButtonTone::Neutral,
                size: ButtonSize::S,
                disabled: app.loading_disks,
                on_click: Some(ClickHandler::new(|| InstallerMsg::RefreshDisks)),
                ..IconButton::default()
            },
        ));

    let mut host_body = col().w_full().gap(6.0).child(text_input(
        &app.theme,
        ctx.interaction,
        ctx.text,
        &app.hostname,
        TextInput {
            key: hostname_key(),
            placeholder: "mercury".to_owned(),
            lead_icon: Some(Icon::LaptopMac),
            on_event: Some(Box::new(|ev| {
                KeyPress::from_event(ev).map(InstallerMsg::HostnameKey)
            })),
            ..TextInput::default()
        },
    ));
    if !app.hostname_valid() {
        host_body = host_body.child(text(
            "Use letters, numbers, and hyphens only (cannot start or end with a hyphen).",
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.error),
        ));
    }

    let mut content = col().w_full().gap(20.0).child(
        col()
            .w_full()
            .gap(triton_kit::metric::section::GAP)
            .child(drives_header)
            .child(disks_body),
    );

    if let Some(disk) = app.selected() {
        let slices = existing_slices(disk);
        content = content.child(section(
            "On this drive",
            SectionStyle::Group,
            card(&app.theme)
                .w_full()
                .child(partition_bar(&app.theme, &slices, disk.size_bytes)),
            &app.theme,
        ));
    }

    content.child(section(
        "Device name",
        SectionStyle::Group,
        host_body,
        &app.theme,
    ))
}

fn existing_slices(disk: &triton_services::mercury::DiskInfo) -> Vec<PartitionSlice> {
    let tones = [
        SliceTone::Secondary,
        SliceTone::Tertiary,
        SliceTone::Primary,
        SliceTone::Neutral,
    ];
    disk.partitions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let label = match (p.label.as_deref(), p.fstype.as_deref()) {
                (Some(lbl), Some(fs)) if !lbl.is_empty() => format!("{lbl} ({fs})"),
                (_, Some(fs)) if !fs.is_empty() => fs.to_owned(),
                _ => p.path.rsplit('/').next().unwrap_or(&p.path).to_owned(),
            };
            PartitionSlice {
                label,
                bytes: p.size_bytes,
                tone: tones[i % tones.len()],
            }
        })
        .collect()
}

/// Real `mercury-install` 2-partition GPT layout: 2048 MiB FAT32 ESP + Btrfs root.
fn planned_slices(total_bytes: u64, encrypt: bool) -> Vec<PartitionSlice> {
    let efi: u64 = 2048 * 1024 * 1024;
    let root = total_bytes.saturating_sub(efi);
    vec![
        PartitionSlice {
            label: "EFI".to_owned(),
            bytes: efi,
            tone: SliceTone::Tertiary,
        },
        PartitionSlice {
            label: if encrypt {
                "Root (LUKS2 + Btrfs)"
            } else {
                "Root (Btrfs)"
            }
            .to_owned(),
            bytes: root,
            tone: SliceTone::Primary,
        },
    ]
}

fn encryption_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut body = col().w_full().gap(18.0);

    let toggle_row = list_row(
        NodeKey::named("installer-encrypt-row"),
        ListFill::Container,
        false,
        &app.theme,
        Some(ClickHandler::new(|| InstallerMsg::ToggleEncrypt)),
        [
            icon(
                Icon::Lock,
                if app.encrypt {
                    IconStyle::Filled
                } else {
                    IconStyle::Outlined
                },
                SIZE.icon_m,
                if app.encrypt {
                    rgba(s.primary)
                } else {
                    rgba(s.on_surface_variant)
                },
            ),
            list_row_text(
                "Encrypt with LUKS2",
                Some(
                    "Requires a passphrase at startup. TPM2 auto-unlock can be set up on first boot.",
                ),
                false,
                &app.theme,
            ),
            switch(
                NodeKey::named("installer-encrypt-switch"),
                app.encrypt,
                false,
                &app.theme,
                ctx.interaction,
                ctx.anim,
                || InstallerMsg::ToggleEncrypt,
            ),
        ],
    );
    body = body.child(section(
        "Disk encryption",
        SectionStyle::Group,
        list_group(ListFill::Container, &app.theme, [toggle_row]),
        &app.theme,
    ));

    if app.encrypt {
        let issue = app.passphrase_issue();
        let status = if issue.is_some() && !app.confirm.value.is_empty() {
            PasswordStatus::Wrong
        } else {
            PasswordStatus::Idle
        };
        let mut fields = col()
            .w_full()
            .gap(10.0)
            .child(password_field(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
                &app.passphrase,
                PasswordField {
                    key: passphrase_key(),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Encryption passphrase".to_owned(),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| InstallerMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(InstallerMsg::PassphraseKey)
                    })),
                    ..PasswordField::default()
                },
            ))
            .child(password_field(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                ctx.text,
                &app.confirm,
                PasswordField {
                    key: confirm_key(),
                    style: PasswordStyle::Field,
                    status,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Confirm passphrase".to_owned(),
                    revealed: app.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| InstallerMsg::ToggleReveal)),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev).map(InstallerMsg::ConfirmKey)
                    })),
                    ..PasswordField::default()
                },
            ));
        if !app.passphrase.value.is_empty() {
            fields = fields.child(strength_meter(&app.theme, &app.passphrase.value));
        }
        if let Some(msg) = issue
            && (!app.passphrase.value.is_empty() || !app.confirm.value.is_empty())
        {
            fields = fields.child(text(
                msg.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_S),
                rgba(s.error),
            ));
        }
        fields = fields.child(text(
            "If you lose this passphrase and do not enroll TPM2 on first boot, data on the drive cannot be recovered.",
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        ));
        body = body.child(section(
            "Passphrase",
            SectionStyle::Group,
            fields,
            &app.theme,
        ));
    }

    if let Some(disk) = app.selected() {
        let planned = planned_slices(disk.size_bytes, app.encrypt);
        let model = if disk.model.trim().is_empty() {
            disk.name.as_str()
        } else {
            disk.model.as_str()
        };
        let host = if app.hostname.value.trim().is_empty() {
            "mercury"
        } else {
            app.hostname.value.trim()
        };
        let enc_label = if app.encrypt {
            "LUKS2 encrypted"
        } else {
            "Unencrypted"
        };
        let detail = format!(
            "{} ({}, {}) · Hostname: {} · {}",
            model,
            disk.path,
            format_bytes(disk.size_bytes),
            host,
            enc_label
        );
        let confirm_row = list_row(
            NodeKey::named("installer-confirm-erase-row"),
            ListFill::Container,
            false,
            &app.theme,
            Some(ClickHandler::new(|| InstallerMsg::ToggleConfirmErase)),
            [
                icon(
                    Icon::Warning,
                    if app.confirm_erase {
                        IconStyle::Filled
                    } else {
                        IconStyle::Outlined
                    },
                    SIZE.icon_m,
                    rgba(s.error),
                ),
                list_row_text(
                    &format!("Erase {} and install {}", disk.path, app.os_name),
                    Some(
                        "All existing partitions and files on this drive will be permanently lost.",
                    ),
                    false,
                    &app.theme,
                ),
                switch(
                    NodeKey::named("installer-confirm-erase-switch"),
                    app.confirm_erase,
                    false,
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    || InstallerMsg::ToggleConfirmErase,
                ),
            ],
        );
        body = body
            .child(section(
                "Planned layout",
                SectionStyle::Group,
                card(&app.theme)
                    .w_full()
                    .gap(10.0)
                    .child(partition_bar(&app.theme, &planned, disk.size_bytes))
                    .child(text(
                        detail,
                        FontSpec::from_type_style(TypeStyle::BODY_S),
                        rgba(s.on_surface_variant),
                    )),
                &app.theme,
            ))
            .child(list_group(ListFill::Container, &app.theme, [confirm_row]));
    }

    body
}

fn progress_step(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let bar_w = (SHEET_WIDTH - RAIL_WIDTH - STAGE_PAD_X * 2.0 - 40.0).max(240.0);
    let progress = if app.percent == 0 && app.installing {
        Progress::Indeterminate
    } else {
        Progress::Determinate(f32::from(app.percent) / 100.0)
    };

    let mut ordered_stages: Vec<(&str, &str)> = vec![
        ("validate", "Check target disk"),
        ("partition", "Partition disk"),
    ];
    if app.encrypt {
        ordered_stages.push(("encrypt", "Set up LUKS2 encryption"));
    }
    ordered_stages.extend([
        ("format", "Format EFI and Btrfs"),
        ("mount", "Mount filesystems"),
        ("install", "Write system image"),
        ("configure", "Apply system settings"),
        ("finalize", "Sync and unmount"),
    ]);

    let active_idx = ordered_stages.iter().position(|(id, _)| *id == app.stage);
    let active_label = active_idx
        .and_then(|idx| ordered_stages.get(idx))
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_else(|| {
            if app.stage.is_empty() {
                "Starting".to_owned()
            } else {
                app.stage.replace('_', " ")
            }
        });

    let top_card = card(&app.theme)
        .w_full()
        .gap(16.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(tag(
                    &active_label,
                    Some(Icon::Download),
                    PillStatus::Primary,
                    TagSize::M,
                    &app.theme,
                ))
                .child(text(
                    format!("{}%", app.percent),
                    FontSpec::from_type_style(TypeStyle::HEADLINE_L).weight(Weight::Semibold),
                    rgba(s.primary),
                )),
        )
        .child(wavy_progress(
            NodeKey::named("installer-progress-bar"),
            bar_w,
            5.0,
            progress,
            &app.theme,
            ctx.anim,
        ))
        .child(text(
            app.status_message.clone(),
            FontSpec::from_type_style(TypeStyle::BODY_M),
            rgba(s.on_surface_variant),
        ));

    let stage_rows = ordered_stages.iter().enumerate().map(|(idx, (id, label))| {
        let done = active_idx.is_some_and(|a| idx < a) || (!app.installing && app.percent >= 100);
        let active = app.installing && active_idx == Some(idx);
        let (glyph, style, color, weight) = if done {
            (
                Icon::CheckCircle,
                IconStyle::Filled,
                rgba(s.primary),
                Weight::Normal,
            )
        } else if active {
            (
                Icon::ProgressActivity,
                IconStyle::Outlined,
                rgba(s.primary),
                Weight::Semibold,
            )
        } else {
            (
                Icon::FiberManualRecord,
                IconStyle::Filled,
                rgba(s.on_surface_variant).with_alpha(0.45),
                Weight::Normal,
            )
        };
        let glyph_size = if done || active { 18.0 } else { 8.0 };
        let label_ink = if done || active {
            rgba(s.on_surface)
        } else {
            rgba(s.on_surface_variant)
        };
        list_row(
            NodeKey::named(&format!("installer-stage-{id}")),
            ListFill::Container,
            active,
            &app.theme,
            None,
            [
                box_()
                    .size(20.0, 20.0)
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, style, glyph_size, color)),
                text(
                    (*label).to_owned(),
                    FontSpec::from_type_style(TypeStyle::BODY_M).weight(weight),
                    label_ink,
                ),
            ],
        )
    });

    col().w_full().gap(16.0).child(top_card).child(section(
        "Progress",
        SectionStyle::Group,
        list_group(ListFill::Container, &app.theme, stage_rows),
        &app.theme,
    ))
}

fn complete_step(
    app: &InstallerApp,
    disk: &str,
    encrypted: bool,
    wifi_profiles_copied: usize,
) -> Part {
    let s = &app.theme.scheme;
    let mut rows = vec![
        summary_row(&app.theme, "disk", Icon::HardDrive, "Installed to", disk),
        summary_row(
            &app.theme,
            "enc",
            Icon::Lock,
            "Disk encryption",
            if encrypted {
                "Enabled (LUKS2)"
            } else {
                "Not enabled"
            },
        ),
    ];
    if wifi_profiles_copied > 0 {
        let label = if wifi_profiles_copied == 1 {
            "1 Wi-Fi network carried over".to_owned()
        } else {
            format!("{wifi_profiles_copied} Wi-Fi networks carried over")
        };
        rows.push(summary_row(
            &app.theme,
            "wifi",
            Icon::Wifi,
            "Network",
            &label,
        ));
    }

    col()
        .w_full()
        .gap(16.0)
        .child(section(
            "Summary",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, rows),
            &app.theme,
        ))
        .child(
            box_()
                .w_full()
                .p(Edges::xy(14.0, 12.0))
                .rounded(RADII.lg)
                .smoothing(CORNER_SMOOTHING)
                .bg(rgba(s.surface_container_low))
                .child(text(
                    format!(
                        "On first boot, {} will walk you through creating your account and optional security settings.",
                        app.os_name
                    ),
                    FontSpec::from_type_style(TypeStyle::BODY_S),
                    rgba(s.on_surface_variant),
                )),
        )
}

fn summary_row(
    theme: &triton_kit::Theme,
    id: &str,
    line_icon: Icon,
    label: &str,
    value: &str,
) -> Part {
    let s = &theme.scheme;
    list_row(
        NodeKey::named(&format!("installer-summary-{id}")),
        ListFill::Container,
        false,
        theme,
        None,
        [
            icon(line_icon, IconStyle::Outlined, SIZE.icon_m, rgba(s.primary)),
            list_row_text(label, None, false, theme),
            text(
                value.to_owned(),
                FontSpec::from_type_style(TypeStyle::BODY_M).weight(Weight::Medium),
                rgba(s.on_surface),
            ),
        ],
    )
}

fn footer_buttons(app: &InstallerApp, ctx: &mut ViewContext<'_>) -> (Vec<Part>, Vec<Part>) {
    match &app.step {
        Step::Disk => (
            Vec::new(),
            vec![button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("installer-next"),
                    label: "Continue".to_owned(),
                    trail_icon: Some(Icon::ArrowForward),
                    tone: ButtonTone::Filled,
                    size: ButtonSize::L,
                    disabled: !app.can_continue_disk(),
                    on_click: Some(ClickHandler::new(|| InstallerMsg::Next)),
                    ..Button::default()
                },
            )],
        ),
        Step::Encryption => (
            vec![button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("installer-back"),
                    label: "Back".to_owned(),
                    lead_icon: Some(Icon::ArrowBack),
                    tone: ButtonTone::Text,
                    size: ButtonSize::M,
                    on_click: Some(ClickHandler::new(|| InstallerMsg::Back)),
                    ..Button::default()
                },
            )],
            vec![button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("installer-start"),
                    label: "Erase & Install".to_owned(),
                    lead_icon: Some(Icon::Download),
                    tone: ButtonTone::Destructive,
                    size: ButtonSize::L,
                    disabled: !app.can_start_install(),
                    on_click: Some(ClickHandler::new(|| InstallerMsg::StartInstall)),
                    ..Button::default()
                },
            )],
        ),
        Step::Progress => {
            let left = if app.installing {
                Vec::new()
            } else {
                vec![button(
                    &app.theme,
                    ctx.interaction,
                    ctx.anim,
                    Button {
                        key: NodeKey::named("installer-retry-back"),
                        label: "Back".to_owned(),
                        lead_icon: Some(Icon::ArrowBack),
                        tone: ButtonTone::Tonal,
                        size: ButtonSize::M,
                        on_click: Some(ClickHandler::new(|| InstallerMsg::Back)),
                        ..Button::default()
                    },
                )]
            };
            (left, Vec::new())
        }
        Step::Complete { .. } => (
            Vec::new(),
            vec![button(
                &app.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named("installer-restart"),
                    label: if app.mock {
                        "Done".to_owned()
                    } else {
                        "Restart".to_owned()
                    },
                    lead_icon: Some(Icon::RestartAlt),
                    tone: ButtonTone::Filled,
                    size: ButtonSize::L,
                    on_click: Some(ClickHandler::new(|| InstallerMsg::Restart)),
                    ..Button::default()
                },
            )],
        ),
    }
}
