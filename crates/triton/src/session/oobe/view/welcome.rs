use super::super::WelcomeMsg;
use super::*;
pub(super) fn welcome_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let lang_open = app.welcome.open_picker == Some(WelcomePicker::Language);
    let kb_open = app.welcome.open_picker == Some(WelcomePicker::Keyboard);

    let locale_matches: Vec<PickerMatch<OobeMsg>> = if lang_open {
        app.matching_locales(6)
            .into_iter()
            .enumerate()
            .map(|(idx, (code, name))| {
                let selected = code == app.welcome.selected_locale;
                let pick = code.clone();
                PickerMatch {
                    key: NodeKey::named(&format!("oobe-locale-match-{idx}")),
                    label: name,
                    supporting: Some(code),
                    selected,
                    on_click: ClickHandler::new(move || {
                        OobeMsg::Welcome(WelcomeMsg::SelectLocale(pick.clone()))
                    }),
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let kb_matches: Vec<PickerMatch<OobeMsg>> = if kb_open {
        app.matching_layouts(6)
            .into_iter()
            .enumerate()
            .map(|(idx, (layout, name))| {
                let selected = layout == app.welcome.selected_layout;
                let code = layout.code;
                let variant = layout.variant;
                PickerMatch {
                    key: NodeKey::named(&format!("oobe-kb-match-{idx}")),
                    label: name,
                    supporting: (!variant.is_empty()).then(|| format!("{code} · {variant}")),
                    selected,
                    on_click: ClickHandler::new(move || {
                        OobeMsg::Welcome(WelcomeMsg::SelectLayout {
                            code: code.clone(),
                            variant: variant.clone(),
                        })
                    }),
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let current_locale = app.locale_display(&app.welcome.selected_locale);
    let current_layout = app.layout_display(&app.welcome.selected_layout);

    let lang_row = searchable_picker(
        &app.theme,
        ctx,
        SearchablePicker {
            button_key: NodeKey::named("oobe-lang-toggle"),
            search_key: NodeKey::named("oobe-lang-search"),
            icon: Icon::Language,
            label: "Language",
            current: &current_locale,
            open: lang_open,
            placeholder: "Search language or country…",
            query: &app.welcome.lang_search,
            on_toggle: ClickHandler::new(|| {
                OobeMsg::Welcome(WelcomeMsg::ToggleWelcomePicker(WelcomePicker::Language))
            }),
            on_search_event: Box::new(|ev| {
                KeyPress::from_event(ev)
                    .map(|press| OobeMsg::Welcome(WelcomeMsg::LangSearchKey(press)))
            }),
            matches: locale_matches,
        },
    );

    let kb_row = searchable_picker(
        &app.theme,
        ctx,
        SearchablePicker {
            button_key: NodeKey::named("oobe-kb-toggle"),
            search_key: NodeKey::named("oobe-kb-search"),
            icon: Icon::Keyboard,
            label: "Keyboard layout",
            current: &current_layout,
            open: kb_open,
            placeholder: "Search keyboard layout or language…",
            query: &app.welcome.kb_search,
            on_toggle: ClickHandler::new(|| {
                OobeMsg::Welcome(WelcomeMsg::ToggleWelcomePicker(WelcomePicker::Keyboard))
            }),
            on_search_event: Box::new(|ev| {
                KeyPress::from_event(ev)
                    .map(|press| OobeMsg::Welcome(WelcomeMsg::KbSearchKey(press)))
            }),
            matches: kb_matches,
        },
    );

    col()
        .w_full()
        .gap(20.0)
        .child(section(
            "Language & keyboard",
            SectionStyle::Group,
            list_group(ListFill::Container, &app.theme, [lang_row, kb_row]),
            &app.theme,
        ))
        .child(section(
            "Test keyboard",
            SectionStyle::Group,
            text_input(
                &app.theme,
                ctx.interaction,
                ctx.text,
                &app.welcome.keyboard_test,
                TextInput {
                    key: NodeKey::named("oobe-kb-test"),
                    placeholder: "Type here to test your keys…".to_owned(),
                    lead_icon: Some(Icon::Keyboard),
                    on_event: Some(Box::new(|ev| {
                        KeyPress::from_event(ev)
                            .map(|press| OobeMsg::Welcome(WelcomeMsg::KeyboardTestKey(press)))
                    })),
                    ..TextInput::default()
                },
            ),
            &app.theme,
        ))
}
