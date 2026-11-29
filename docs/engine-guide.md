# triton-engine guide

How to build shell UI on `triton-engine`. Every Rust block here is compiled and run as a doctest (`cargo test --doc -p triton-engine`), so the API shown is the real API. Styled components (buttons, sliders, cards) live in `triton-kit`; this guide covers the engine primitives underneath them.

## Mental model

- **`view()` runs every frame and returns a fresh `Element` tree.** There is no widget state in the tree. The engine keeps layout (Taffy) across frames, plus the GPU caches, and reconciles each new tree against them by position.
- **State lives in your app or in the `Animator`.** Anything that has to survive between frames (an animation, a scroll offset, hover) is keyed by a `NodeKey`. Pass a stable key with `.id("name")` or `anim.animate("name", ..)`. Tuple keys `("row", i)` cover lists.
- **Time comes from `ctx.now`; the engine never sleeps.** The `Animator` asks for frames only while something is moving, so a settled shell uses 0 % CPU.
- **Units:** sizes are logical px. Angles are **radians, clockwise on screen, 0 = +x (3 o'clock)**. Colors are straight-alpha `Rgba` in `0.0..=1.0`.

The skeleton used by every example below. In the shell, `view` is `ShellApp::view(&self, id, ctx)`:

```rust
use triton_engine::{Element, HeadlessSession, Rgba, ViewContext, box_, col, text, FontSpec};

fn view(_ctx: &mut ViewContext<'_>) -> Element<()> {
    col()
        .p(16.0)
        .gap(8.0)
        .bg(Rgba::new(0.1, 0.1, 0.12, 1.0))
        .rounded(20.0)
        .child(text("Hello", FontSpec::ui(14.0), Rgba::WHITE))
        .child(box_().h(4.0).w_full().bg(Rgba::WHITE.with_alpha(0.2)))
}

let mut session = HeadlessSession::<()>::new((200.0, 100.0), 1.0);
session.render(view);
assert!(session.frame().content_size.0 > 0.0);
```

## Layout and styling cheat sheet

| Want | Call |
|---|---|
| Containers | `col()`, `row()`, `box_()` (row) |
| Size | `.w(px)`, `.h(px)`, `.size(w, h)`, `.w_full()`, `.flex_1()`, `.min_w()`, `.max_w()` |
| Spacing | `.p(edges)`, `.px()`, `.py()`, `.m(edges)`, `.gap(px)` |
| Alignment | `.items_center()`, `.justify_center()`, `.justify_between()`, `.align_self_center()` |
| Overlay | `.absolute().inset_xy(x, y)` |
| Paint | `.bg(color)`, `.bg_gradient(g)` / `.fill(color or gradient)`, `.border(w, color)`, `.rounded(r)`, `.shadow(..)`, `.material(m, &theme)` |
| Interaction | `.id(key)` + `.on_click(..)`, `.on_drag(..)`, `.hoverable()`, `.focusable()`, `.scroll_y()` |
| Leaves | `text(..)`, `icon(..)`, `image(..)`, `path(..)`, `polyline(..)` |
| Whole-subtree motion | `.transform(SubtreeTransform)`, `.opacity(a)` |
| Cache a static subtree as one texture | `.layer("key")` |

## Animation

Ask the `Animator` (`ctx.anim`) for the value *this frame*; it remembers the rest. The first time a key is seen, the value starts at rest on its target (no jump from zero).

```rust
use std::time::Duration;
use triton_engine::{
    Easing, Element, HeadlessSession, Rgba, Spring, SubtreeTransform, Transition, ViewContext,
    box_, col,
};

struct App { open: bool, items: usize }

fn view(app: &App, ctx: &mut ViewContext<'_>) -> Element<()> {
    // Springs for interactive state (they keep velocity when retargeted).
    let width = ctx.anim.animate("panel/w", if app.open { 320.0_f32 } else { 120.0 }, Spring::SPATIAL);
    // Any Animatable type: f32, (f32, f32), [f32; N], Point, Rgba, Corners, Rect, SubtreeTransform.
    let tint = ctx.anim.animate(
        "panel/tint",
        if app.open { Rgba::new(0.2, 0.3, 0.6, 1.0) } else { Rgba::new(0.1, 0.1, 0.1, 1.0) },
        Spring::EFFECTS,
    );
    // Eased tweens + stagger for choreography: item i starts 30 ms after item i - 1.
    let rows = (0..app.items).map(|i| {
        let t = ctx.anim.animate_from(
            ("row", i),
            0.0_f32,
            1.0,
            Transition::tween(Duration::from_millis(220), Easing::EMPHASIZED_DECELERATE)
                .stagger(i, Duration::from_millis(30)),
        );
        box_()
            .id(("row", i))
            .h(32.0)
            .w_full()
            .bg(Rgba::WHITE.with_alpha(0.1))
            .transform(SubtreeTransform::translation(0.0, (1.0 - t) * 12.0).with_opacity(t))
    });
    col().w(width).bg(tint).gap(4.0).children(rows)
}

let mut s = HeadlessSession::<()>::new((400.0, 300.0), 1.0);
let app = App { open: true, items: 3 };
s.render(|ctx| view(&app, ctx));
assert!(s.is_animating());           // rows are fading in
s.advance(Duration::from_secs(2));
s.render(|ctx| view(&app, ctx));
assert!(!s.is_animating());          // everything settled, so no more frames
```

**Which motion to use:**

- **`Spring::SPATIAL*`** for position, size and shape.
- **`Spring::EFFECTS*`** for color and opacity.
- **`Transition::tween(duration, Easing::…)`** when a design specifies a fixed curve. Any CSS `cubic-bezier` works as `Easing::CubicBezier(x1, y1, x2, y2)`; `Easing::Steps(n)` steps.
- **`Transition::INSTANT`** to jump.
- **`.delay(d)`** to start late.

### Enter and exit: `presence`

```rust
use std::time::Duration;
use triton_engine::{Element, HeadlessSession, Rgba, Spring, SubtreeTransform, Transition, ViewContext, box_, col};
use triton_engine::Easing;

fn view(show: bool, ctx: &mut ViewContext<'_>) -> Element<()> {
    let p = ctx.anim.presence(
        "toast",
        show,
        Spring::SPATIAL,                                                   // enter
        Transition::tween(Duration::from_millis(150), Easing::STANDARD_ACCELERATE), // exit
    );
    let toast = p.mounted.then(|| {
        box_()
            .id("toast")
            .size(200.0, 48.0)
            .bg(Rgba::BLACK)
            .rounded(24.0)
            .transform(SubtreeTransform::scaling(0.9 + 0.1 * p.progress).with_opacity(p.progress))
    });
    col().child_opt(toast)
}

let mut s = HeadlessSession::<()>::new((300.0, 100.0), 1.0);
s.render(|ctx| view(true, ctx));
s.advance(Duration::from_secs(1));
s.render(|ctx| view(false, ctx)); // still mounted while it animates out
assert!(s.frame().nodes.iter().any(|n| n.key == Some("toast".into())));
```

### Loops, keyframes, shakes

```rust
use std::f32::consts::TAU;
use std::time::Duration;
use triton_engine::{Easing, HeadlessSession, Keyframes, Repeat, SubtreeTransform, box_, Rgba};

let mut s = HeadlessSession::<()>::new((100.0, 100.0), 1.0);
s.render(|ctx| {
    // Phase in 0..1 that wraps every period: spinners, shimmer, wave phase.
    let spin = ctx.anim.clock("spinner", Duration::from_millis(900));
    // Multi-stop sequences with per-segment easing, repeat and direction.
    let pulse = Keyframes::new(Duration::from_millis(900), 1.0_f32)
        .at(0.15, 1.15, Easing::EASE_OUT)
        .at(0.4, 1.0, Easing::STANDARD)
        .at(1.0, 1.0, Easing::Linear)
        .repeat(Repeat::Forever);
    let scale = ctx.anim.keyframes("heart", &pulse);
    // Damped horizontal shake (wrong password).
    let dx = ctx.anim.shake_offset("pin");
    box_()
        .size(40.0, 40.0)
        .bg(Rgba::WHITE)
        .transform(SubtreeTransform::rotation(spin * TAU).scaled(scale).translated(dx, 0.0))
});
```

Restart a sequence by passing a changing trigger to `keyframes_with_trigger(key, &kf, counter)`. Start a shake with `anim.trigger_shake("pin", 8.0)`.

### Reduced motion

Under reduce-motion:

- every transition becomes a 120 ms fade, and delays are dropped;
- clocks return `0.0`;
- finite keyframes jump to their end.

You don't need to branch on it. To animate your own type, implement `Animatable` (see its rustdoc).

## Transforms: translate, scale, rotate, fade

`SubtreeTransform` moves a whole subtree without relayout. Scale and rotation pivot on the element's **layout center**, and nested transforms compose. Rotation is drawn exactly: SDF corners, borders, shadows, text and images stay anti-aliased, and hit-testing follows the rotated shape.

```rust
use std::f32::consts::PI;
use triton_engine::{HeadlessSession, Rgba, SubtreeTransform, box_, text, FontSpec};

let mut s = HeadlessSession::<()>::new((200.0, 200.0), 1.0);
s.render(|ctx| {
    let tilt = ctx.anim.animate("card/tilt", PI / 12.0, triton_engine::Spring::SPATIAL);
    box_().size(200.0, 200.0).items_center().justify_center().child(
        box_()
            .id("card")
            .size(120.0, 80.0)
            .rounded(16.0)
            .bg(Rgba::new(0.2, 0.4, 0.9, 1.0))
            .transform(SubtreeTransform::rotation(tilt).scaled(1.05))
            .child(text("tilted", FontSpec::ui(14.0), Rgba::WHITE)),
    )
});
let card = s.frame().nodes.iter().find(|n| n.key == Some("card".into())).unwrap();
assert!((card.rotation - PI / 12.0).abs() < 1e-4);
```

The constructors are `translation`, `rotation` and `scaling`; the chainable modifiers are `.translated`, `.rotated`, `.scaled` and `.with_opacity`.

## Gradients

`Gradient::linear(angle)`, `Gradient::radial()` and `Gradient::conic(start_angle)` take positions as fractions of the painted box. Add colors with `.stop(offset, color)` or evenly with `.colors([..])`. Interpolation is premultiplied, so fading to transparent stays clean.

```rust
use std::f32::consts::FRAC_PI_2;
use triton_engine::{Gradient, HeadlessSession, Rgba, box_, col};

let mut s = HeadlessSession::<()>::new((200.0, 200.0), 1.0);
s.render(|_| {
    col()
        // top → bottom scrim
        .child(box_().size(200.0, 60.0).bg_gradient(
            Gradient::linear(FRAC_PI_2).stop(0.0, Rgba::TRANSPARENT).stop(1.0, Rgba::BLACK.with_alpha(0.6)),
        ))
        // off-center spotlight; `.fill()` on a box is the same as bg / bg_gradient
        .child(box_().size(200.0, 60.0).rounded(16.0).fill(
            Gradient::radial().center(0.3, 0.4).radius(0.6, 0.8).colors([Rgba::WHITE, Rgba::TRANSPARENT]),
        ))
        // hue ring background
        .child(box_().size(60.0, 60.0).rounded(30.0).fill(Gradient::conic(0.0).colors([
            Rgba::new(1.0, 0.0, 0.0, 1.0),
            Rgba::new(0.0, 0.0, 1.0, 1.0),
            Rgba::new(1.0, 0.0, 0.0, 1.0),
        ])))
});
```

Hover and press colors (`.hover_bg`, `.press_bg`) override a gradient background while active.

## Vector paths

`Path` holds Bézier geometry. The `path(p)` element draws it with `.fill(..)` and/or `.stroke(width, ..)`; **nothing is drawn without at least one of them**. Each paint can be a color or a gradient.

- **Building paths:** `move_to`, `line_to`, `quad_to`, `cubic_to`, `arc_to` (SVG semantics), `close`, plus the shapes `circle`, `ellipse`, `rect`, `rounded_rect`, `polyline`, `polygon`, `arc`, `pie` and `star`. `Path::svg("M..")` parses SVG path data, e.g. icons pasted from Figma or Material Symbols.
- **Sizing:** the element is sized to the geometry's extent from (0, 0). `.view_box(w, h)` makes the path's coordinates a `w × h` canvas that scales to fit the element (SVG `viewBox`), and `.size(..)` overrides the size.
- **Strokes:** `.stroke_cap(LineCap::Round)`, `.stroke_join(LineJoin::Round)`, `.dash(&[on, off], offset)`, `.fill_rule(FillRule::EvenOdd)`.

```rust
use std::f32::consts::PI;
use std::time::Duration;
use triton_engine::{
    Gradient, HeadlessSession, LineCap, Path, Rgba, Spring, SubtreeTransform, box_, path, row,
};

let mut s = HeadlessSession::<()>::new((300.0, 100.0), 1.0);
s.render(|ctx| {
    // Progress ring: trim(0, p) draws the arc on; animate p with a spring.
    let p = ctx.anim.animate("battery", 0.72_f32, Spring::SPATIAL);
    let ring = path(Path::arc(32.0, 32.0, 26.0, -PI / 2.0, 2.0 * PI))
        .view_box(64.0, 64.0)
        .stroke(6.0, Gradient::conic(-PI / 2.0).colors([
            Rgba::new(0.3, 0.8, 0.5, 1.0),
            Rgba::new(0.2, 0.5, 1.0, 1.0),
        ]))
        .stroke_cap(LineCap::Round)
        .trim(0.0, p);

    // Spinner: a 25 % arc chasing its tail.
    let phase = ctx.anim.clock("spin", Duration::from_millis(1000));
    let spinner = path(Path::circle(12.0, 12.0, 9.0))
        .view_box(24.0, 24.0)
        .size(24.0, 24.0)
        .stroke(2.5, Rgba::WHITE)
        .stroke_cap(LineCap::Round)
        .trim(0.0, 0.25)
        .transform(SubtreeTransform::rotation(phase * 2.0 * PI));

    // Marching ants: animate the dash offset.
    let ants = path(Path::rounded_rect(1.0, 1.0, 98.0, 58.0, 10.0))
        .stroke(1.5, Rgba::WHITE)
        .dash(&[6.0, 4.0], phase * 10.0);

    row().gap(12.0).child(ring).child(spinner).child(box_().child(ants))
});
```

### Morphing and motion along a path

```rust
use std::f32::consts::PI;
use triton_engine::{HeadlessSession, Path, Rgba, Spring, SubtreeTransform, box_, path};

let play = Path::polygon(&[(6.0, 4.0), (20.0, 12.0), (6.0, 20.0)]);
let pause = Path::rect(5.0, 4.0, 5.0, 16.0).append(&Path::rect(14.0, 4.0, 5.0, 16.0));
let track = Path::new().move_to(0.0, 40.0).cubic_to(60.0, -20.0, 140.0, 100.0, 200.0, 40.0);

let mut s = HeadlessSession::<()>::new((220.0, 80.0), 1.0);
s.render(|ctx| {
    // Any two paths morph: structure is normalized automatically.
    let t = ctx.anim.animate("playpause", 1.0_f32, Spring::SPATIAL);
    let icon = path(play.morph(&pause, t)).view_box(24.0, 24.0).fill(Rgba::WHITE);

    // Place a dot at 40 % along a curve, rotated to the curve's tangent.
    let (pt, angle) = track.point_at(0.4).unwrap();
    let dot = box_()
        .absolute()
        .inset_xy(pt.x - 4.0, pt.y - 4.0)
        .size(8.0, 8.0)
        .rounded(2.0)
        .bg(Rgba::WHITE)
        .transform(SubtreeTransform::rotation(angle));

    box_().size(220.0, 80.0).child(icon).child(dot)
});
```

Other path ops: `bounds()`, `length()`, `trim(a, b)`, `translated`, `scaled`, `rotated(angle, cx, cy)`, and `map(|p| ..)`.

## Performance rules

The engine is cheap when you let its caches work.

- **Paths:**
  - A path is rasterized once and cached by geometry, scale and quarter-pixel phase. Moving, fading, rotating or recoloring it afterwards costs one textured quad per frame.
  - Changing the geometry, `trim`, dashes or `view_box` re-rasterizes **that path only**. Animating `trim` on a small icon or ring is fine; morphing a full-screen path every frame is not.
  - Prefer `SubtreeTransform::rotation` over `Path::rotated` for spinning things: the transform rotates on the GPU and never re-rasterizes.
- **Boxes, borders, shadows and gradients** are pure GPU SDF math with no rasterization, so animate them freely.
- **Text** is shaped once per (string, font, width) and glyphs are cached. Animating `scale` re-rasterizes glyphs at quantized steps only.
- **`.layer("key")`** composites a complex static subtree (e.g. a calendar grid) as a single texture while its content is unchanged. Transforms on the layered element stay cheap.
- **Keys are cheap.** Give list rows stable keys so animations and hover follow the data, not the index.
- **Frames:** don't request them yourself. The `Animator` keeps frames coming only while values move, and `clock`/infinite keyframes keep them coming until they leave the tree.

## Testing without a compositor

- **`HeadlessSession`** runs layout, paint and animation with a virtual clock:
  - `render`, `advance(dt)`, `is_animating`;
  - input: `tap_key("id")`, `hover_key`, `drag_key`, `scroll_key`, `send_key`;
  - inspection: `frame().nodes` (semantic tree with rects, rotation, opacity, kinds) and `tree_json()`.
- **`HeadlessRenderer`** renders through the real GPU shaders with no display: `render_rgba` gives pixels to assert on, `snap_png` writes a PNG to look at. See `crates/triton-engine/tests/vector_render.rs` for pixel assertions on rotation, gradients and paths.
- **From the CLI:** `mise run snap -- target/snap --surface all` and `--tree -` for the shell's real surfaces; `mise run dev` for a live nested niri session.

## Gotchas

- **`path()` with neither fill nor stroke draws nothing.** That's intended.
- **Angles are radians, clockwise from 3 o'clock.** That includes gradients: `Gradient::linear(0.0)` runs left → right and `FRAC_PI_2` runs top → bottom. Use `deg.to_radians()`.
- **`.stroke()` on a non-path element is a border.** Only solid colors work there; gradient borders are ignored.
- **`.view_box()` resizes the element only if you haven't sized it yet.** It sets the element to `w × h` while the size is still the natural one; to override, call `.size()` after `.view_box()`.
- **Clip rects are axis-aligned.** A rotated `.clip()` container clips to its bounding box. Content inside is still drawn rotated.
