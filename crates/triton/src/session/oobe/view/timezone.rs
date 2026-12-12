use super::super::TimezoneMsg;
use super::*;
pub(super) fn timezone_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;

    let ntp_row = list_row(
        triton_kit::ListRow {
            key: Some(NodeKey::named("oobe-tz-ntp-row")),
            selected: false,
            on_click: Some(ClickHandler::new(|| {
                OobeMsg::Timezone(TimezoneMsg::ToggleNtp)
            })),
            below: None,
        },
        &app.theme,
        [
            icon(
                Icon::Schedule,
                IconStyle::Outlined,
                SIZE.icon_m,
                s.on_surface,
            ),
            list_row_text(
                "Set time automatically",
                Some("Synchronize clock from the network"),
                false,
                &app.theme,
            ),
            switch(
                triton_kit::Switch {
                    key: NodeKey::named("oobe-tz-ntp-switch"),
                    checked: app.timezone.auto_ntp,
                    disabled: false,
                },
                &app.theme,
                ctx.widgets(),
                || OobeMsg::Timezone(TimezoneMsg::ToggleNtp),
            ),
        ],
    );

    let query = app.timezone.tz_search.value.trim().to_ascii_lowercase();
    let matches: Vec<&String> = if query.is_empty() {
        app.timezone
            .zones
            .iter()
            .filter(|z| **z == app.timezone.selected_tz)
            .chain(
                app.timezone
                    .zones
                    .iter()
                    .filter(|z| **z != app.timezone.selected_tz),
            )
            .take(6)
            .collect()
    } else {
        app.timezone
            .zones
            .iter()
            .filter(|z| {
                z.to_ascii_lowercase().contains(&query)
                    || z.replace('_', " ").to_ascii_lowercase().contains(&query)
            })
            .take(6)
            .collect()
    };

    let rows = matches.iter().enumerate().map(|(idx, zone)| {
        let selected = **zone == app.timezone.selected_tz;
        let z = (*zone).clone();
        let (fg, _) = row_inks(selected, &app.theme);
        let check = if selected {
            icon(Icon::CheckCircle, IconStyle::Filled, SIZE.icon_m, s.primary)
        } else {
            box_().size(SIZE.icon_m, SIZE.icon_m)
        };
        list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named(&format!("oobe-tz-row-{idx}"))),
                selected,
                on_click: Some(ClickHandler::new(move || {
                    OobeMsg::Timezone(TimezoneMsg::SelectTimezone(z.clone()))
                })),
                below: None,
            },
            &app.theme,
            [
                icon(Icon::Public, IconStyle::Outlined, SIZE.icon_m, fg),
                list_row_text(&zone.replace('_', " "), None, selected, &app.theme),
                check,
            ],
        )
    });

    col()
        .w_full()
        .gap(18.0)
        .child(section(
            "Clock",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, [ntp_row]),
            &app.theme,
        ))
        .child(section(
            "Time zone",
            SectionStyle::Group,
            col()
                .w_full()
                .gap(10.0)
                .child(search_field(
                    &app.theme,
                    ctx.interaction,
                    &app.timezone.tz_search,
                    SearchField {
                        key: NodeKey::named("oobe-tz-search"),
                        placeholder: "Search city or region…".to_owned(),
                        on_event: Some(Box::new(|ev| {
                            KeyPress::from_event(ev)
                                .map(|press| OobeMsg::Timezone(TimezoneMsg::TzSearchKey(press)))
                        })),
                        ..SearchField::default()
                    },
                ))
                .child(list_group(ListFill::Container, &app.theme, rows)),
            &app.theme,
        ))
}
