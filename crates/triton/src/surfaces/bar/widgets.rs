use super::*;
/// The wave identity button. It emits [`ShellMessage::LauncherClicked`].
pub(super) fn view_launcher_button(output_name: &str, theme: &Theme) -> Element<ShellMessage> {
    let bg = Rgba::from_color(theme.scheme.primary);
    let fg = Rgba::from_color(theme.scheme.on_primary);
    box_()
        .id(NodeKey::named(&format!("bar-launcher-{output_name}")))
        .size(metric::bar::ITEM, metric::bar::ITEM)
        .items_center()
        .justify_center()
        .wave()
        .bg(bg)
        .state_layers(bg, fg)
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::LauncherClicked)
        .child(icon(Icon::Apps, IconStyle::Outlined, SIZE.icon_m, fg))
}

pub(super) fn view_workspaces(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let mut workspaces: Vec<&WorkspaceInfo> = state
        .workspaces
        .iter()
        .filter(|w| w.output == output_name)
        .collect();
    workspaces.sort_by_key(|w| w.idx);

    let ring = match state.prefs.bar_mode {
        BarMode::Pinned => Rgba::from_color(Material::Mica.fill_adaptive(
            &theme.scheme,
            theme.variant,
            state.wallpaper.is_bright_backdrop(),
        )),
        BarMode::Autohide | BarMode::Hidden => theme.material_fill(Material::Glass),
    };

    let ws_strip_key = NodeKey::named(&format!("bar-workspaces-{output_name}"));
    let h = metric::bar::WORKSPACE;
    let mut buttons = Vec::with_capacity(workspaces.len());
    let mut active_target = None;
    let mut x = 0.0;
    for ws in workspaces {
        let label = ws.name.clone().unwrap_or_else(|| ws.idx.to_string());
        let named = label.chars().count() > 2;
        let ws_id = ws.id;
        let key = NodeKey::named(&format!("bar-ws-{output_name}-{ws_id}"));
        let m = ctx.anim.spring(
            key.child("pill morph"),
            f32::from(ws.is_active),
            Spring::SPATIAL_FAST,
        );
        let w = h + (metric::bar::WORKSPACE_ACTIVE - h) * m;

        let settled_min = if ws.is_active {
            metric::bar::WORKSPACE_ACTIVE
        } else {
            h
        };
        let settled_w = if named {
            let font = FontSpec::from(TypeStyle::WORKSPACE);
            let text_w = ctx.text.measure(&label, &font, None).width.ceil();
            (text_w + metric::bar::STATUS_PAD * 2.0)
                .clamp(settled_min, metric::bar::WORKSPACE_NAME_MAX)
        } else {
            settled_min
        };
        if ws.is_active {
            active_target = Some((x, settled_w));
        }
        x += settled_w + metric::bar::GAP;

        let fg_t = if ws.is_active {
            theme.scheme.on_primary
        } else {
            theme.scheme.on_surface_variant
        };
        let fg = ctx.anim.color(
            key.child("pill fg"),
            Rgba::from_color(fg_t),
            Spring::EFFECTS_FAST,
        );
        let pill = box_().id(key).h(h);
        let pill = if named {
            pill.min_w(w)
                .max_w(metric::bar::WORKSPACE_NAME_MAX)
                .px(metric::bar::STATUS_PAD)
                .flex_shrink(0.0)
        } else {
            pill.w(w)
        };
        let label = text(label, TypeStyle::WORKSPACE, fg);
        let mut el = pill
            .items_center()
            .justify_center()
            .pill(h)
            .bg(Rgba::TRANSPARENT)
            .state_layers(Rgba::TRANSPARENT, fg)
            .press_scale(triton_design::motion::PRESS_SCALE)
            .on_click(move || ShellMessage::FocusWorkspace(ws_id))
            .on_hover(move |inside| ShellMessage::Preview(PreviewMsg::Pill(ws_id, inside)))
            .child(if named {
                label.min_w(0.0).truncate()
            } else {
                label
            });
        if ws.is_urgent {
            el = badged(el, Badge::Dot(ring), theme);
        }
        buttons.push(el);
    }
    let indicator = active_target.map(|(target_x, target_w)| {
        let ind_x = ctx.anim.spring_px(
            ws_strip_key.child("active-x"),
            target_x,
            Spring::SPATIAL_FAST,
        );
        let ind_w = ctx.anim.spring_px(
            ws_strip_key.child("active-w"),
            target_w,
            Spring::SPATIAL_FAST,
        );
        box_()
            .id(NodeKey::named(&format!("bar-ws-indicator-{output_name}")))
            .absolute()
            .inset_xy(ind_x, 0.0)
            .w(ind_w)
            .h(h)
            .pill(h)
            .bg(Rgba::from_color(theme.scheme.primary))
    });

    // Paint the shared indicator behind the buttons. The wheel walks the strip.
    row()
        .id(ws_strip_key)
        .h(h)
        .gap(metric::bar::GAP)
        .items_center()
        .on_scroll(|delta| Some(ShellMessage::ScrollWorkspaces(delta.dy)))
        .child_opt(indicator)
        .children(buttons)
}

/// Whether the centre panel on this output is showing `view`.
pub(crate) fn centre_shows(state: &ShellState, output_name: &str, view: CentreView) -> bool {
    state.panel.as_ref().is_some_and(|p| {
        p.is_open()
            && p.output == output_name
            && matches!(&p.view, PanelView::Centre(open) if open.view == view)
    })
}

/// The sky and the temperature, which open the weather view; with no place
/// set, the way to set one. Nothing before the first reading.
pub(super) fn view_weather(
    output_name: &str,
    state: &ShellState,
    at: Timestamp,
) -> Option<Element<ShellMessage>> {
    if !state.weather.show {
        return None;
    }
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let lit = centre_shows(state, output_name, CentreView::Weather);
    let (fill, ink) = if lit {
        (
            Rgba::from_color(scheme.secondary_container),
            Rgba::from_color(scheme.on_secondary_container),
        )
    } else {
        (Rgba::TRANSPARENT, Rgba::from_color(scheme.on_surface))
    };
    let hover = if lit {
        fill.over(ink, STATE_LAYER.hover)
    } else {
        theme.veil()
    };
    let item = anchors(row(), PanelKind::Centre, output_name)
        .id(NodeKey::named(&format!("bar-weather-{output_name}")))
        .pill(metric::bar::ITEM)
        .bg(fill)
        .hover_bg(hover)
        .press_bg(theme.veil_hi())
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::Centre(CentreMsg::Island(CentreView::Weather)))
        .h(metric::bar::ITEM)
        .px(metric::bar::CLOCK_PAD)
        .gap(metric::weather::GAP)
        .items_center();
    let words = |text_of: String| text(text_of, FontSpec::from(TypeStyle::LABEL_L).tabular(), ink);
    if state.weather.place.is_none() && !state.weather.automatic {
        return Some(
            item.child(icon(
                Icon::LocationOff,
                IconStyle::Outlined,
                metric::weather::GLYPH,
                ink,
            ))
            .child(words("Set location".to_owned())),
        );
    }
    let held = state.system.weather.as_ref()?;
    let far = weather::imperial(state.weather.units, state.imperial);
    let (glyph, _) = weather::condition(held.now.code, held.now.day);
    let warning = weather::severe(held.now.code).then(|| {
        row()
            .size(metric::weather::GLYPH, metric::weather::GLYPH)
            .rounded(metric::weather::GLYPH * 0.5)
            .items_center()
            .justify_center()
            .bg(Rgba::from_color(scheme.tertiary_container))
            .child(icon(
                Icon::Warning,
                IconStyle::Filled,
                metric::weather::GLYPH - metric::weather::GAP,
                scheme.on_tertiary_container,
            ))
    });
    let dim = if weather::stale(held, at) {
        metric::weather::STALE
    } else {
        1.0
    };
    Some(
        item.opacity(dim)
            .child(icon(glyph, IconStyle::Filled, metric::weather::GLYPH, ink))
            .child(words(weather::degrees(held.now.temperature, far)))
            .child_opt(warning),
    )
}

/// Time and date on one baseline, one size, told apart by weight and tone. It
/// opens the calendar, and is lit while that is up.
pub(super) fn view_clock(
    clock: &Clock,
    output_name: &str,
    state: &ShellState,
    date: bool,
    now: Instant,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let scheme = &theme.scheme;
    let lit = centre_shows(state, output_name, CentreView::Calendar);
    let (fill, on, quiet) = if lit {
        let ink = Rgba::from_color(scheme.on_secondary_container);
        (Rgba::from_color(scheme.secondary_container), ink, ink)
    } else {
        (
            Rgba::TRANSPARENT,
            Rgba::from_color(scheme.on_surface),
            Rgba::from_color(scheme.on_surface_variant),
        )
    };
    let hover = if lit {
        fill.over(on, STATE_LAYER.hover)
    } else {
        theme.veil()
    };
    anchors(row(), PanelKind::Centre, output_name)
        .id(NodeKey::named(&format!("bar-clock-{output_name}")))
        .pill(metric::bar::ITEM)
        .bg(fill)
        .hover_bg(hover)
        .press_bg(theme.veil_hi())
        .press_scale(triton_design::motion::PRESS_SCALE)
        .on_click(|| ShellMessage::Centre(CentreMsg::Island(CentreView::Calendar)))
        .h(metric::bar::ITEM)
        .px(metric::bar::CLOCK_PAD)
        .gap(metric::bar::CLOCK_GAP)
        .items_center()
        .child(text(
            clock.format_time(now),
            FontSpec::from(TypeStyle::CLOCK).tabular(),
            on,
        ))
        .child_opt(date.then(|| {
            text(
                clock.format_date(now),
                FontSpec::from(TypeStyle::CLOCK_DATE).tabular(),
                quiet,
            )
        }))
}

fn battery_low(status: &StatusSummary) -> bool {
    !status.charging
        && status
            .battery_percent
            .is_some_and(|pct| f32::from(pct) <= metric::bar::LOW_BATTERY)
}

/// Blue is fine, warm wants attention, red is urgent.
fn pill_status_for(status: &StatusSummary) -> PillStatus {
    let low = battery_low(status);
    if low
        && status
            .battery_percent
            .is_some_and(|pct| f32::from(pct) <= metric::bar::CRITICAL_BATTERY)
    {
        PillStatus::Urgent
    } else if low || status.network == Some(NetworkGlyph::Offline) {
        PillStatus::Attention
    } else {
        PillStatus::Primary
    }
}

fn status_fg(status: PillStatus, theme: &Theme) -> Rgba {
    let color = match status {
        PillStatus::Primary => theme.scheme.on_primary_container,
        PillStatus::Attention => theme.scheme.on_tertiary_container,
        PillStatus::Urgent => theme.scheme.on_error_container,
        PillStatus::Neutral => theme.scheme.on_surface,
        PillStatus::Open => theme.scheme.on_primary,
    };
    Rgba::from_color(color)
}

pub(crate) fn volume_icon(percent: u8, muted: bool) -> Icon {
    if muted || percent == 0 {
        Icon::VolumeOff
    } else if percent < 40 {
        Icon::VolumeDown
    } else {
        Icon::VolumeUp
    }
}

pub(crate) fn battery_icon(percent: u8) -> Icon {
    const LEVELS: [Icon; 6] = [
        Icon::Battery1Bar,
        Icon::Battery2Bar,
        Icon::Battery3Bar,
        Icon::Battery4Bar,
        Icon::Battery5Bar,
        Icon::Battery6Bar,
    ];
    let sixths = (usize::from(percent.min(100)) * 6 + 50) / 100;
    LEVELS[sixths.clamp(1, LEVELS.len()) - 1]
}

/// Only what the machine has: link, sound and battery.
fn status_items(
    status: &StatusSummary,
    fg: Rgba,
    figure: bool,
    backlight: bool,
    text_engine: &mut triton_engine::TextEngine,
) -> Vec<Element<ShellMessage>> {
    let glyph = |g| icon(g, IconStyle::Filled, SIZE.icon_m, fg);
    let mut items = Vec::new();
    if let Some(network) = status.network {
        items.push(glyph(match network {
            NetworkGlyph::Wifi => Icon::Wifi,
            NetworkGlyph::Wired => Icon::Lan,
            NetworkGlyph::Offline => Icon::WifiOff,
        }));
    }
    if let Some((percent, muted)) = status.volume {
        items.push(glyph(volume_icon(percent, muted)));
    }
    if let Some(percent) = status.battery_percent {
        let battery = if status.charging {
            glyph(Icon::Bolt)
        } else if battery_low(status) {
            glyph(Icon::BatteryAlert)
        } else {
            glyph(battery_icon(percent))
        };
        let battery = row()
            .gap(SPACE[0])
            .items_center()
            .child(battery)
            .child_opt(figure.then(|| {
                // Room for "100%" from the start, so the pills beside it stay
                // put as the charge crosses 10% and 100%.
                let font = FontSpec::from(TypeStyle::LABEL_L).tabular();
                let widest = text_engine.measure("100%", &font, None).width.ceil();
                row()
                    .min_w(widest)
                    .justify_end()
                    .child(text(format!("{percent}%"), font, fg))
            }));
        // The screen's brightness, over the battery that it costs.
        items.push(if backlight {
            battery.on_scroll(|delta| Some(ShellMessage::ScrollBrightness(delta.dy)))
        } else {
            battery
        });
    }
    // The pill is also the way into Quick Settings, so it never vanishes.
    if items.is_empty() {
        items.push(glyph(Icon::Tune));
    }
    items
}

pub(super) fn view_status_pill(
    output_name: &str,
    state: &ShellState,
    status: &StatusSummary,
    figure: bool,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let tone = if is_open(state, output_name, PanelKind::QuickSettings) {
        PillStatus::Open
    } else {
        pill_status_for(status)
    };
    let pill = status_pill(
        NodeKey::named(&format!("bar-status-{output_name}")),
        tone,
        theme,
        ctx.anim,
        Some(ClickHandler::new(|| ShellMessage::StatusPillClicked)),
        status_items(
            status,
            status_fg(tone, theme),
            figure,
            state.system.brightness.is_some(),
            ctx.text,
        ),
    )
    .on_scroll(|delta| Some(ShellMessage::ScrollVolume(delta.dy)))
    .on_middle_click(|| ShellMessage::ToggleMute);
    anchors(pill, PanelKind::QuickSettings, output_name)
}

/// Which application has the microphone open.
/// Shown while anything captures the screen, with a way to end it where niri
/// has one.
pub(super) fn view_cast_chip(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.casts.is_empty() {
        return None;
    }
    let theme = &state.theme;
    let ink = status_fg(PillStatus::Urgent, theme);
    let stop = state.casts.iter().any(|c| c.stoppable).then(|| {
        let side = metric::bar::ITEM - 2.0 * metric::bar::PAD;
        box_()
            .id(NodeKey::named(&format!("bar-cast-stop-{output_name}")))
            .size(side, side)
            .items_center()
            .justify_center()
            .pill(side)
            .bg(ink.with_alpha(STATE_LAYER.press))
            .hover_bg(ink.with_alpha(STATE_LAYER.press + STATE_LAYER.hover))
            .on_click(|| ShellMessage::StopSharing)
            .child(icon(Icon::Stop, IconStyle::Filled, SIZE.icon_s, ink))
    });
    let stoppable = stop.is_some();
    let chip = status_pill(
        NodeKey::named(&format!("bar-cast-{output_name}")),
        PillStatus::Urgent,
        theme,
        ctx.anim,
        None,
        [
            icon(Icon::Videocam, IconStyle::Filled, SIZE.icon_s, ink),
            text("Screen shared", TypeStyle::LABEL_L, ink),
        ]
        .into_iter()
        .chain(stop),
    );
    // The stop button sits as far from the end as from the top and bottom.
    Some(if stoppable {
        chip.p(Edges::new(
            0.0,
            metric::bar::PAD,
            0.0,
            metric::bar::STATUS_PAD,
        ))
    } else {
        chip
    })
}

/// The camera streaming, or the location being read, as GNOME's privacy
/// indicators show them: one pill, named when there is one.
pub(super) fn view_privacy_chip(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let system = &state.system;
    let watching: Vec<(Icon, &str)> = [
        (system.camera_in_use, Icon::PhotoCamera, "Camera"),
        (system.location_in_use, Icon::NearMe, "Location"),
    ]
    .into_iter()
    .filter(|(on, ..)| *on)
    .map(|(_, glyph, name)| (glyph, name))
    .collect();
    if watching.is_empty() {
        return None;
    }
    let theme = &state.theme;
    let ink = status_fg(PillStatus::Attention, theme);
    let glyphs = watching
        .iter()
        .map(|(glyph, _)| icon(*glyph, IconStyle::Filled, SIZE.icon_s, ink));
    let name = match watching.as_slice() {
        [(_, name)] => Some(text((*name).to_owned(), TypeStyle::LABEL_L, ink)),
        _ => None,
    };
    Some(status_pill(
        NodeKey::named(&format!("bar-privacy-{output_name}")),
        PillStatus::Attention,
        theme,
        ctx.anim,
        None,
        glyphs.chain(name),
    ))
}

pub(super) fn view_mic_chip(
    output_name: &str,
    status: &StatusSummary,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    let (app, muted) = status.mic.as_ref()?;
    let ink = status_fg(PillStatus::Attention, theme);
    let glyph = if *muted { Icon::MicOff } else { Icon::Mic };
    Some(status_pill(
        NodeKey::named(&format!("bar-mic-{output_name}")),
        PillStatus::Attention,
        theme,
        ctx.anim,
        None,
        [
            icon(glyph, IconStyle::Filled, SIZE.icon_s, ink),
            // The app's name is for recognising it; a long one ends early
            // rather than pushing the readings off the bar.
            text(app.clone(), TypeStyle::LABEL_L, ink)
                .min_w(0.0)
                .max_w(metric::bar::CHIP_TEXT_MAX)
                .truncate(),
        ],
    ))
}

/// The background apps button, only while there are some.
/// The machine's readings the bar was asked to show, each with its glyph,
/// tinted once it passes a limit. A click opens their graphs under it.
/// The machine's readings, each its own pill (dux-shell's system monitor
/// widget): a glyph that warns past its limit, and figures that keep their
/// width. Each opens the shared popout on itself.
pub(super) fn view_stats_pills(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Vec<Element<ShellMessage>> {
    use crate::monitor::{self, Arrow, Level};
    let theme = &state.theme;
    let open = is_open(state, output_name, PanelKind::Stats);
    let font = FontSpec::from(TypeStyle::LABEL_L).tabular();
    let readings = monitor::bar_readings(state.prefs.bar_stats, state.system.stats.as_deref());
    readings
        .into_iter()
        .map(|(device, figures)| {
            let chosen = open && state.stats_view().is_some_and(|v| v.device == device);
            let tone = if chosen {
                PillStatus::Open
            } else {
                PillStatus::Neutral
            };
            let fg = status_fg(tone, theme);
            let items = figures.into_iter().enumerate().map(|(i, f)| {
                let glyph_color = if chosen {
                    fg
                } else {
                    match (f.level, f.arrow) {
                        (Level::Danger, _) => Rgba::from_color(theme.scheme.error),
                        (Level::Warn, _) => Rgba::from_color(theme.scheme.tertiary),
                        (_, Some(Arrow::Down)) => Rgba::from_color(theme.scheme.primary),
                        (_, Some(Arrow::Up)) => Rgba::from_color(theme.scheme.tertiary),
                        _ if i == 0 => fg,
                        _ => Rgba::from_color(theme.scheme.on_surface_variant),
                    }
                };
                let size = if i == 0 && f.arrow.is_none() {
                    SIZE.icon_m
                } else {
                    SIZE.icon_s
                };
                let widest = ctx.text.measure(f.widest, &font, None).width.ceil();
                row()
                    .gap(SPACE[0])
                    .items_center()
                    .child(icon(f.glyph, IconStyle::Filled, size, glyph_color))
                    .child(
                        row()
                            .min_w(widest)
                            .justify_end()
                            .child(text(f.text, font.clone(), fg)),
                    )
            });
            let pill = status_pill(
                NodeKey::named(&format!("bar-stats-{output_name}-{device:?}")),
                tone,
                theme,
                ctx.anim,
                Some(ClickHandler::new(move || {
                    ShellMessage::StatsClicked(device)
                })),
                items,
            );
            anchors(pill, PanelKind::Stats, output_name)
        })
        .collect()
}

pub(super) fn view_tray_button(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.system.tray.is_empty() {
        return None;
    }
    let open = is_open(state, output_name, PanelKind::Tray);
    let button = icon_button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("bar-tray-{output_name}")),
            icon: Icon::MoreHoriz,
            toggled: false,
            tone: if open {
                ButtonTone::Tonal
            } else {
                ButtonTone::Veil
            },
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(|| ShellMessage::TrayClicked)),
        },
    );
    Some(anchors(button, PanelKind::Tray, output_name))
}

/// Which keyboard layout is in use, while there is more than one.
pub(super) fn view_layout_button(
    output_name: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Element<ShellMessage>> {
    if state.layouts.len() < 2 {
        return None;
    }
    let name = state.layouts.get(state.layout)?;
    Some(button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(&format!("bar-layout-{output_name}")),
            label: Rules::system().short(name),
            tone: ButtonTone::Text,
            size: ButtonSize::S,
            on_click: Some(ClickHandler::new(|| ShellMessage::NextLayout)),
            ..Button::default()
        },
    ))
}

pub(super) fn view_notification_bell(
    output_name: &str,
    state: &ShellState,
    status: &StatusSummary,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let theme = &state.theme;
    let quiet = status.do_not_disturb;
    let open = is_open(state, output_name, PanelKind::Notifications);
    let bell = icon_button(
        theme,
        ctx.interaction,
        ctx.anim,
        IconButton {
            key: NodeKey::named(&format!("bar-bell-{output_name}")),
            icon: if quiet {
                Icon::NotificationsOff
            } else {
                Icon::Notifications
            },
            toggled: false,
            tone: if open {
                ButtonTone::Tonal
            } else {
                ButtonTone::Veil
            },
            size: ButtonSize::S,
            disabled: false,
            on_click: Some(ClickHandler::new(|| ShellMessage::NotificationBellClicked)),
        },
    );
    let bell = anchors(bell, PanelKind::Notifications, output_name);
    if status.unread_notifications > 0 && !quiet {
        let ring = theme.material_fill(Material::Glass);
        badged(bell, Badge::Dot(ring), theme)
    } else {
        bell
    }
}
