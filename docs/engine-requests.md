# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

The shell has moved to everything from the 2026-11-29 engine pass that it has a use for so far. `KeyUp`, `on_modifiers`, window surfaces, `on_drag_gesture` and `scroll_x` are there and not used yet. The window role has not been run against niri; the lock role has (niri 26.04: lock, unlock, and taking over from a locker that was killed).

## Unclamped presence progress

- **Need:** `Presence` to carry the spring's own value beside the clamped `progress`.
- **Why:** surfaces enter with a spatial spring that overshoots (rise and scale). Opacity wants the clamped value, transforms want the overshoot.
- **Meanwhile:** `presence::surface` runs a second `animate_from` track with the same spring next to `presence`. Only `presence` holds a lingering surface, so the two have to be kept in step by hand.
- **Status (2026-11-30): done.** `Presence::value` is the spring's unclamped value; `progress` stays clamped. Shell: make `presence::surface` return `ctx.anim.presence(..).value` and drop its `animate_from` track. Then remove this entry.

## Scroll a node to the centre

- **Need:** an alignment on `ScrollIntoView`, at least "centre" beside today's least movement.
- **Why:** the wallpaper shelf scrolls horizontally and keeps the selection centred.
- **Meanwhile:** the shelf renders only as many thumbnails as fit and moves its window by whole items. It has no edge fade, and the wheel does nothing there.
- **Status (2026-11-30): done.** `ScrollAlign::{Nearest, Center}`; send `AppCommand::ScrollIntoViewAligned(surface, key, ScrollAlign::Center)` (headless: `HeadlessSession::scroll_into_view_aligned`, or `InteractionState::request_scroll_into_view_aligned`). Centre clamps at the ends of the content and moves even when the item is already visible. Shell: render every thumbnail in a `.scroll_x()` row with `.edge_fade(..)`, and handle the new command in `crates/triton/src/headless.rs` (its `_ => {}` arm swallows it today) and in any test driver that replays `ScrollIntoView`, like `crates/triton/tests/launcher.rs`. Then remove this entry.

## Create lock surfaces without waiting for `locked`

- **Need:** lock surfaces created as soon as the lock is requested, one per output, as `ext-session-lock-v1` expects.
- **Why:** the engine creates them only after `locked`. niri sends `locked` once every output has its surface, or after a 1 s deadline, so every lock takes that full second and shows niri's own blank in the meantime.
- **Meanwhile:** nothing; the lock is 1 s late.
- **Status (2026-11-30): done.** Lock surfaces are created on the pending lock, right after `lock` is sent. In the nested niri, `triton lock` went from request to `locked` in 0.28 s (debug build). `SessionLockEvent::Locked` now means the surfaces already exist. Shell: nothing to change as long as it lists one lock surface per output as soon as it wants the lock; check the lock in `mise run dev`, then remove this entry.

## `on_modifiers` on keyboard enter reports stale modifiers

- **Need:** the call on keyboard enter made with the modifiers held now. `wl_keyboard.modifiers` follows `enter`, so at that point the engine still has whatever it last saw, and if nothing differs no second call follows.
- **Why:** the window switcher has to know whether Alt is still down when it takes the keyboard.
- **Meanwhile:** an Alt-up report is trusted only after 30 ms without an Alt-down one.
- **Status (2026-11-30): done, not yet run against niri.** `enter` no longer reports; the `on_modifiers` for taking the keyboard comes from the `wl_keyboard.modifiers` that follows it, with what is held now, even when nothing changed. Shell: drop the 30 ms debounce in the switcher, check Alt+Tab in `mise run dev`, then remove this entry.
