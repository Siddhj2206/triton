# Audit 1: design and organisation

The first of three audits. This one covers what Sid sees: how the shell is
organised, whether it follows its design system, whether shared behaviour is
written once, and how it moves. Audit 2 (codebase cleanup, moving code between
layers) and audit 3 (performance) can refer to it. Section 1 lists what was
found; section 2 lists what was fixed, commit by commit; section 3 lists what
is still open and why.

Done on `master`, December 2026, `079640c` to `dda5da1`.

## 1. Findings

### Shared behaviour written per panel

- **Esc.** Nearly every card's `on_key` claimed every key, so the host's
  `Esc → DismissPanel` fallback never ran and eleven panels handled Esc
  themselves, each a little differently. Notifications closed outright with
  its Do-not-disturb or app menu open; the centre panel was special-cased in
  the shell's update.
- **Switching between popouts.** `open_panel` dropped the open panel and the
  next one grew in on a new surface, so going from Quick Settings to
  notifications (or the tray, stats or centre) was a hard cut. Only the centre
  panel morphed between its own views, with code that worked nowhere else.
- **Where a popout hangs.** Quick Settings and notifications were hard-placed
  top-right and the centre top-centre. The tray and stats remembered their
  button through a drag-release workaround.

### Modularity

- **Bar.** Which item sat in which section was hardcoded in
  `view_left_cluster`, `view_right_cluster` and a fixed centre row. There
  was no item type.
- **Quick Settings.** The tile list was a fixed run of `if` blocks. The
  machine's readings could only be shown in the bar.

### Settings organisation

- Bar & Shell mixed three topics: the bar, the centre panel's sources
  (weather, calendars) and a shell-wide aid (key hints).
- Reduce motion and Cursor size appeared on both Appearance and
  Accessibility.
- Search sent "Lock screen notifications" to Privacy, where the row isn't,
  and indexed "Primary display", which doesn't exist.
- The headings didn't follow GNOME's order, and the spec still said Windows,
  Mouse, Apps and Users weren't built.
- Smaller issues:
  - several catalog titles don't match their row;
  - groups with a single row;
  - mixed "&"/"and" and colour/color spelling;
  - the two schedule pickers order their options differently.

### Design system

- **Nested corners.** The design system's rule (`triton-design/src/shape.rs`,
  `concentric`/`nested`) asks for concentric corners only where a container
  tightly wraps one shape. Loose layout keeps its own token, as in Material.
  Measured that way, no nested shape is sharper than `outer − inset`, so no
  gap pinches at a corner. The design reviewer's table of every inner radius
  against `outer − padding` is kept below in section 3 as a style choice,
  not a defect.
- **Panel radii varied by surface:**
  - the notification center was `r20` against the spec's `r24`;
  - the centre panel was `r28` while every other popout was `r24`;
  - the launcher and clipboard are `r20` while dialogs are `r28`.
- **Popout titles differed.** Quick Settings used title `15/20`;
  notifications used headline `22/26`.
- **Empty states.** The notification center, launcher and wallpaper picker
  printed plain text where Quick Settings, Settings and weather already used
  the kit's `empty_state`.
- **Materials.**
  - The stats popout's device tiles used a solid `surface_container_highest`
    on Glass where everything else on Glass uses a veil.
  - Other spots used solid fills on Glass too: tonal buttons, and the
    port picker's segmented style.
  - The power menu's blocker note was Glass on Thick.
- **Rebuilt kit pieces.**
  - The lock screen's power menu and the tray's menu draw their own rows.
  - Auth, rename and keep-display build their own dialogs.
  - Process rows build their own list rows.
  - Section headers come in six variants.
- **Literal sizes.** The lock screen's type and icon sizes and some of the
  system monitor's metrics are literal numbers instead of tokens.

### Motion

- Every spring is critically damped, nothing runs over `300 ms` and nothing
  scales from zero.
- **Exits that moved:** the OSD and the screenshot card sank as they faded.
- **Power menu.** Its dim used CSS `ease`, which starts slowly. Its action
  group grew from `0.82` against the `0.96` rule. In all, it took `300 ms`.
- **Easing.** The sign-in shake was linear keyframes, and the wallpaper
  crossfade is linear.
- **Hover and press.** Fills and the press scale snap at paint, across
  about 70 call sites. Toggles, switches, tiles and pills do animate.
- **No transition:**
  - bar chips appearing;
  - notification-center items being added or removed;
  - the toast stack reflowing;
  - power-menu notes;
  - the Quick Settings card height when changing page.
- **Stale comments:** `motion.rs` said springs may overshoot, and `bar.rs`
  described a spring and a `600 ms` hide that no longer exist.

## 2. What was fixed

| Commit | Area | What changed |
|---|---|---|
| `079640c` | Esc | The panel host owns Esc for every panel. It steps back one level (a menu, a sub-page, a query, a confirm, a countdown) and closes when nothing is left (`Panel::back`, `ShellMessage::PanelBack`). Eleven per-panel Esc arms and the centre's special case are gone. Focused text fields still get Esc first. Fixes notifications closing with a menu open. |
| `7aee921` | Popouts | Everything hung from the bar shares one surface (`triton-popout`) and one Glass card drawn by the host (`hang`). Switching from one popout to another keeps the surface: the glass springs to the new size and place (`SPATIAL_FAST`) and the new content fades in. Every bar item that opens something reports where it is (`ShellMessage::Anchor`), and the card hangs under it and grows from it. All popouts are `r24`. |
| `edf12e1` | Motion | The power menu takes `240 ms`: dim `200 ms` on `OUT_STRONG`, heading from `−24`, group from `+32` at `0.92`. The OSD and screenshot card only fade on exit. The shake eases. Stale motion comments are fixed. |
| `431f399` | Bar | Each of twelve items can sit in the left corner, the centre or the right corner, in any order, or be off (`BarLayout`, `bar { layout "… \| … \| …" }`). Settings → Bar & Shell → Items sets it. Corners are one island each; centre items float on their own around the clock. The room-fitting cascade works on whatever is placed. |
| `91b1605` | Quick Settings | The tiles are chosen and ordered in Settings (`quick-settings { tiles "…" }`). Processor, memory, graphics, network speed and disk can be tiles: they show their figures, light up while one runs high, and turn the popout into that reading's graph. The machine is read while such a tile is open. |
| `30d1886` | Settings | Four headings in GNOME's order: Connect, Devices, Desktop, System. A new Calendar & Weather page takes them off the bar page, and the centre panel's "Set location" and "Add calendar" lead there. Key hints moved to Shortcuts. Reduce motion and Cursor size are only on Accessibility. Search entries corrected. The spec's page list is current. |
| `d09c72a` | Popouts | One title style for popouts that name themselves. The kit's `empty_state` in the notification center, launcher and wallpaper picker. Stats device tiles rest on a veil. |
| `dda5da1` | Engine | Hover and press easing written up in `docs/engine-requests.md`. |
| this file | Spec | The two motion exceptions are written into the spec: the autohide bar slides up to its own edge as it leaves, and the wallpaper crossfade is linear. The empty-state checklist is ticked. |

Choices made along the way:

- **Activate windows on hover** stays in Accessibility, where GNOME has it
  (`panels/universal-access/cc-ua-mouse-page.blp`). The Settings reviewer
  proposed Windows.
- **"Screen off once locked"** stays with the other idle timings on Power.
  Moving it to Privacy would split one timeline across two pages.
- **The Quick Settings tile shape** stays as it is: a pill that morphs into
  a squircle when on. It is the tile's own shape language, not a container
  corner.
- **The tray's menu** stays its own. It sits inside the shared popout glass
  and steps into submenus in place with keyboard selection. The kit `menu`
  draws its own glass and opens submenus beside it.

## 3. Still open

Roughly in order of what Sid would notice.

- **Hover and press easing.** This is an engine change, filed in
  `docs/engine-requests.md`.
- **Small transitions:**
  - bar chips coming and going;
  - notification-center items being added or removed;
  - the toast stack reflowing;
  - power-menu notes and the countdown swap.
- **Rebuilt kit pieces:**
  - the lock screen's power menu should be the kit `menu`;
  - auth, rename and keep-display should be the kit `dialog`, which also
    sets their title style;
  - process rows should be `list_row`;
  - one section-header style is needed across Quick Settings, the
    launcher, the clipboard and the agenda.
- **Thick panel radii.** The launcher and clipboard are `r20`; dialogs are
  `r28`. Pick one.
- **Materials:**
  - tonal buttons on Glass (stats footer, Wi-Fi share, agenda, player);
  - the port picker's segmented style on Glass;
  - the power menu's blocker note (Glass on Thick);
  - the wallpaper picker, which uses two materials.
- **Literal sizes.** The lock screen's type and icon sizes and the system
  monitor's badge and tag should go through tokens and kit. This is a good
  fit for audit 2.
- **Fixed heights.** `scroll_area` needs a fixed height, so four surfaces
  work out their list height by hand. A `flex_1` scroll area would remove
  all four (kit, possibly engine).
- **Settings, smaller items:**
  - catalog titles that differ from their rows;
  - single-row groups (Proxy, Wired, Time format, Units, Typing, the
    Screen reader heading);
  - one spelling (US "color" and "center", as most of the code has it);
  - the two schedule pickers' option order;
  - missing search entries (system readings, event sounds,
    acceleration, touchpad on/off, remembered arrangements).

### Inner radii, for reference

From the design review. Every inner radius is at least `outer − inset`, so
none pinch. Making them exactly concentric would be a style change.

| Surface | Container | Concentric | Now |
|---|---|---|---|
| Quick Settings tile (on) | `r24` pad `14` | `10` | `16` |
| Quick Settings lists | `r24` pad `14` | `10` | `16` |
| Notification cards | `r24` pad `14` | `10` | `16` |
| Tray tiles | `r24` pad `14` | `10` | `16` |
| Stats tiles and chart | `r24` pad `16` | `8` | `16` |
| Centre weather blocks, agenda, players | `r24` pad `16` | `8` | `16` |
| Launcher top hit | `r20` pad `14` | `6` | `20` |
| Clipboard stage | `r20` pad `14` | `6` | `20` |
| Switcher cards | `r28` pad `12` | `16` | `20` |
| Workspace preview tiles | `r24` pad `14` | `10` | `12` |
| Wallpaper thumbnails | `r24` pad `14` | `10` | `14` |
| Screenshot thumbnail | `r20` pad `14` | `6` | `10` |
