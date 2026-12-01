# Design boards

The visual specification of the desktop (Material 3 Futura), one file per screen
or component set, drawn at 1646 × 1029 logical pixels. Their sizes are larger
than what the shell uses: `docs/design-spec.md` has the compact sizes and the
decisions made where boards disagree, and wins over a board. Boards from
December 2026 (`Lock`, `LockStates`, `BarClock`, `Calendar`, `WindowSwitcher`,
`WindowSwitcherStates`, `KeyHints`, `Dock`, `Tailscale`, `BarLayout`, `Weather`, `CentrePanel`, `IconSets`) are drawn at the
compact sizes, one board pixel to one logical pixel. Values live in
`crates/triton-design/tokens.json`.

## Viewing

Either serve this directory (`python3 -m http.server`) and open a `.dc.html`
file in a browser, or strip one to plain HTML:

```sh
python3 -I design/render.py target/boards Greeter Settings
```

`_runtime/` and `assets/` are what the pages need to run.

## Boards

| Group | Boards |
|---|---|
| Overview | `Main`, `Adwaita` |
| Foundations | `Color`, `Type`, `Materials`, `IconSets` |
| Components | `Controls`, `Containers`, `ComponentIndex`, `KeyHints` |
| Bar and panels | `BarStates`, `BarClock`, `BarLayout`, `CentrePanel`, `Weather`, `MediaBar`, `Notifications`, `OSD`, `QuickSettings`, `Calendar`, `Dock`, `Tailscale` |
| Launch and switch | `Launcher`, `Overview`, `WindowSwitcher`, `WindowSwitcherStates`, `Clipboard`, `ClipboardStates` |
| Session | `Lock`, `LockStates`, `Greeter`, `LoginStates`, `Power`, `PowerStates` |
| Settings and capture | `Settings`, `SettingsStates`, `Wallpaper`, `WallpaperStates`, `Screenshot`, `ScreenshotStates` |
