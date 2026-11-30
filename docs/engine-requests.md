# Engine requests

Gaps in `triton-engine` found while building the shell. Add an entry when shell or kit work needs something the engine lacks; remove it when the engine has it. Each entry says what is needed, why, and what the shell does meanwhile.

The shell has moved to everything from the 2026-11-29 engine pass that it has a use for so far. `KeyUp`, `on_modifiers`, window surfaces, `on_drag_gesture` and `scroll_x` are there and not used yet. The window role has not been run against niri; the lock role has (niri 26.04: lock, unlock, and taking over from a locker that was killed).

Nothing is open.
