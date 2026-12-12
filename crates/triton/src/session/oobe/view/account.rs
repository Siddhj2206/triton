use super::super::AccountMsg;
use super::*;
pub(super) fn account_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    if let Some(user) = &app.account.created_username {
        return info_banner(
            &app.theme,
            Icon::CheckCircle,
            BannerTone::Info,
            &format!("Account \"{user}\" created"),
            Some("Your personal home directory is ready."),
        );
    }

    let preview_name = if app.account.real_name.value.trim().is_empty() {
        "New user"
    } else {
        app.account.real_name.value.trim()
    };
    let preview_user = if app.account.username.value.trim().is_empty() {
        "@username".to_owned()
    } else {
        format!("@{}", app.account.username.value.trim())
    };
    let initials = passwd::initials(preview_name);

    let profile_head = col()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(wave_avatar(initials, 64.0, &app.theme))
        .child(text(
            preview_name.to_owned(),
            FontSpec::from_type_style(TypeStyle::TITLE_L).weight(Weight::Medium),
            rgba(s.on_surface),
        ))
        .child(text(
            preview_user,
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.on_surface_variant),
        ));

    let issue = app.account_issue();
    let confirm_status = if issue.is_some() && !app.account.confirm.value.is_empty() {
        PasswordStatus::Wrong
    } else {
        PasswordStatus::Idle
    };

    let mut form = col()
        .w_full()
        .gap(10.0)
        .child(text_input(
            &app.theme,
            ctx.interaction,
            ctx.text,
            &app.account.real_name,
            TextInput {
                key: NodeKey::named("oobe-real-name"),
                placeholder: "Full name".to_owned(),
                lead_icon: Some(Icon::Person),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev)
                        .map(|press| OobeMsg::Account(AccountMsg::RealNameKey(press)))
                })),
                ..TextInput::default()
            },
        ))
        .child(text_input(
            &app.theme,
            ctx.interaction,
            ctx.text,
            &app.account.username,
            TextInput {
                key: NodeKey::named("oobe-username"),
                placeholder: "User name".to_owned(),
                lead_icon: Some(Icon::Home),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev)
                        .map(|press| OobeMsg::Account(AccountMsg::UsernameKey(press)))
                })),
                ..TextInput::default()
            },
        ))
        .child(password_field(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
            &app.account.password,
            PasswordField {
                key: NodeKey::named("oobe-password"),
                style: PasswordStyle::Field,
                status: PasswordStatus::Idle,
                busy: app.account.creating_account,
                lead_icon: Some(Icon::Key),
                caps_lock: CapsHint::Hidden,
                placeholder: "Password".to_owned(),
                revealed: app.account.revealed,
                on_toggle_reveal: Some(ClickHandler::new(|| {
                    OobeMsg::Account(AccountMsg::ToggleReveal)
                })),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev)
                        .map(|press| OobeMsg::Account(AccountMsg::PasswordKey(press)))
                })),
                ..PasswordField::default()
            },
        ))
        .child(password_field(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
            &app.account.confirm,
            PasswordField {
                key: NodeKey::named("oobe-confirm"),
                style: PasswordStyle::Field,
                status: confirm_status,
                busy: app.account.creating_account,
                lead_icon: Some(Icon::Key),
                caps_lock: CapsHint::Hidden,
                placeholder: "Confirm password".to_owned(),
                revealed: app.account.revealed,
                on_toggle_reveal: Some(ClickHandler::new(|| {
                    OobeMsg::Account(AccountMsg::ToggleReveal)
                })),
                on_event: Some(Box::new(|ev| {
                    KeyPress::from_event(ev)
                        .map(|press| OobeMsg::Account(AccountMsg::ConfirmKey(press)))
                })),
                ..PasswordField::default()
            },
        ));

    if !app.account.password.value.is_empty() {
        form = form.child(strength_meter(&app.theme, &app.account.password.value));
    }

    if let Some(msg) = issue
        && (!app.account.username.value.is_empty()
            || !app.account.password.value.is_empty()
            || !app.account.confirm.value.is_empty())
    {
        form = form.child(text(
            msg.to_owned(),
            FontSpec::from_type_style(TypeStyle::BODY_S),
            rgba(s.error),
        ));
    }

    col().w_full().gap(16.0).child(profile_head).child(section(
        "Details",
        SectionStyle::Group,
        form,
        &app.theme,
    ))
}
