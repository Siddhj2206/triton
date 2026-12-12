use super::*;
pub(super) fn finish_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    if app.finish.finishing || app.finish.handing_off {
        let bar_w = (SHEET_WIDTH - RAIL_WIDTH - STAGE_PAD_X * 2.0 - 40.0).max(240.0);
        return card(&app.theme)
            .w_full()
            .py(28.0)
            .gap(16.0)
            .items_center()
            .child(wavy_progress(
                NodeKey::named("oobe-finish-progress"),
                bar_w * 0.65,
                4.0,
                Progress::Indeterminate,
                &app.theme,
                ctx.anim,
            ))
            .child(text(
                if app.finish.handing_off {
                    "Starting your desktop session…".to_owned()
                } else {
                    format!("Finalizing {} setup…", app.os_name)
                },
                FontSpec::from_type_style(TypeStyle::BODY_M),
                rgba(s.on_surface_variant),
            ));
    }

    if let Some(res) = &app.finish.finish_result {
        let mut rows = Vec::new();
        if let Some(user) = &app.account.created_username {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-user"),
                Icon::Person,
                "Account",
                user,
            ));
        }
        rows.push(summary_row(
            &app.theme,
            NodeKey::named("oobe-finish-lang"),
            Icon::Language,
            "Language",
            &app.locale_display(&app.welcome.selected_locale),
        ));
        rows.push(summary_row(
            &app.theme,
            NodeKey::named("oobe-finish-kb"),
            Icon::Keyboard,
            "Keyboard",
            &app.layout_display(&app.welcome.selected_layout),
        ));
        rows.push(summary_row(
            &app.theme,
            NodeKey::named("oobe-finish-tz"),
            Icon::Schedule,
            "Time zone",
            &app.timezone.selected_tz.replace('_', " "),
        ));
        if !res.tpm2_enrolled_devices.is_empty() {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-tpm2"),
                Icon::Key,
                "TPM2 unlock",
                "Enrolled",
            ));
        }
        if res.secure_boot_enrolled {
            rows.push(summary_row(
                &app.theme,
                NodeKey::named("oobe-finish-sb"),
                Icon::Lock,
                "Secure Boot",
                "Enrolled",
            ));
        }
        return section(
            "Summary",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, rows),
            &app.theme,
        );
    }

    info_banner(
        &app.theme,
        Icon::Warning,
        BannerTone::Warning,
        "Setup did not complete",
        Some("Go back to review your settings or try again."),
    )
}
