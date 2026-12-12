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
        .bg(Rgba::from_rgba(0.1, 0.1, 0.12, 1.0))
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
| Paint | `.bg(color)`, `.bg_gradient(g)` / `.fill(color or gradient)`, `.border(w, color)`, `.rounded(r)`, `.shadow(..)`, `.top_highlight(c)`, `.blur_behind()` (a material, fill plus highlight, border and blur, is the kit's `MaterialExt::material(m, &theme)`) |
| State layers | `.hover_bg(c)`, `.press_bg(c)`, `.press_scale(s)`: the fills ease in and out over 80 ms and the press scale springs, on the surface's animator (the one-shot `layout_and_paint` shows them at once); a control's M3 hover and press layers are the kit's `StateLayerExt::state_layers(fill, ink)` |
| Interaction | `.id(key)` + `.on_click(..)`, `.on_secondary_click(..)`, `.on_middle_click(..)`, `.on_drag_gesture(..)`, `.on_hover(..)`, `.on_scroll(..)`, `.hoverable()`, `.focusable()` |
| Keys | `.on_key(..)` (focusable), `.on_surface_key(..)` (surface-wide) |
| Scrolling | `.scroll_y()`, `.scroll_x()`, `InteractionState::request_scroll_into_view` / `AppCommand::ScrollIntoView`, `ScrollAlign::Center` via the `_aligned` forms |
| Pointer pass-through | `.input_transparent()` (subtree), `.input_opaque()` (blocks below) |
| Long single-line text | `.truncate()` or `.text_overflow(TextOverflow::Fade(px))` |
| Leaves | `text(..)`, `icon(..)`, `image(..)`, `path(..)`, `polyline(..)` |
| Whole-subtree motion | `.transform(SubtreeTransform)`, `.opacity(a)` |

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
        if app.open { Rgba::from_rgba(0.2, 0.3, 0.6, 1.0) } else { Rgba::from_rgba(0.1, 0.1, 0.1, 1.0) },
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
            // `value` carries the spring's overshoot for the scale; `progress` is clamped for opacity.
            .transform(SubtreeTransform::scaling(0.9 + 0.1 * p.value).with_opacity(p.progress))
    });
    col().child_opt(toast)
}

let mut s = HeadlessSession::<()>::new((300.0, 100.0), 1.0);
s.render(|ctx| view(true, ctx));
s.advance(Duration::from_secs(1));
s.render(|ctx| view(false, ctx)); // still mounted while it animates out
assert!(s.frame().nodes.iter().any(|n| n.key == Some("toast".into())));
```

### Loops and keyframes

```rust
use std::f32::consts::TAU;
use std::time::Duration;
use triton_engine::{Easing, HeadlessSession, Keyframes, Repeat, SubtreeTransform, box_, Rgba};

let mut s = HeadlessSession::<()>::new((100.0, 100.0), 1.0);
s.render(|ctx| {
    // Phase in 0..1 that wraps every period: spinners, shimmer, wave phase.
    let spin = ctx.anim.phase("spinner", true, Duration::from_millis(900), triton_engine::Spring::SPATIAL);
    // Multi-stop sequences with per-segment easing, repeat and direction.
    let pulse = Keyframes::new(Duration::from_millis(900), 1.0_f32)
        .at(0.15, 1.15, Easing::EASE_OUT)
        .at(0.4, 1.0, Easing::STANDARD)
        .at(1.0, 1.0, Easing::Linear)
        .repeat(Repeat::Forever);
    let scale = ctx.anim.keyframes_with_trigger("heart", &pulse, 0);
    box_()
        .size(40.0, 40.0)
        .bg(Rgba::WHITE)
        .transform(SubtreeTransform::rotation(spin * TAU).scaled(scale))
});
```

Restart a sequence by passing a changing trigger to `keyframes_with_trigger(key, &kf, counter)`.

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
            .bg(Rgba::from_rgba(0.2, 0.4, 0.9, 1.0))
            .transform(SubtreeTransform::rotation(tilt).scaled(1.05))
            .child(text("tilted", FontSpec::ui(14.0), Rgba::WHITE)),
    )
});
let card = s.frame().nodes.iter().find(|n| n.key == Some("card".into())).unwrap();
assert!((card.rotation - PI / 12.0).abs() < 1e-4);
```

The constructors are `translation`, `rotation` and `scaling`; the chainable modifiers are `.translated`, `.rotated`, `.scaled` and `.with_opacity`.

## Gradients and vector paths

Use `Gradient::linear(angle)` with `.stop(offset, color)` or `.colors([..])`.
Paths take SVG path data or explicit line, quadratic and cubic commands.
Use a view box to scale the path to the available space.

```rust
use triton_engine::{Element, Gradient, Path, Rgba, path};

let check: Element<()> = path(Path::svg("M4 12L9 17L20 6"))
    .view_box(24.0, 24.0)
    .stroke(2.0, Gradient::linear(0.0).colors([Rgba::WHITE, Rgba::TRANSPARENT]));
```

For menus, `BuiltFrame::popover` looks up a trigger by key and places
the measured menu within the usable viewport. For triggers on a separate
surface, pass their coordinates in the destination space to `Rect::popover`.

## Performance rules

The engine is cheap when you let its caches work.

- **Paths:**
  - A path is rasterized once and cached by geometry, scale and quarter-pixel phase. Moving, fading, rotating or recoloring it afterwards costs one textured quad per frame.
  - Changing the geometry or `view_box` re-rasterizes that path.
  - Prefer `SubtreeTransform::rotation` over `Path::rotated` for spinning things: the transform rotates on the GPU and never re-rasterizes.
- **Boxes, borders, shadows and gradients** are pure GPU SDF math with no rasterization, so animate them freely.
- **Text** is shaped once per (string, font, width) and glyphs are cached. Animating `scale` re-rasterizes glyphs at quantized steps only.
- **Keys are cheap.** Give list rows stable keys so animations and hover follow the data, not the index.
- **Frames:** don't request them yourself. The `Animator` keeps frames coming only while values move, and infinite keyframes keep them coming until they leave the tree.

## Input

Every handler returns a message for `update`; none of them touch app state directly.

- **Buttons.** `.on_click` is the primary button only. `.on_secondary_click` and `.on_middle_click` take the others; a right click on an element without one does nothing.
- **Hover.** `.on_hover(|inside| ..)` fires on enter and leave, counting descendants (the `is_hovered_within` test). It needs `.id(..)`.
- **Wheel.** `.on_scroll(|d| ..)` sees wheel and touchpad steps. Return `Some` to consume one, or `None` to let it reach the scroll container below.
- **Drags.** `.on_drag_gesture(|e| ..)` reports `Start`, `Move` and `End`, each with where the press began, or `Cancel` instead of `End` when the pointer leaves the surface before the release (the compositor took it). If the element also has `.on_click`, a release within 4 px of the press counts as a click.
- **Letting another app come forward.** `AppCommand::RequestActivation(n)` asks for an xdg-activation token on the strength of the latest click or key press; it arrives at `ShellApp::on_activation_token(n, token)`, `None` when none can be had. Push the command before removing the surface that was clicked.
- **Recording a shortcut.** `AppCommand::RecordShortcut(Some(id))` asks the compositor to leave its own binds alone while `id` has the keyboard (`keyboard-shortcuts-inhibit`) and sends each key pressed to `ShellApp::on_chord` instead of the UI, as the unshifted xkb name and the modifiers held (`Super+Shift+1`, not `!`). End it with `RecordShortcut(None)`.
- **Click-through.** `.input_transparent()` takes a whole subtree out of the input region and the hit test.
- **Keys.** `on_key` makes an element focusable and gets keys first while it is focused. `on_surface_key` gets every key nothing focused handled, before the other `on_key` handlers, so put it on the surface root. Key handlers also receive `InputEvent::KeyUp`, with `Key::Alt`, `Key::Ctrl`, `Key::Shift` and `Key::Super` for the modifier keys. `ctx.interaction.modifiers()` holds the live state, and `ShellApp::on_modifiers` reports it in `update`, including when a surface takes the keyboard with `Alt` already down.

```rust
use triton_engine::{
    DragEvent, DragPhase, HeadlessSession, InputEvent, Key, PointerButton, Rgba, box_, col, row,
};

#[derive(Debug, PartialEq)]
enum Msg { Open, Menu, Preview(bool), Workspace(f32), Swipe(f32), Released, Next }

let mut s = HeadlessSession::<Msg>::new((300.0, 100.0), 1.0);
s.render(|_| {
    col()
        .on_surface_key(|e| match e {
            InputEvent::KeyDown { key: Key::Down, .. } => Some(Msg::Next),
            InputEvent::KeyUp { key: Key::Alt, .. } => Some(Msg::Released),
            _ => None,
        })
        .child(
            row()
                .child(
                    box_().id("tile").size(100.0, 40.0).bg(Rgba::WHITE)
                        .on_click(|| Msg::Open)
                        .on_secondary_click(|| Msg::Menu)
                        .on_hover(Msg::Preview)
                        .on_scroll(|d| Some(Msg::Workspace(d.dy))),
                )
                .child(
                    box_().id("toast").size(150.0, 40.0).bg(Rgba::WHITE).on_drag_gesture(
                        |e: DragEvent| (e.phase == DragPhase::End).then(|| Msg::Swipe(e.delta().0)),
                    ),
                ),
        )
});
assert_eq!(s.click_key("tile", PointerButton::Secondary).unwrap(), [Msg::Preview(true), Msg::Menu]);
assert_eq!(s.scroll_key("tile", 36.0).unwrap(), [Msg::Workspace(36.0)]);
assert_eq!(s.drag_key("toast", (0.2, 0.5), (0.9, 0.5)).unwrap(), [Msg::Preview(false), Msg::Swipe(105.0)]);
assert_eq!(s.send_key(Key::Down, None), [Msg::Next]);
assert_eq!(s.send_key_up(Key::Alt, Default::default()), [Msg::Released]);
```

## Scrolling

`.scroll_y()` and `.scroll_x()` make a keyed container scroll. Its children keep their size, and the engine owns the offset (`ctx.interaction.scroll_offset(key)` / `scroll_offset_x(key)`). A vertical wheel step moves a horizontal-only container sideways.

To follow a keyboard selection, ask for the selected row to be brought into view: `AppCommand::ScrollIntoView(surface, row_key)` from `update`, or `InteractionState::request_scroll_into_view` headless. On the next frame every scroll container around the row moves by the least amount that shows it, including the container's padding. Nothing moves if the row is already visible. The new offset applies to the same frame, and the wheel keeps working. A request for something inside a fully transparent subtree, as on the first frame of an entrance, waits until it shows.

To keep a selection centred instead (a shelf, a carousel), use `AppCommand::ScrollIntoViewAligned(surface, key, ScrollAlign::Center)` or `request_scroll_into_view_aligned`. The element's centre goes to the viewport's centre, clamped at the ends of the content, and it moves even when the element is already visible.

```rust
use triton_engine::{HeadlessSession, NodeKey, box_, col};

let list = || col().id("list").size(200.0, 100.0).scroll_y()
    .children((0..10).map(|i| box_().id(("row", i)).size(200.0, 40.0)));
let mut s = HeadlessSession::<()>::new((200.0, 100.0), 1.0);
s.render(|_| list());
s.scroll_into_view(("row", 5));
s.render(|_| list());
assert_eq!(s.interaction().scroll_offset(NodeKey::named("list")), 140.0);
```

## Text overflow

A single-line `text` leaf draws its whole run by default. `.truncate()` ends it in `…`, cut on a glyph cluster, and `.text_overflow(TextOverflow::Fade(24))` clips it and fades the last 24 px. Either mode also lets the leaf shrink below its natural width in a row (`min-width: 0`), so give the row a width and the text takes what is left. `TextEngine::ellipsize` returns the cut string when you need it yourself.

```rust
use triton_engine::{FontSpec, HeadlessSession, Rgba, box_, row, text};

let mut s = HeadlessSession::<()>::new((200.0, 40.0), 1.0);
let frame = s.render(|_| {
    row().w(200.0)
        .child(text("A network name far too long for the row", FontSpec::ui(14.0), Rgba::WHITE)
            .id("ssid").truncate())
        .child(box_().size(24.0, 24.0).flex_shrink(0.0))
});
assert!(frame.node_by_key("ssid".into()).unwrap().rect.w <= 176.5);
```

## Surfaces

`ShellApp::surfaces()` lists `SurfaceSpec`s. A spec is a layer surface by default. Two other `SurfaceKind`s exist:

- **`SurfaceSpec::lock(namespace, output)`** creates an `ext-session-lock-v1` surface, one per output. Listing any lock surface locks the session. The lock surfaces are created as soon as the lock is requested, so list one per output at once: the compositor confirms the lock (`Locked`) when every output has one drawn. The session unlocks when the last one leaves `surfaces()`. `ShellApp::on_session_lock` reports `Locked`, `Denied` (refused, the protocol is missing, or the compositor ended the lock) and `Unlocked`.
- **`SurfaceSpec::window(WindowSpec { title, app_id, min_size }, size)`** creates a plain `xdg_toplevel` window. The compositor sizes it after the first configure. `ShellApp::on_close_requested` reports the close button; the window closes only when the app drops it.

**Exit animations without bookkeeping.** Set `.lingering()` (`linger: true`) and drop the surface from `surfaces()` as soon as it is dismissed. The engine keeps it, still calling `view`, until every `ctx.anim.presence(..)` in it has finished exiting, then destroys it and calls `ShellApp::on_surface_removed`. The view only has to pass `visible = false` once the app state says closed. While it lingers the surface takes no pointer or keyboard input. Listing it again revives it mid-exit, and a 3 s cap reaps a view that never exits. `HeadlessSession::has_mounted_presence()` is the same test, for headless use.

**Several surfaces in one image.** `place_surface(spec, size, output)` applies the layer-shell anchor and margin rules. `composite_surfaces(output, scale, backdrop, layers)` stacks rendered surfaces (e.g. from `HeadlessRenderer::render_rgba` over a transparent backdrop) into one RGBA image for `write_png`. That is how to check the gap between a panel and the bar it hangs from.

```rust
use triton_engine::{SurfaceAnchor, SurfaceMargin, SurfaceSize, SurfaceSpec, place_surface};

let bar = SurfaceSpec {
    anchor: SurfaceAnchor::TOP | SurfaceAnchor::LEFT | SurfaceAnchor::RIGHT,
    margin: SurfaceMargin { top: 8, right: 8, left: 8, ..SurfaceMargin::default() },
    sizing: SurfaceSize::Fixed(0, 40),
    ..SurfaceSpec::default()
};
let panel = SurfaceSpec {
    anchor: SurfaceAnchor::TOP | SurfaceAnchor::RIGHT,
    margin: SurfaceMargin { top: 56, right: 12, ..SurfaceMargin::default() },
    ..SurfaceSpec::default().lingering()
};
let (b, p) = (place_surface(&bar, (0.0, 40.0), (1920.0, 1080.0)),
              place_surface(&panel, (360.0, 400.0), (1920.0, 1080.0)));
assert_eq!(p.y - (b.y + b.h), 8.0); // gap between bar and panel
```

## Testing without a compositor

- **`HeadlessSession`** runs layout, paint and animation with a virtual clock:
  - `render`, `advance(dt)`, `is_animating`;
  - input: `tap_key("id")`, `click_key(key, PointerButton::Secondary)`, `hover_key`, `drag_key`, `scroll_key`, `scroll_x_key`, `send_key`, `send_key_up`, `scroll_into_view`, `scroll_into_view_aligned`;
  - scripts also take `"type": "scroll_x"` (`delta_x`), `"key_up"` (with `alt`/`ctrl`/`shift`/`logo` flags held afterwards) and `"button": "right" | "middle"`;
  - inspection: `frame().nodes` (semantic tree with rects, rotation, opacity, kinds) and `tree_json()`.
- **`HeadlessRenderer`** renders through the real GPU shaders with no display: `render_rgba` gives pixels to assert on, `snap_png` writes a PNG to look at. See `crates/triton-engine/tests/vector_render.rs` for pixel assertions on rotation, gradients and paths.
- **From the CLI:** `mise run snap -- target/snap --all` and `--tree -` for the shell's real surfaces; `mise run dev` for a live nested niri session.

## Gotchas

- **`path()` with neither fill nor stroke draws nothing.** That's intended.
- **Angles are radians, clockwise from 3 o'clock.** That includes gradients: `Gradient::linear(0.0)` runs left → right and `FRAC_PI_2` runs top → bottom. Use `deg.to_radians()`.
- **`.stroke()` on a non-path element is a border.** Only solid colors work there; gradient borders are ignored.
- **`.view_box()` resizes the element only if you haven't sized it yet.** It sets the element to `w × h` while the size is still the natural one; to override, call `.size()` after `.view_box()`.
- **Clip rects are axis-aligned.** A rotated `.clip()` container clips to its bounding box. Content inside is still drawn rotated.
- **A `.clip()` on a `.rounded()` element clips to its corners**, so a graph or image fills a rounded box edge to edge. One rounded clip applies at a time: inside two, the inner one wins.
