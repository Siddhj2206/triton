//! Tier 1 static design-system invariants for Material 3 Futura.
//!
//! Every rule from `docs/design-system.md` that can be checked directly on
//! tokens lives here, reading its numeric thresholds from `triton_design::audit`.

use triton_design::audit as rules;
use triton_design::color::{Scheme, Variant, contrast};
use triton_design::material::Material;
use triton_design::motion::{Motion, PRESS_SCALE, Spring};
use triton_design::shape::{
    CORNER_SMOOTHING, RADII, SIZE, SPACE, concentric, connected_corners, list_corners, nested,
};
use triton_design::typography::TypeStyle;

/// Apple HIG optical typography: large display/headline text tightens tracking;
/// tiny captions/keycaps and uppercase labels open tracking for legibility.
#[test]
fn typography_uses_optical_tracking_and_inverse_leading() {
    for style in TypeStyle::ALL {
        assert!(
            style.size >= rules::MIN_FONT_SIZE,
            "{style:?}: UI text below {}px is illegible on desktop",
            rules::MIN_FONT_SIZE
        );
        assert!(
            style.weight.numeric() >= rules::MIN_FONT_WEIGHT,
            "{style:?}: avoid ultra-thin weights (< {}) for desktop legibility",
            rules::MIN_FONT_WEIGHT
        );
        if style.size >= rules::DISPLAY_TRACKING_MIN_SIZE {
            assert!(
                style.tracking < 0.0,
                "{style:?}: display/headline text ({}px) needs negative tracking",
                style.size
            );
            assert!(
                style.line_height_relative() <= rules::DISPLAY_MAX_LEADING_RATIO,
                "{style:?}: large text leading ({:.2}) should stay tight (<= {:.2})",
                style.line_height_relative(),
                rules::DISPLAY_MAX_LEADING_RATIO
            );
        }
        if style.size <= rules::SMALL_TRACKING_MAX_SIZE || style.uppercase {
            assert!(
                style.tracking > 0.0,
                "{style:?}: small ({}px) or uppercase text needs positive tracking",
                style.size
            );
        }
        assert!(
            style.line_height >= style.size,
            "{style:?}: line height ({}) must not be smaller than font size ({})",
            style.line_height,
            style.size
        );
    }
    for body in [TypeStyle::BODY_L, TypeStyle::BODY_M, TypeStyle::BODY_S] {
        let ratio = body.line_height_relative();
        assert!(
            (rules::BODY_LEADING_MIN..=rules::BODY_LEADING_MAX).contains(&ratio),
            "{body:?}: body line-height ratio {ratio:.2} should sit in {:.2}..={:.2}",
            rules::BODY_LEADING_MIN,
            rules::BODY_LEADING_MAX
        );
    }
}

/// Emil's motion budget + Apple HIG springs.
#[test]
fn motion_tokens_obey_futura_budget() {
    let enter = match Motion::ENTER {
        Motion::Tween { duration, .. } => duration,
        other => panic!("Motion::ENTER should be a Tween, got {other:?}"),
    };
    let exit = match Motion::EXIT {
        Motion::Tween { duration, .. } => duration,
        other => panic!("Motion::EXIT should be a Tween, got {other:?}"),
    };
    assert!(
        enter <= rules::MAX_UI_TWEEN,
        "Motion::ENTER ({enter:?}) exceeds {:?} UI ceiling",
        rules::MAX_UI_TWEEN
    );
    assert!(
        exit < enter,
        "Motion::EXIT ({exit:?}) must be faster than Motion::ENTER ({enter:?})"
    );
    assert!(
        Motion::KEY_ENTER.is_instant() && Motion::KEY_EXIT.is_instant(),
        "keyboard-summoned surfaces must be instant (0ms)"
    );
    assert!(
        Motion::REDUCED_FADE <= rules::MAX_REDUCED_FADE,
        "reduced-motion fade ({:?}) should stay brisk (<= {:?})",
        Motion::REDUCED_FADE,
        rules::MAX_REDUCED_FADE
    );
    assert!(
        Motion::INSTANT.or_reduced(true).is_instant(),
        "reduced motion must never slow down an instant transition"
    );
    assert!(
        (rules::PRESS_SCALE_MIN..=rules::PRESS_SCALE_MAX).contains(&PRESS_SCALE),
        "PRESS_SCALE ({PRESS_SCALE}) should be subtle ({}..={})",
        rules::PRESS_SCALE_MIN,
        rules::PRESS_SCALE_MAX
    );

    for spring in Spring::ALL_EFFECTS {
        assert!(
            (spring.damping_ratio - 1.0).abs() < 1e-4,
            "effects spring {spring:?} must be critically damped (never overshoot color/opacity)"
        );
        assert!(spring.stiffness > 0.0);
    }
    for spring in Spring::ALL_SPATIAL {
        assert!(
            (rules::SPATIAL_DAMPING_MIN..=rules::SPATIAL_DAMPING_MAX)
                .contains(&spring.damping_ratio),
            "spatial spring {spring:?} damping_ratio must stay in {}..={}",
            rules::SPATIAL_DAMPING_MIN,
            rules::SPATIAL_DAMPING_MAX
        );
        assert!(spring.stiffness > 0.0);
    }
}

/// Spacing, shape, and hit-target tokens stay coherent and on the 4px grid.
#[test]
fn shape_and_spacing_tokens_stay_on_scale() {
    assert!(
        SPACE.windows(2).all(|w| w[0] < w[1]),
        "SPACE must be strictly increasing"
    );
    for step in SPACE {
        assert!(
            (step % 4.0).abs() < f32::EPSILON,
            "SPACE step {step} must sit on the 4px base grid"
        );
    }
    const {
        assert!(
            SIZE.hit_min >= 28.0,
            "SIZE.hit_min must stay >= 28px for pointer ergonomics"
        );
    }
    for control in [
        SIZE.control_s,
        SIZE.control_m,
        SIZE.control_l,
        SIZE.control_xl,
    ] {
        assert!(
            control >= SIZE.hit_min,
            "control size {control} is smaller than SIZE.hit_min ({})",
            SIZE.hit_min
        );
    }
    const {
        assert!(RADII.list_outer > RADII.list_inner);
        assert!(RADII.connected_end > RADII.connected_inner);
    }
    assert!((0.0..1.0).contains(&CORNER_SMOOTHING));

    assert!((concentric(nested(24.0, 6.0), 6.0) - 24.0).abs() < f32::EPSILON);
    assert_eq!(list_corners(0, 1), [RADII.list_outer; 4]);
    assert_eq!(list_corners(1, 3), [RADII.list_inner; 4]);
    assert_eq!(
        connected_corners(0, 1, RADII.connected_end),
        [RADII.connected_end; 4]
    );
}

/// Domain 3 (Materials & Elevation): Thick overlays are more opaque and cast
/// deeper shadows than Glass; grounded materials cast no drop shadow; Mica
/// samples wallpaper only (`xray = true`).
#[test]
fn material_hierarchy_matches_apple_hig_depth() {
    for variant in [Variant::Dark, Variant::Light] {
        let glass = Material::Glass.spec(variant).expect("Glass has spec");
        let thick = Material::Thick.spec(variant).expect("Thick has spec");
        let mica = Material::Mica.spec(variant).expect("Mica has spec");

        assert!(
            thick.alpha > glass.alpha,
            "{variant:?}: Thick ({}) must be more opaque than Glass ({})",
            thick.alpha,
            glass.alpha
        );
        assert!(glass.blur > 0.0 && thick.blur > 0.0 && mica.blur > 0.0);
        assert_eq!(mica.xray, Some(true), "Mica sees wallpaper only");
        assert_eq!(glass.xray, Some(false), "Glass sees windows behind");
        assert_eq!(thick.xray, Some(false), "Thick sees windows behind");
    }

    let glass_sh = Material::Glass.shadow().expect("Glass floats with shadow");
    let thick_sh = Material::Thick.shadow().expect("Thick floats with shadow");
    assert!(
        thick_sh.blur > glass_sh.blur && thick_sh.y > glass_sh.y,
        "Thick shadow ({thick_sh:?}) must read deeper than Glass shadow ({glass_sh:?})"
    );
    assert!(Material::Solid.shadow().is_none());
    assert!(Material::Mica.shadow().is_none());
}

/// Domain 4 (Color & Non-Text Contrast): UI controls, icons, and tracks meet
/// WCAG 3:1 non-text contrast against both `surface` and `surface_container`.
#[test]
fn non_text_ui_roles_meet_3_to_1_contrast() {
    for variant in [Variant::Dark, Variant::Light] {
        let s = Scheme::reference(variant);
        let pairs = [
            ("primary/surface", s.primary, s.surface),
            ("primary/surface_container", s.primary, s.surface_container),
            ("error/surface", s.error, s.surface),
            ("error/surface_container", s.error, s.surface_container),
            ("outline/surface", s.outline, s.surface),
            ("outline/surface_container", s.outline, s.surface_container),
        ];
        for (name, fg, bg) in pairs {
            let ratio = contrast(fg, bg);
            assert!(
                ratio >= rules::MIN_NON_TEXT_CONTRAST,
                "{variant:?} {name}: {ratio:.2}:1 (non-text UI controls need >= {:.1}:1)",
                rules::MIN_NON_TEXT_CONTRAST
            );
        }
    }
}
