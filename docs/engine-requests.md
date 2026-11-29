# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

## Where to start

Shell work paused here. By what each unblocks:

1. **Surfaces that cannot be built at all:** session lock and `xdg_toplevel` windows (lock screen, greeter, Settings, and with a locker, auto-lock and suspend on idle).
2. **Features left out:** element hover (workspace preview), key releases (own window switcher), pointer button (tray right and middle click), drag release (swipe to dismiss).
3. **Workarounds the shell carries in many places:** animation state outside `view()`, text truncation, scroll into view and horizontal scrolling, keys with nothing focused.

> **Engine pass, 2026-11-29:** every request below now has engine support. Each entry ends with a **Status** line naming the API, and `docs/engine-guide.md` (sections Input, Scrolling, Text overflow, Surfaces) shows each one in a doctest. Tests are in `crates/triton-engine/tests/shell_requests.rs`. The shell has not been migrated yet: its workarounds still work, and replacing them is the next shell task. The only shell change so far is `..SurfaceSpec::default()` on its `SurfaceSpec` literals, needed because the spec gained two fields (`kind`, `linger`).

## Observe an animation's state outside `view()`

- **Need:** `ShellApp::surfaces()` and `on_timer` must be able to ask whether a surface's `Animator` presence has finished exiting.
- **Why:** a layer surface has to stay mounted until its exit animation ends. The `Animator` is owned by the engine per surface and only reachable from `view()`.
- **Meanwhile:** the OSD and panels share an app-owned `Presence` (`crates/triton/src/presence.rs`) and the bar keeps its own `Animated`. The shell implements `is_animating` by hand, forwards `reduce_motion`, and polls a reap timer per surface. Toasts and the screenshot card keep their own timers and presence the same way.
- **Status (done):** set `SurfaceSpec::linger` (`.lingering()`) and drop the surface from `surfaces()` as soon as it is dismissed. The engine keeps it, calling `view`, until every `ctx.anim.presence(..)` in it has exited (`Animator::has_mounted_presence`), then destroys it and calls `ShellApp::on_surface_removed`. While it lingers it takes no input; listing it again revives it mid-exit; a 3 s cap reaps a view that never exits. `presence.rs`, the reap timers and the hand-written `is_animating` can go: render `ctx.anim.presence(key, open, enter, exit)` in `view` instead. Headless: `HeadlessSession::has_mounted_presence()`.

## Pointer-transparent subtree

- **Need:** an `Element` modifier that stops a subtree claiming pointer input.
- **Why:** painted elements claim input by default, and the OSD must be click-through.
- **Meanwhile:** `presence.rs` walks the finished tree and clears `captures_input` on every node, for the OSD and for panels on their way out.
- **Status (done):** `Element::input_transparent()` removes a whole subtree from the input region and the hit test; key handlers inside still work. Lingering surfaces are made input-transparent automatically, so `presence::input_transparent` can be replaced by `.input_transparent()` on the OSD root, and dropped for panels once they use `linger`.

## Headless snapshot of several surfaces together

- **Need:** composite several surfaces of one app into one PNG, placed by their anchors and margins on a virtual output.
- **Why:** spacing between surfaces, such as a panel against the bar it hangs from, can only be judged in the nested session.
- **Meanwhile:** `--snap` writes one PNG per surface, and cross-surface gaps are checked from `--tree` rects.
- **Status (engine side done; `--snap` wiring open):** engine primitives only. `triton_engine::place_surface(spec, size, output)` gives a surface's rect from its anchor and margins, and `composite_surfaces(output, scale, backdrop, &[CompositeLayer { at, size, rgba }])` stacks rendered surfaces into one RGBA image for `write_png`. Not wired into `triton --snap` yet. Suggested shape: a `--composite <png>` flag that renders each surface with `HeadlessRenderer::render_rgba` over a transparent backdrop, places it with `place_surface` on the `--size` output, and composites once at the end.

## Single-line text truncation

- **Need:** an ellipsis (or built-in fade) for a text leaf that is narrower than its content.
- **Why:** SSIDs, device names, media titles, app names and notification summaries are arbitrary length. Today the shell has to measure with the `TextEngine` and add an edge fade itself, per call site.
- **Meanwhile:** callers clip a fixed-width wrapper and, where it matters, measure and fade.
- **Status (done):** `text(..).truncate()` (ellipsis, cut on a glyph cluster) or `.text_overflow(TextOverflow::Fade(px))` (clip plus trailing fade). Either mode also sets `min-width: 0`, so the leaf shrinks inside a row instead of pushing siblings out; drop the fixed-width wrappers. `TextEngine::ellipsize(text, font, width)` returns the cut string (cached) for custom layouts. Single-line text only; `text_wrap` leaves ignore it.

## Scroll a node into view, and see scroll events

- **Need:** an `AppCommand` (or element modifier) that scrolls a `scroll_y` container so a given child is visible, or a wheel event the app can handle.
- **Why:** keyboard selection in the launcher, and later clipboard history and the switcher, moves past the visible rows. The engine owns the scroll offset, so the app cannot follow the selection. The bar also wants the wheel itself: over the workspaces to change workspace, over the status pill to step the volume.
- **Meanwhile:** the launcher renders its own window of rows that follows the selection, which means the mouse wheel does not scroll it.
- **Status (done):** `AppCommand::ScrollIntoView(surface, row_key)` from `update` (or `InteractionState::request_scroll_into_view` / `HeadlessSession::scroll_into_view`) scrolls every container around the keyed element by the least amount that shows it, padding included, on the next frame. The new offset applies to the same frame. For the wheel, `Element::on_scroll(|ScrollDelta { dx, dy }| Option<Msg>)` takes steps first: return `None` to pass a step to the scroller below. The launcher can render all rows in a `scroll_y()` again. The bar can put `on_scroll` on the workspace row and the status pill. Discrete wheel clicks arrive as 36 px steps.

## Keys with nothing focused

- **Need:** unfocused keys should go to a handler the surface names (or its root), not to whichever `on_key` was painted last.
- **Why:** the fallback walks handlers from the top of the paint order, so an idle text field inside a panel swallows the panel's own arrow keys.
- **Meanwhile:** a reply field only gets its `on_key` while it is focused.
- **Status (done):** `Element::on_surface_key(..)` on the surface root. Key order is now: the focused `on_key`, then `on_surface_key` handlers from the top of the paint order, then the remaining `on_key` handlers. `on_surface_key` doesn't make the element focusable or claim input. The reply field can keep its `on_key` permanently. Panels that put `on_key` on their root should move it to `on_surface_key`.

## Know when an element is hovered from `update`

- **Need:** a message when the pointer enters or leaves an element (`on_hover`), or at least pointer motion in `ShellApp`.
- **Why:** hover is only visible in `view` (`is_hovered_within`) and as whole-surface enter and leave. The workspace preview popover opens by hovering one pill in the bar, and holding one toast, rather than the whole stack, needs the same.
- **Meanwhile:** there is no preview popover, and toasts pause together while the pointer is anywhere on their surface.
- **Status (done):** `Element::on_hover(|inside: bool| Msg)` fires on pointer enter and leave of that element or its descendants (the `is_hovered_within` test; needs `.id(..)`). That covers the workspace-pill preview and holding one toast: pause its timer on `true`, resume on `false`.

## Key releases and modifier state

- **Need:** an `InputEvent::KeyUp`, and the modifiers held when a surface takes the keyboard.
- **Why:** a window switcher commits when `Alt` is let go, and clipboard history would reveal a hidden entry while `Alt` is held.
- **Meanwhile:** triton ships no switcher of its own. niri's `recent-windows` does `Alt+Tab`, themed by `triton/colors.kdl`. Revisit with live previews.
- **Status (done):** `InputEvent::KeyUp { key, modifiers }` reaches key handlers in the same order as `KeyDown`. Modifier keys map to the new `Key::Alt`, `Key::Ctrl`, `Key::Shift` and `Key::Super`, and `modifiers` is the state after the release. `InteractionState::modifiers()` is live in `view`. `ShellApp::on_modifiers(id, Modifiers, now)` fires when a surface takes the keyboard (with what is already held, e.g. `Alt` from the `Alt+Tab` that opened it) and on every change while it has focus. Also new: `Key::PageUp` and `Key::PageDown`. Scripts: `{"type": "key_up", "key": "Alt"}`.

## Lock, greeter and settings surfaces

- **Need:** `ext-session-lock-v1` surfaces, and plain `xdg_toplevel` windows, beside layer surfaces.
- **Why:** the lock screen must be a session lock (a layer surface that looks like one is not safe), and the Settings app is an ordinary window.
- **Meanwhile:** neither is built. The shell asks logind to lock and relies on whatever locker is installed.
- **Status (done; not yet run against niri):** `SurfaceKind::Lock` (`SurfaceSpec::lock(namespace, Some(output))`, one per output) locks the session with `ext-session-lock-v1` while any lock surface is listed, creates the surfaces once the compositor confirms, and unlocks after the last one is gone (lingering lock surfaces keep it locked until their exit ends). `ShellApp::on_session_lock` reports `Locked`, `Denied` (refused, protocol missing, or ended by the compositor) and `Unlocked`. `SurfaceKind::Window(WindowSpec { title, app_id, min_size })` (`SurfaceSpec::window(spec, (w, h))`) makes an `xdg_toplevel` that the compositor sizes; `ShellApp::on_close_requested` reports the close request. Neither role has been run against niri yet. Try the lock first in `mise run dev`, which is isolated. The headless session renders their views the same as a `Fixed` or `Stretch` surface.

## Which pointer button was pressed

- **Need:** handlers that see the button (`on_secondary_click`, or the code passed to `on_click`). Today every button fires `on_click`.
- **Why:** tray icons show their menu on right click and have a second action on middle click; a right click anywhere currently does the primary action.
- **Meanwhile:** tray menus open from a button on the tile's corner or `Shift+Enter`, and `SecondaryActivate` is not reachable.
- **Status (done):** `Element::on_secondary_click(..)` and `on_middle_click(..)`. `on_click` is the primary button only now, so a right click on an element without `on_secondary_click` does nothing, where it used to fire the primary action. `PointerButton` names the buttons. Headless: `click_key(key, PointerButton::Secondary)`; scripts take `"button": "right" | "middle"`.

## Horizontal scrolling

- **Need:** `scroll_x`, with scroll-into-view.
- **Why:** shelves such as the wallpaper picker's.
- **Meanwhile:** the shelf shows as many as fit and moves by whole items to keep the selection near the middle; the pointer wheel does nothing.
- **Status (done):** `Element::scroll_x()` (keyed): children keep their width, horizontal wheel and touchpad steps scroll it, vertical wheel steps do too when the container doesn't also scroll vertically, a thumb is drawn along the bottom, `edge_fade` left and right follow the offset, and `ScrollIntoView` works on it. Offset: `InteractionState::scroll_offset_x(key)`. Headless: `scroll_x_key`; scripts: `"type": "scroll_x", "delta_x"`.

## Drag start and release

- **Need:** `on_drag` told where the press began and when it ends.
- **Why:** swiping a toast or the screenshot card away follows the pointer, then either leaves or springs back.
- **Meanwhile:** no swipe; cards leave by their close button or timer.
- **Status (done):** `Element::on_drag_gesture(|DragEvent { phase, origin, pos, rect }| Option<Msg>)` reports `DragPhase::Start` on press, `Move` while held (even outside the element) and `End` on release, each with where the press began (`DragEvent::delta()`). With `on_click` on the same element, a release within 4 px of the press counts as a click too (after `End`), so a swipeable toast stays clickable. The plain `on_drag` is unchanged.
