# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

The shell has moved to everything from the 2026-11-29 engine pass that it has a use for so far. `KeyUp`, `on_modifiers`, lock and window surfaces, `on_drag_gesture` and `scroll_x` are there and not used yet. Neither the lock nor the window role has been run against niri.

## Unclamped presence progress

- **Need:** `Presence` to carry the spring's own value beside the clamped `progress`.
- **Why:** surfaces enter with a spatial spring that overshoots (rise and scale). Opacity wants the clamped value, transforms want the overshoot.
- **Meanwhile:** `presence::surface` runs a second `animate_from` track with the same spring next to `presence`. Only `presence` holds a lingering surface, so the two have to be kept in step by hand.

## Scroll a node to the centre

- **Need:** an alignment on `ScrollIntoView`, at least "centre" beside today's least movement.
- **Why:** the wallpaper shelf scrolls horizontally and keeps the selection centred.
- **Meanwhile:** the shelf renders only as many thumbnails as fit and moves its window by whole items. It has no edge fade, and the wheel does nothing there.
