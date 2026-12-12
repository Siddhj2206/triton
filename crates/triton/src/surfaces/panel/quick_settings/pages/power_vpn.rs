use super::*;
pub(crate) fn power(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let power = &state.system.power;
    let rows: Rows = power
        .profiles
        .iter()
        .map(|&profile| {
            let active = power.active_profile == Some(profile);
            entry(
                NodeKey::named(&format!("qs-profile-{}", profile.wire_name())),
                super::super::profile_icon(profile),
                profile.label(),
                None,
                active.then_some(Icon::Check),
                active,
                QsMessage::SelectPowerProfile(profile),
                theme,
                PANEL.fill,
            )
        })
        .collect();
    let body = list("qs-profile-list", rows, PANEL, theme, ctx);
    page("qs-page-power", "Power mode", Vec::new(), body, theme, ctx)
}

/// The times Caffeinate can be on for, in minutes; none is until turned off.
pub(crate) const AWAKE_FOR: [(u32, &str); 7] = [
    (15, "15m"),
    (30, "30m"),
    (60, "1h"),
    (120, "2h"),
    (240, "4h"),
    (480, "8h"),
    (0, ""),
];

pub(crate) fn caffeinate(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let awake = state.prefs.keep_awake;
    let trailing = vec![switch(
        NodeKey::named("qs-caffeinate-switch"),
        awake.on(),
        false,
        theme,
        ctx.interaction,
        ctx.anim,
        message(QsMessage::ToggleKeepAwake),
    )];
    let status = super::super::awake_status(state)
        .unwrap_or_else(|| "Nothing dims, locks or sleeps for being idle.".to_owned());
    // The running preset: on with no end is until turned off.
    let running = match awake {
        crate::prefs::Timed::Off => None,
        crate::prefs::Timed::On => Some(0),
        crate::prefs::Timed::Until(_) => state.keep_awake_chosen.filter(|&m| m != 0),
    };
    let items = AWAKE_FOR
        .iter()
        .map(|&(minutes, label)| SegmentedItem {
            icon: (minutes == 0).then_some(Icon::Infinity),
            label: (minutes != 0).then(|| label.to_owned()),
            on_click: Some(ClickHandler::new(message(QsMessage::KeepAwakeFor(minutes)))),
        })
        .collect();
    let presets = triton_kit::segmented_animated(
        NodeKey::named("qs-awake-for"),
        SegmentedStyle::Veil,
        running.and_then(|r| AWAKE_FOR.iter().position(|&(m, _)| m == r)),
        theme,
        ctx.anim,
        items,
    );
    let lid = vec![entry(
        NodeKey::named("qs-awake-lid"),
        Icon::LaptopMac,
        "Stay awake with the lid closed",
        Some("While Caffeinate is on"),
        state.prefs.keep_awake_lid.then_some(Icon::Check),
        false,
        QsMessage::KeepAwakeLid(!state.prefs.keep_awake_lid),
        theme,
        PANEL.fill,
    )];
    let body = col()
        .gap(m::GAP)
        .child(
            text(status, TypeStyle::BODY_M, theme.scheme.on_surface_variant)
                .text_wrap()
                .w_full(),
        )
        .child(presets)
        .child(list("qs-awake-list", lid, PANEL, theme, ctx));
    page(
        "qs-page-caffeinate",
        "Caffeinate",
        trailing,
        body,
        theme,
        ctx,
    )
}

pub(crate) fn vpn(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let theme = &state.theme;
    let rows: Rows = state
        .system
        .network
        .vpns
        .iter()
        .map(|vpn| {
            let on = vpn.state == LinkState::Connected;
            let status = (vpn.state == LinkState::Connecting).then_some("Connecting…");
            entry(
                NodeKey::named(&format!("qs-vpn-{}", vpn.id)),
                Icon::VpnKey,
                &vpn.name,
                status,
                on.then_some(Icon::Check),
                on,
                QsMessage::SelectVpn(vpn.id.clone()),
                theme,
                PANEL.fill,
            )
        })
        .collect();
    let body = list("qs-vpn-list", rows, PANEL, theme, ctx);
    page("qs-page-vpn", "VPN", Vec::new(), body, theme, ctx)
}
