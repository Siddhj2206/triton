# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

## Where to start

Shell work paused here. By what each unblocks:

1. **Surfaces that cannot be built at all:** session lock and `xdg_toplevel` windows (lock screen, greeter, Settings, and with a locker, auto-lock and suspend on idle).
2. **Features left out:** element hover (workspace preview), key releases (own window switcher), pointer button (tray right and middle click), drag release (swipe to dismiss).
3. **Workarounds the shell carries in many places:** animation state outside `view()`, text truncation, scroll into view and horizontal scrolling, keys with nothing focused.

## Observe an animation's state outside `view()`

- **Need:** `ShellApp::surfaces()` and `on_timer` must be able to ask whether a surface's `Animator` presence has finished exiting.
- **Why:** a layer surface has to stay mounted until its exit animation ends. The `Animator` is owned by the engine per surface and only reachable from `view()`.
- **Meanwhile:** the OSD and panels share an app-owned `Presence` (`crates/triton/src/presence.rs`) and the bar keeps its own `Animated`. The shell implements `is_animating` by hand, forwards `reduce_motion`, and polls a reap timer per surface. Toasts and the screenshot card keep their own timers and presence the same way.

## Pointer-transparent subtree

- **Need:** an `Element` modifier that stops a subtree claiming pointer input.
- **Why:** painted elements claim input by default, and the OSD must be click-through.
- **Meanwhile:** `presence.rs` walks the finished tree and clears `captures_input` on every node, for the OSD and for panels on their way out.

## Headless snapshot of several surfaces together

- **Need:** composite several surfaces of one app into one PNG, placed by their anchors and margins on a virtual output.
- **Why:** spacing between surfaces, such as a panel against the bar it hangs from, can only be judged in the nested session.
- **Meanwhile:** `--snap` writes one PNG per surface, and cross-surface gaps are checked from `--tree` rects.

## Single-line text truncation

- **Need:** an ellipsis (or built-in fade) for a text leaf that is narrower than its content.
- **Why:** SSIDs, device names, media titles, app names and notification summaries are arbitrary length. Today the shell has to measure with the `TextEngine` and add an edge fade itself, per call site.
- **Meanwhile:** callers clip a fixed-width wrapper and, where it matters, measure and fade.

## Scroll a node into view, and see scroll events

- **Need:** an `AppCommand` (or element modifier) that scrolls a `scroll_y` container so a given child is visible, or a wheel event the app can handle.
- **Why:** keyboard selection in the launcher, and later clipboard history and the switcher, moves past the visible rows. The engine owns the scroll offset, so the app cannot follow the selection. The bar also wants the wheel itself: over the workspaces to change workspace, over the status pill to step the volume.
- **Meanwhile:** the launcher renders its own window of rows that follows the selection, which means the mouse wheel does not scroll it.

## Keys with nothing focused

- **Need:** unfocused keys should go to a handler the surface names (or its root), not to whichever `on_key` was painted last.
- **Why:** the fallback walks handlers from the top of the paint order, so an idle text field inside a panel swallows the panel's own arrow keys.
- **Meanwhile:** a reply field only gets its `on_key` while it is focused.

## Know when an element is hovered from `update`

- **Need:** a message when the pointer enters or leaves an element (`on_hover`), or at least pointer motion in `ShellApp`.
- **Why:** hover is only visible in `view` (`is_hovered_within`) and as whole-surface enter and leave. The workspace preview popover opens by hovering one pill in the bar, and holding one toast, rather than the whole stack, needs the same.
- **Meanwhile:** there is no preview popover, and toasts pause together while the pointer is anywhere on their surface.

## Key releases and modifier state

- **Need:** an `InputEvent::KeyUp`, and the modifiers held when a surface takes the keyboard.
- **Why:** a window switcher commits when `Alt` is let go, and clipboard history would reveal a hidden entry while `Alt` is held.
- **Meanwhile:** triton ships no switcher of its own. niri's `recent-windows` does `Alt+Tab`, themed by `triton/colors.kdl`. Revisit with live previews.

## Lock, greeter and settings surfaces

- **Need:** `ext-session-lock-v1` surfaces, and plain `xdg_toplevel` windows, beside layer surfaces.
- **Why:** the lock screen must be a session lock (a layer surface that looks like one is not safe), and the Settings app is an ordinary window.
- **Meanwhile:** neither is built. The shell asks logind to lock and relies on whatever locker is installed.

## Which pointer button was pressed

- **Need:** handlers that see the button (`on_secondary_click`, or the code passed to `on_click`). Today every button fires `on_click`.
- **Why:** tray icons show their menu on right click and have a second action on middle click; a right click anywhere currently does the primary action.
- **Meanwhile:** tray menus open from a button on the tile's corner or `Shift+Enter`, and `SecondaryActivate` is not reachable.

## Horizontal scrolling

- **Need:** `scroll_x`, with scroll-into-view.
- **Why:** shelves such as the wallpaper picker's.
- **Meanwhile:** the shelf shows as many as fit and moves by whole items to keep the selection near the middle; the pointer wheel does nothing.

## Drag start and release

- **Need:** `on_drag` told where the press began and when it ends.
- **Why:** swiping a toast or the screenshot card away follows the pointer, then either leaves or springs back.
- **Meanwhile:** no swipe; cards leave by their close button or timer.
