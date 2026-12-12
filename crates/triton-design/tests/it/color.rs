use triton_design::color::{contrast, over};
use triton_design::{Color, Scheme, Variant};

/// Every "on" role must read on its container at WCAG AA (4.5:1). Material 3
/// guarantees this for generated schemes; the canvas's light scheme is hand-picked,
/// so this is what catches a bad pick.
#[test]
fn on_roles_meet_aa_on_their_containers() {
    for variant in [Variant::Dark, Variant::Light] {
        let s = Scheme::reference(variant);
        let pairs = [
            ("on_primary/primary", s.on_primary, s.primary),
            (
                "on_primary_container",
                s.on_primary_container,
                s.primary_container,
            ),
            ("on_secondary/secondary", s.on_secondary, s.secondary),
            (
                "on_secondary_container",
                s.on_secondary_container,
                s.secondary_container,
            ),
            ("on_tertiary/tertiary", s.on_tertiary, s.tertiary),
            (
                "on_tertiary_container",
                s.on_tertiary_container,
                s.tertiary_container,
            ),
            ("on_error/error", s.on_error, s.error),
            (
                "on_error_container",
                s.on_error_container,
                s.error_container,
            ),
            ("on_surface/surface", s.on_surface, s.surface),
            (
                "on_surface/highest",
                s.on_surface,
                s.surface_container_highest,
            ),
            (
                "on_surface_variant/surface",
                s.on_surface_variant,
                s.surface,
            ),
        ];
        for (name, fg, bg) in pairs {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{variant:?} {name}: {ratio:.2}:1");
        }
    }
}

#[test]
fn surface_containers_step_away_from_the_surface() {
    // Dark steps up in lightness, light steps down: each container is one tone
    // further from the surface, which is what "rows sit one tone above" relies on.
    let d = Scheme::DARK;
    let dark = [
        d.surface_container_lowest,
        d.surface_container_low,
        d.surface_container,
        d.surface_container_high,
        d.surface_container_highest,
    ];
    assert!(
        dark.windows(2)
            .all(|w| contrast(w[0], d.on_surface) > contrast(w[1], d.on_surface))
    );
    let l = Scheme::LIGHT;
    let light = [
        l.surface_container_lowest,
        l.surface_container_low,
        l.surface_container,
        l.surface_container_high,
        l.surface_container_highest,
    ];
    assert!(
        light
            .windows(2)
            .all(|w| contrast(w[0], l.on_surface) > contrast(w[1], l.on_surface))
    );
}

#[test]
fn state_layer_composites_toward_the_overlay() {
    let s = Scheme::DARK;
    let hovered = over(s.surface, s.on_surface, 0.08);
    assert!(hovered.r > s.surface.r && hovered.r < s.on_surface.r);
    assert_eq!(over(s.surface, s.on_surface, 0.0), s.surface);
}

#[test]
fn a_state_layer_over_nothing_is_the_layer_itself() {
    let white = Color::from_rgba(1.0, 1.0, 1.0, 1.0);
    let clear = Color::from_rgba(0.0, 0.0, 0.0, 0.0);
    let hovered = over(clear, white, 0.08);
    assert!((hovered.r - 1.0).abs() < 1e-6, "{hovered:?}");
    assert!((hovered.g - 1.0).abs() < 1e-6);
    assert!((hovered.a - 0.08).abs() < 1e-6);
}

#[test]
fn a_state_layer_over_a_half_clear_fill_keeps_both_colours() {
    let red = Color::from_rgba(1.0, 0.0, 0.0, 0.5);
    let white = Color::from_rgba(1.0, 1.0, 1.0, 1.0);
    let c = over(red, white, 0.5);
    // alpha: 0.5 + 0.5 * 0.5 = 0.75; green: (1 * 0.5) / 0.75
    assert!((c.a - 0.75).abs() < 1e-6, "{c:?}");
    assert!((c.r - 1.0).abs() < 1e-6);
    assert!((c.g - 2.0 / 3.0).abs() < 1e-6);
}

#[test]
fn animation_preserves_alpha_and_clamps_interpolation() {
    let start = Color::BLACK.with_alpha(0.5).with_alpha(0.5);
    assert_eq!(start.a, 0.25);
    assert_eq!(start.lerp(Color::WHITE, -1.0), start);
    assert_eq!(
        start.lerp(Color::WHITE, 0.5).to_array(),
        [0.5, 0.5, 0.5, 0.625]
    );
    assert_eq!(start.lerp(Color::WHITE, 2.0), Color::WHITE);
}
