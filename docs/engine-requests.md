# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

The shell has moved to everything from the 2026-11-29 engine pass that it has a use for so far. `KeyUp`, `on_modifiers`, window surfaces, `on_drag_gesture` and `scroll_x` are there and not used yet. The window role has not been run against niri; the lock role has (niri 26.04: lock, unlock, and taking over from a locker that was killed).

## Hover and press that ease

`hover_bg`, `press_bg` and `press_scale` are applied in paint the moment the pointer state changes (`ui/paint/`), so a hover fill blinks on and a pressed control jumps to its smaller size and back. The motion rules want both eased: state layers in and out over about `80 ms` on `OUT_STRONG`, the press scale down on a fast spatial spring and back on the same, interruptible. Paint has no animator, so this needs the interaction state to carry a progress per key (or the build pass to resolve it through `Animator`). Meanwhile kit controls that matter (toggle tiles, switches, segmented buttons) drive their fills through `Animator::color` themselves, and plain rows and buttons snap.

## Tweens the shell keeps itself

The wallpaper crossfade (`crates/triton/src/theme/wallpaper.rs`, `Crossfade { start, duration }`) works out its own progress and settling, so it has no reduced motion and the shell has to answer `ShellApp::is_animating` for that surface by hand. The engine's `Animator` already runs tweens with reduced motion and keeps frames coming. Needed: a tween on `Animator` the wallpaper can drive an image's opacity with (a keyed `Animator::value` towards 1.0 from the moment the new image is ready would do), so the crossfade and the per-role `is_animating` go. Meanwhile the shell keeps `Crossfade`.

## Charts that fit the box they get

`polyline` takes points in surface pixels, so the System Monitor charts (`crates/triton/src/system_monitor/pages.rs`) work out their width from the page (`width - 2.0 * ROW_PAD`, `cell - 2.0 * ROW_PAD`) and break when a padding token changes. Paths already have `.view_box(w, h)` and scale to their laid-out box; polylines do not. Needed: a polyline in a view box that scales to its box (`.view_box` on a polyline, or `polyline(..).fit()`), so a chart can be `.w_full()` and the arithmetic goes. Meanwhile the pages size charts by hand.

## A scroller's own scrollbar gutter

`scroll_area` (`crates/triton-kit/src/surface.rs`) keeps its scrollbar out of the rows by reaching into its parent's right padding with a negative margin (`ScrollAreaOptions::bleed`), so the parent must be a column at least that padded, which nothing checks. A parent with less padding clips the thumb or overflows. The engine could reserve a gutter for the scrollbar inside the scroll container (content laid out `width - gutter` wide, the thumb drawn in the gutter), which would let `bleed` go.

## Click handlers that print

`ClickHandler<M>` is a bare `Box<dyn Fn() -> M>`, so every kit spec struct that holds one writes its `Debug` by hand (about fifteen of them, `crates/triton-kit/src/*.rs`). A newtype in the engine with a `Debug` that prints `ClickHandler` (and `From<F: Fn() -> M>`) would let them derive it.

## A size that springs to fit its content

The OSD pill (`crates/triton/src/surfaces/osd.rs`) animates its width, so it must know how wide its content is before layout: it measures each text with `TextEngine::measure_caret_x` and asks the kit for a button's width (`triton_kit::button_width`), then adds the gaps by hand. Needed: a node whose width (or height) springs towards its intrinsic size (`.w_auto_animated(key, spring)` or the like), resolved in layout, so `measure`, `button_width` and the hand-added gaps go. Meanwhile the OSD measures.

## A text-input object only where text is typed

The runtime enables the `zwp_text_input_v3` object on every keyboard `Enter` (`crates/triton-engine/src/platform/`), including surfaces with no text field (the bar, the OSD), and never sends `set_cursor_rectangle`, so an input method's popup opens at the surface's corner. Needed: enable it only while the focused node is a text input (a `NodeFlags::TEXT_INPUT` on the interaction state's focused key) and send the caret's rect from paint. Meanwhile typing works, but the IME popup sits in the wrong place.

## Images that damage only where they are drawn

Any change in `ImageStore` marks every surface for a full repaint, so a screencopy preview or a new album cover repaints the bar, the wallpaper and the Settings window in full. Needed: a generation per image, carried in `DrawBatch::Images`, so `diff_bounds` sees which rects changed and the blanket full repaint goes. Meanwhile it is correct (full repaints reach every buffer in the age history since audit 2) but costly; audit 3 should measure it.

## One output and surface model for the runtime and `HeadlessSession`

`HeadlessSession::{set_outputs, add_output, remove_output}` handles outputs with its own code, so tests of hotplug pass through code the real runtime does not run (the runtime's unplug bug fixed in audit 2 had no test that could see it). Needed: the pure parts of the runtime (output diffing, which surface goes on which output, the linger decision, `SurfaceSize::avail`) as functions both call, tested directly. Meanwhile the shell's hotplug tests check the shell's half only.
