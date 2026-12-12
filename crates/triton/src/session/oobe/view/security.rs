use super::super::AccountMsg;
use super::super::SecurityMsg;
use super::*;
pub(super) fn security_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let mut rows = Vec::new();

    if app.caps.has_luks_root && app.caps.has_tpm2 {
        rows.push(list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("oobe-sec-tpm2")),
                selected: false,
                on_click: Some(ClickHandler::new(|| {
                    OobeMsg::Security(SecurityMsg::ToggleTpm2)
                })),
                below: None,
            },
            &app.theme,
            [
                icon(Icon::Key, IconStyle::Outlined, SIZE.icon_m, s.primary),
                list_row_text(
                    "TPM2 automatic unlock",
                    Some("Bind LUKS2 unlock to your TPM2 chip (PCR 7) at startup."),
                    false,
                    &app.theme,
                ),
                switch(
                    triton_kit::Switch {
                        key: NodeKey::named("oobe-sec-tpm2-switch"),
                        checked: app.security.enroll_tpm2,
                        disabled: false,
                    },
                    &app.theme,
                    ctx.widgets(),
                    || OobeMsg::Security(SecurityMsg::ToggleTpm2),
                ),
            ],
        ));
    }

    if app.caps.is_uefi && !app.caps.secure_boot_enabled {
        rows.push(list_row(
            triton_kit::ListRow {
                key: Some(NodeKey::named("oobe-sec-sb")),
                selected: false,
                on_click: Some(ClickHandler::new(|| {
                    OobeMsg::Security(SecurityMsg::ToggleSecureBoot)
                })),
                below: None,
            },
            &app.theme,
            [
                icon(Icon::Lock, IconStyle::Outlined, SIZE.icon_m, s.primary),
                list_row_text(
                    "Enroll Secure Boot keys",
                    Some("Enroll signing keys into firmware (requires Setup Mode)."),
                    false,
                    &app.theme,
                ),
                switch(
                    triton_kit::Switch {
                        key: NodeKey::named("oobe-sec-sb-switch"),
                        checked: app.security.enroll_secure_boot,
                        disabled: false,
                    },
                    &app.theme,
                    ctx.widgets(),
                    || OobeMsg::Security(SecurityMsg::ToggleSecureBoot),
                ),
            ],
        ));
    }

    let mut body = col().w_full().gap(16.0).child(section(
        "Boot security",
        SectionStyle::Group,
        list_group(ListFill::Container, &app.theme, rows),
        &app.theme,
    ));

    if app.security.enroll_tpm2 {
        body = body.child(section(
            "LUKS disk passphrase",
            SectionStyle::Group,
            password_field(
                &app.theme,
                ctx.widgets(),
                &app.security.luks_passphrase,
                PasswordField {
                    key: NodeKey::named("oobe-luks-pass"),
                    style: PasswordStyle::Field,
                    status: PasswordStatus::Idle,
                    lead_icon: Some(Icon::Key),
                    caps_lock: CapsHint::Hidden,
                    placeholder: "Current LUKS disk passphrase".to_owned(),
                    revealed: app.account.revealed,
                    on_toggle_reveal: Some(ClickHandler::new(|| {
                        OobeMsg::Account(AccountMsg::ToggleReveal)
                    })),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev)
                            .map(|press| OobeMsg::Security(SecurityMsg::LuksPassKey(press)))
                    })),
                    ..PasswordField::default()
                },
            ),
            &app.theme,
        ));
    }

    body
}
