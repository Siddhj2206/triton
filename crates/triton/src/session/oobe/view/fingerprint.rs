use super::super::FingerprintMsg;
use super::*;
pub(super) fn fingerprint_step(app: &OobeApp, ctx: &mut ViewContext<'_>) -> Part {
    let s = &app.theme.scheme;
    let progress = if app.fingerprint.enroll.stages > 0 {
        (app.fingerprint.enroll.passed as f32 / app.fingerprint.enroll.stages as f32)
            .clamp(0.0, 1.0)
    } else {
        0.0
    };
    let done = app.fingerprint.enroll.done && app.fingerprint.enroll.status == "enroll-completed";
    let status_text = match app.fingerprint.enroll.status.as_str() {
        "enroll-completed" => "Fingerprint enrolled.".to_owned(),
        "enroll-stage-passed" => format!(
            "Touch the sensor again ({} of {})",
            app.fingerprint.enroll.passed, app.fingerprint.enroll.stages
        ),
        "enroll-retry-scan" | "enroll-swipe-too-short" | "enroll-finger-not-centered" => {
            "Center your finger on the sensor and try again.".to_owned()
        }
        "enroll-disconnected" | "enroll-unknown-error" => {
            "Fingerprint reader interrupted.".to_owned()
        }
        _ => "Place and lift your finger on the sensor.".to_owned(),
    };

    let finger_items: Vec<SegmentedItem<OobeMsg>> = FINGERS
        .iter()
        .enumerate()
        .map(|(idx, &(_, label))| SegmentedItem {
            icon: None,
            label: Some(label.to_owned()),
            on_click: Some(ClickHandler::new(move || {
                OobeMsg::Fingerprint(FingerprintMsg::SelectFinger(idx))
            })),
        })
        .collect();

    let ring = box_()
        .size(120.0, 120.0)
        .items_center()
        .justify_center()
        .child(
            wavy_ring(120.0, 6.0, progress, &app.theme, ctx.anim)
                .absolute()
                .inset_xy(0.0, 0.0),
        )
        .child(icon(
            if done {
                Icon::CheckCircle
            } else {
                Icon::Fingerprint
            },
            if done {
                IconStyle::Filled
            } else {
                IconStyle::Outlined
            },
            44.0,
            rgba(s.primary),
        ));

    let mut enroll_card = card(&app.theme)
        .w_full()
        .py(24.0)
        .gap(16.0)
        .items_center()
        .child(ring)
        .child(tag(
            &format!(
                "{} / {} scans",
                app.fingerprint.enroll.passed, app.fingerprint.enroll.stages
            ),
            None,
            if done {
                PillStatus::Primary
            } else {
                PillStatus::Neutral
            },
            TagSize::M,
            &app.theme,
        ))
        .child(text(
            status_text,
            FontSpec::from_type_style(TypeStyle::TITLE_M).weight(Weight::Medium),
            rgba(s.on_surface),
        ));

    if app.mock && !done {
        enroll_card = enroll_card.child(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-fprint-mock-touch"),
                label: "Simulate touch".to_owned(),
                lead_icon: Some(Icon::Fingerprint),
                tone: ButtonTone::Tonal,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| {
                    OobeMsg::Fingerprint(FingerprintMsg::SimulateFingerTouch)
                })),
                ..Button::default()
            },
        ));
    } else if !app.fingerprint.enroll_active && !done {
        enroll_card = enroll_card.child(button(
            &app.theme,
            ctx.interaction,
            ctx.anim,
            Button {
                key: NodeKey::named("oobe-fprint-retry"),
                label: "Try again".to_owned(),
                lead_icon: Some(Icon::Sync),
                tone: ButtonTone::Tonal,
                size: ButtonSize::M,
                on_click: Some(ClickHandler::new(|| {
                    OobeMsg::Fingerprint(FingerprintMsg::RetryFingerprint)
                })),
                ..Button::default()
            },
        ));
    }

    col()
        .w_full()
        .gap(16.0)
        .child(section(
            "Finger",
            SectionStyle::Group,
            segmented(
                NodeKey::named("oobe-finger-seg"),
                SegmentedStyle::Standard,
                Some(app.fingerprint.selected_finger),
                &app.theme,
                finger_items,
            ),
            &app.theme,
        ))
        .child(enroll_card)
}
