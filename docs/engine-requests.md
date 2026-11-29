# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

The shell has moved to everything from the 2026-11-29 engine pass that it has a use for so far. `KeyUp`, `on_modifiers`, window surfaces, `on_drag_gesture` and `scroll_x` are there and not used yet. The window role has not been run against niri; the lock role has (niri 26.04: lock, unlock, and taking over from a locker that was killed).

## Unclamped presence progress

- **Need:** `Presence` to carry the spring's own value beside the clamped `progress`.
- **Why:** surfaces enter with a spatial spring that overshoots (rise and scale). Opacity wants the clamped value, transforms want the overshoot.
- **Meanwhile:** `presence::surface` runs a second `animate_from` track with the same spring next to `presence`. Only `presence` holds a lingering surface, so the two have to be kept in step by hand.

## Scroll a node to the centre

- **Need:** an alignment on `ScrollIntoView`, at least "centre" beside today's least movement.
- **Why:** the wallpaper shelf scrolls horizontally and keeps the selection centred.
- **Meanwhile:** the shelf renders only as many thumbnails as fit and moves its window by whole items. It has no edge fade, and the wheel does nothing there.

## Create lock surfaces without waiting for `locked`

- **Need:** lock surfaces created as soon as the lock is requested, one per output, as `ext-session-lock-v1` expects.
- **Why:** the engine creates them only after `locked`. niri sends `locked` once every output has its surface, or after a 1 s deadline, so every lock takes that full second and shows niri's own blank in the meantime.
- **Meanwhile:** nothing; the lock is 1 s late.

## Flush the connection on `AppCommand::Quit`

- **Need:** requests already made to reach the compositor before the loop ends (a flush, better a roundtrip, after `event_loop.run`).
- **Why:** `Quit` stops the loop mid-dispatch. A locker that unlocks and quits at once can lose `unlock_and_destroy`, and the session stays locked with nothing to unlock it.
- **Meanwhile:** `triton lock` waits `200 ms` after `Unlocked` before quitting, so the loop goes round once and flushes.

## Glyphs under a scale transform are misplaced (bug)

- **Need:** text and icons placed by the transformed origin alone. `paint_node` passes `TextEngine::layout_glyphs` an origin that has already been through the transform (`placed.x`, `placed.y`) with `eff_scale`, and `layout_glyphs` multiplies the origin by that scale again. It should multiply the origin by the display scale and only the glyph offsets by `tf.scale`.
- **Why:** under `SubtreeTransform::scaling(s)` every glyph lands `(s - 1) × its position on the surface` away from its box. It shows in every scale-in entrance, and ruled out lifting the switcher's selected card by 4%.
- **Meanwhile:** the switcher marks its selection with fill and ring only.

## `on_modifiers` on keyboard enter reports stale modifiers

- **Need:** the call on keyboard enter made with the modifiers held now. `wl_keyboard.modifiers` follows `enter`, so at that point the engine still has whatever it last saw, and if nothing differs no second call follows.
- **Why:** the window switcher has to know whether Alt is still down when it takes the keyboard.
- **Meanwhile:** an Alt-up report is trusted only after 30 ms without an Alt-down one.
