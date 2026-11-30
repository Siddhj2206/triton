# Design boards

The visual specification of the desktop (Material 3 Futura), one file per screen
or component set, drawn at 1646 × 1029 logical pixels. Their sizes are larger
than what the shell uses: `docs/design-spec.md` has the compact sizes and the
decisions made where boards disagree, and wins over a board. Values live in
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
| Foundations | `Color`, `Type`, `Materials` |
| Components | `Controls`, `Containers`, `ComponentIndex` |
| Bar and panels | `BarStates`, `MediaBar`, `Notifications`, `OSD`, `QuickSettings` |
| Launch and switch | `Launcher`, `Overview`, `WindowSwitcher`, `WindowSwitcherStates`, `Clipboard`, `ClipboardStates` |
| Session | `Lock`, `Greeter`, `LoginStates`, `Power`, `PowerStates` |
| Settings and capture | `Settings`, `SettingsStates`, `Wallpaper`, `WallpaperStates`, `Screenshot`, `ScreenshotStates` |
