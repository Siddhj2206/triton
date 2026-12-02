# Material 3 Futura Design Spec

Actionable summary of Triton's visual and interaction spec. Token values are generated from `crates/triton-design/tokens.json` (single source of truth, ADR-0006). The canvas boards show the look; where their sizes differ from this file, this file wins.

## Density

Triton is a desktop shell, not a touch one. The boards' sizes are too large in real use, so there is one compact scale and no touch minimum. All sizes are logical px.

| What | Size |
|---|---|
| Bar (pinned strip and islands) | `36` high; items `28`; island padding `4`, gap `2`; `6` from the top, `8` from the sides |
| Workspace pill | `24`, active `36` wide |
| Controls | `28` chip, `32` control, `36` button, `44` password field |
| Icons | `14` / `16` / `18` |
| List row | min `48`, padding `12`, gap `10` |
| Switch / slider | `40×22`; track `10`, handle `4×28` |
| Panel radii | `20` / `24` / `28` |
| OSD | `44` high, disc `30`, level `140` wide, `48` from the bottom |
| Quick Settings | `340` wide, `r24`; tiles `52` high |
| Notification Center / toast | `380` / `340` wide |
| Launcher | `720` wide (`520` for math and commands), header `56`, body `360` |
| Clipboard | `760×520` |
| Password prompt | `360` wide, pad `20`, gap `12` |
| Screenshot card | `280` wide, thumbnail `140`, pad `14`, radius `20` |
| Wallpaper picker | full width less `14` each side; thumbnails `160×96`; colours card `300` |
| Background apps | as wide as its apps (a menu `264`), tiles `44`, three across at most |
| Workspace preview | at least `240` wide, tiles `112×88`, pad `14` |
| Power menu cell | `104`, focused `232` |
| Settings window | `920×640`, minimum `560×440` |

Type, as size/line: display `36/44`, headline `28/32` and `22/26`, title `15/20` and `14/20`, body `14/20`, `13/18` and `12/16`, label `13/18` and `12/16`. Jost numerals have their own roles: workspace `13/16`, OSD number `18/22`. The bar clock is Google Sans Flex `14/20` with tabular figures, time `650` and date `500` in on-surface-variant on one baseline (`BarClock` board; was Jost `16/20` beside a `12/16` date).

## Surface Layouts

- **Bar:** floating Glass islands. Left: wave launcher button, workspaces, divider, app icon and focused title (edge-faded, max `200`). Centre: the clock and date in their own island at the exact centre of the output, which never moves; the media pill grows out to its left, `6` away, only while a player exists. Right: privacy chips, `⋯`, keyboard layout, status pill, bell. The pill that opens something shows it: status in primary while Quick Settings is open, `⋯` and the bell in secondary-container. When room runs out the date goes first, then the battery figure; the player drops its artist, then everything but art and play. Those are the defaults: Settings → Bar → Items puts each item in the left corner, the centre or the right corner, in any order, or leaves it off (`bar { layout "… | … | …" }`). A corner is one island holding its items; in the centre each item floats as its own island, the clock (when there) holding the exact middle and the rest growing out from it, otherwise centred together. Popouts hang under whatever opened them, wherever it sits. Modes: autohide (default), pinned, hidden. Autohide is intelligent, as in dux-shell: the bar stays while the workspace shown has no tiled window and no floating one reaching under it, and gets out of the way (also in the overview) otherwise. The wheel walks workspaces over their row and steps the volume over the status pill.
- **Popouts:** what hangs from the bar (Quick Settings, notifications, background apps, readings, the centre panel) shares one surface (`triton-popout`) and one Glass card the host draws, `r24`, `8` under the bar and centred under whatever opened it as far as the screen allows (opened by a key: the centre panel under the clock, the rest at the right end). Opening one while another is up turns the card into it: the glass springs to the new shape and place (spatial-fast) and the new content fades in on `Motion::ENTER`. Every panel's `Esc` goes through the host: it steps back once (a menu, a sub-page, a query, a question) and closes when there is nothing to step back from.
- **Workspace preview:** resting `300 ms` on a workspace number shows its windows under it: the name and count, then up to four tiles (app icon and title; niri gives no thumbnails), the workspace's active window filled. A tile focuses its window. It waits `200 ms` for the pointer to cross over, holds an autohide bar up, and gives way to any panel. An empty workspace has none.
- **OSD:** disc, wavy level (kept on purpose; the board draws a straight slider), number; the pill is as wide as what it holds. Muted and microphone off turn the disc into a warm wave. Microphone off stays until unmuted. Low battery warns at 20, 10 and 5 percent, holds 6 s (stays at 5) and carries the one button, a power-saver switch.
- **Centre panel:** one Glass panel, r24 like every popout, padding 16, centred `8` under the bar; two columns, gap `20`. Each view has its own shape and the glass springs between them as the OSD pill does (spatial-fast), the view clipped to it: calendar `720×404` (left column `304`), weather `800×404` (`304`), music `600×272` (`240`), or `600×348` with other players to list. The clock opens it on the calendar and the player's text on the music view; the other island swaps the view in place (fade, 150 ms; as for every panel hung from the bar, the bar's strip is left to the bar so that its clicks arrive), and the lit one (secondary-container), a click outside or `Esc` closes it. `Ctrl+Tab` and `Ctrl+Shift+Tab` step views. No player, no music view. Music: the cover in the wave on the left; titles, a seekable wavy bar, transport, the player's volume and the other players on the right. Calendar: today's name and date over the month (the week starting where the locale says); today in primary, a picked day squared in secondary-container, `Today` once away; arrows move the day, `Page Up`/`Down` the month, `Home` goes to today. A dot marks days with something on. On the right, today's and tomorrow's events, or the picked day's: time, the calendar's color, title and place; a line under them only when a calendar could not be updated. Events come from calendar links (iCal addresses) added in Settings → Bar & Shell, fetched every 15 min and on resume, kept on disk, and read a year either side of today. Links take no password; when Google refuses a public address, Settings says to use the calendar's secret one. With none, the right side offers to add one. Not built: opening an event.
- **Weather:** an island `6` right of the clock with the condition glyph and temperature, lit while its view is up; dimmed when the reading is older than 3 h, a tertiary mark for thunderstorms and heavy snow, nothing before the first reading, `Set location` (opening Settings) while there is no place. It is the first thing dropped for room after the date and battery figure. Its view in the centre panel, filling the card: a card with place and age beside the condition glyph (`42`) along its top and the temperature (`56`) beside condition, `Feels like` and `H · L` along its bottom, over two columns of tiles (humidity, wind, rain in 1 h, UV, sunrise, sunset); on the right eight hours and seven days on one range scale. No footer: Open-Meteo is credited in Settings. Open-Meteo every 30 min, on resume and on reconnect, kept on disk, told the position to two decimals. Settings → Bar & Shell → Weather: show, city search, automatic location (GeoClue, opt-in), units (region, °C, °F).
- **Media:** the bar's island left of the clock, only while a player exists: art in the wave, title, artist, a level meter while playing, play/pause; previous and next widen in under the pointer. A pause of two minutes takes it away until playback resumes. Clicking the text opens the centre panel's music view. `Space` play/pause, `←→` previous/next, `↑↓` volume. The player that last started is the one shown. Media keys (`triton msg media`) show the OSD's track variant instead of revealing the bar.
- **Quick Settings:** title with the settings and power buttons; 2-column grid of tiles (Wi-Fi, Bluetooth, Sound, VPN where one is saved, with a page of them past one, Night light, Dark mode, Power with a page of profiles, Caffeinate, which stops idle dimming, locking and suspend until switched off or the shell restarts, and Airplane mode, which blocks every radio with rfkill); sliders for brightness, each external monitor (over DDC), the keyboard backlight and volume. No player: the bar has it. Not built: "All … settings" at the foot of the drill pages. Height follows content. Hangs `8` below the bar and `8` from the side; the padding is measured to what is visible, so the title and the bottom row sit as far from their edge as from the side. Opened by the status pill or `Super+A`; closed by a click outside or `Esc`.
- **Power menu:** arrives with more show than other panels, being rare and full screen: the desktop dims (`200 ms`) and blurs once nearly dim, while the greeting drops in, then the actions rise and grow (`240 ms` in all). Full screen over a dimmed, blurred desktop: greeting and uptime, one connected group of actions. No footer line (the board's machine name is left out on purpose). With Restart or Shut down focused, a note names whatever blocks shutdown, as logind reports it; choosing it anyway asks polkit, which may prompt for a password. Not built: the unsaved-changes dialog (Wayland gives no list of unsaved documents) and the pending-updates note.
- **Launcher:** no scrim. The top-hit card appears only once there is a query.
- **Notification cards:** the one tight corner is bottom right. The callisto board draws it bottom left; triton keeps its own.
- **Toasts:** top right, the newest four with a count under them; `6 s` each; one is held while the pointer is over it or its reply is half typed; critical ones and those asking to stay never time out. They never take the keyboard unless one has a reply field, and never steal typing. Do Not Disturb lets only critical ones and incoming calls through, and survives a restart. A click on a card or one of its actions sends the app an activation token first, so it can raise itself; a card with no default action brings up the app that named its desktop entry. An incoming call (category `call.incoming`) stays until answered, shows the caller's initials, and splits the width between Decline and Accept.
- **Clipboard history:** search and All/Text/Images/Links/Pinned on the left, the selection in full on the right. Pinned entries sit first; the newest unpinned one starts selected. `Enter` pastes (the picker closes, then `Ctrl+V`, with Shift for terminals), `Shift+Enter` only copies, `Ctrl+P` pins, `Delete` removes, `Ctrl+Shift+Delete` clears after asking. Entries marked as passwords are masked, drain a ring for 30 s, paste once and cannot be pinned; holding `Alt` shows the selected one. History lives in memory only, so it ends with the session. Not built from the board: a Code filter, "Copy as file", retention settings.
- **Background apps:** a `⋯` button first in the right island, only while an app is in the tray. Its popover hangs under the button and is an untitled grid of icons; clicking one activates it (or opens its menu, if that is all it has). A menu takes the grid's place, with submenus stepped into; `Esc` steps back, then closes. A right click or `Shift+Enter` opens an app's menu; a middle click is its second action. An app asking for attention gets a filled tile.
- **Privacy chips:** at the start of the right island, hidden with the bar. The microphone chip names the app recording. "Screen shared" shows while niri has a screencast, with a stop button for the ones niri can end (`PipeWire`, not wlr-screencopy). Not built: a camera chip and the recording chip.
- **Idle:** after 4 minutes without input the backlight drops to 30%, after 5 the screens go off, and any input puts both back. Apps that inhibit idling (a playing video) hold both off. The session locks as the screens go off. The machine suspends after the idle time chosen on the Power page (15, 30 or 60 minutes, or never), set apart for battery (default 15) and plugged in (default never). The dim and screen-off times are fixed.
- **Window switcher:** `Alt+Tab` and `Alt+Shift+Tab` walk the windows most recently used first, `` Alt+` `` only those of the focused app; releasing `Alt` goes there. The panel shows without delay and holds only the cards: up to five of them, `224` wide, with the selection kept in the middle, a faded end where there are more, and then the place ("5 of 12") in the key hints. `Q` closes, `F` floats, `Esc` or a click beside it cancels, a click on a card goes there. It replaces niri's recent-windows switcher, which is switched off. niri gives the shell no pictures of windows, so cards show the app icon. Not built: compact tiles for 9+ windows, type-to-find, private windows.
- **Settings:** a floating `920×640` window of the shell itself (`Super+,`, the Quick Settings gear, the launcher, `triton msg settings [page]`): search and grouped pages in a `220` sidebar, one page beside it, taking turns under `760` wide. Typing searches, `Up`/`Down` change page, `Ctrl+W` closes. Pages: Network, Bluetooth, Displays, Sound, Power, Keyboard, Mouse & Touchpad, Shortcuts, Appearance, Bar & Shell, Notifications, About. A setting is shown only if something obeys it. Choices are written to `~/.config/triton/config.kdl`, and hand edits are kept, and taken up while the shell runs. Not built from the board: auto light/dark, a custom accent, contrast, materials, and the Windows, Mouse, Apps and Users pages.
- **Pairing prompt:** the password card, for Bluetooth: a PIN to type, a number to compare (Pair or Cancel), or a code to type on the device.
- **Network:** the Wi-Fi list Quick Settings has; "Another network" to type one in (hidden or open, password, PEAP or TTLS), and a switch per saved VPN. An enterprise network in a list asks for user name and password. When NetworkManager needs a password it lacks, the password prompt asks for it. Not built: editing or adding VPNs, certificates, Ethernet settings.
- **Power:** the battery with its time, a charge limit (80%, 90% or full; asks for a password, and `tmpfiles.d` restores it at boot), power mode, when idle (dim, screen off and lock, suspend), and what closing the lid and the power button do.
- **Windows:** niri's layout, and window rules for all apps or one, tiled or floating: how they open, width, opacity, corner radius, blur behind, hidden from screen sharing. One rule is open for editing at a time. Settings is a window, in the launcher through its desktop entry.
- **Appearance:** wallpaper, dark or light, switching by itself (with the sun at the time zone's city, or at set times; a change by hand lasts until the next turn), accent, cursor theme and size (`triton/cursor.kdl` and GNOME's settings), icon theme, reduce motion.
- **Keyboard:** up to four layouts (add by search, remove, move up), the switching, Compose and Caps Lock keys, repeat delay and rate, Num Lock at start. Kept in `triton/input.kdl`, which carries over what the user set beside them. With two or more layouts the bar shows the current one; a click moves to the next.
- **Mouse & Touchpad:** speed and acceleration, natural scrolling; for the touchpad also tap to click, disable while typing, and what a press is. Kept in `triton/input.kdl`.
- **Shortcuts:** every bind niri will act on, from the user's config files and Triton's, grouped, with a filter of its own. A row opens to Change keys, Remove and (if changed) Reset; recording holds niri's own binds off, `Esc` stops it, and keys already used ask before being replaced. A new one runs a command or a niri action. Changes are kept in `triton/binds.kdl`; a shortcut from the user's own files is turned off by binding its keys to nothing, listed under "Turned off" with Restore. Not built: editing a shortcut's command (remove and add), release and hold binds.
- **Displays:** with more than one screen, an arrangement to drag them in (a screen always lands against a neighbour, lining up when close) and a picker for which one is being set up. Per screen: on/off (never the last one), orientation, resolution, refresh rate, variable refresh rate, scale in quarter steps, each opening its list in place. Changes are staged until Apply, take effect through niri at once, and a card asks to keep them, reverting after `20 s`, on `Esc` or on "Revert settings", whether or not the window is still open. Kept setups go to `triton/outputs.kdl`, which remembers screens that are unplugged; an `output` section earlier in the niri config wins over it, and Triton says so. Not built: mirroring (niri has none), a primary display, custom scales and modes.
- **Lock:** `triton lock`, its own process, so a crash on either side leaves the other. It starts from the power menu, the launcher, `Super+Alt+L`, `triton msg lock`, logind (`loginctl lock-session`), idling and before sleep, which logind delays until the screen is locked. The shell restarts a locker that dies, three times a minute at most; after that niri keeps the session locked until another lock is asked for, which `Super+Alt+L` still does. Stopping or crashing the shell leaves the lock screen running, and a shell that starts while logind says the session is locked starts one. The wallpaper is sharp and dimmed. On the left, hours over minutes in digits that overlap in a checkerboard of two tones, each cutting a gap out of the ones before; the short date top left. At the exact centre a `320×44` password pill with the avatar to its left: fingerprint glyph where there is a reader (else a lock), dots, an eye once there is text, and submit, which becomes the wavy ring while PAM answers. The pill's ring is the only thing that changes colour: primary while typing, error after a wrong password (one shake, text cleared; after three, what PAM says about waiting), tertiary after a finger it did not know. Typing needs no click, what is typed while checking is kept, `Esc` or `Ctrl+U` clears. The line under the pill is the hint, "Checking…", the failure, or a Caps Lock chip. Under it, each application with notifications waiting and how many, never their text (past three, names only and "+n"; Settings → Notifications turns it off). Top right, without a container: the layout code (with two or more), the player with previous, play and next, network, Bluetooth, volume and battery. Bottom left a power button whose menu has Sleep, Restart and Shut down (`Esc` closes it; no Log out, which niri ignores while locked). PAM service `triton-lock` if installed, else `login`. Not built: media art, an unlock animation, the security key glyph (PAM's words show).
- **Login:** `triton greeter`, what greetd runs inside a niri of its own (`dist/greetd/`: `enable.sh` switches it on and falls back to the previous login screen if it fails). It has the lock screen's earlier face (`signin.rs`): date and time over the blurred wallpaper and the card with avatar, name and password. Bottom left the other people, "Other user" (which takes a user name) and a picker for the sessions in `wayland-sessions`; restart and shut down bottom right. With nothing typed `←→` choose who. The last person and session are remembered. A picture only with `--wallpaper`, which `enable.sh` sets to a copy of the user's wallpaper. `--demo` tries it with made-up people (password `triton`) and nothing real behind it. Not built from the board: keyboard layout picker, accessibility menu, network and battery status, fingerprint, the user's own colours; no footer line. Questions beyond a password (a second factor) are reported, not answered.
- **Password prompt:** triton is the session's polkit agent. A `360` card where the launcher comes up, over the desktop as it is, with what is asking, whose password, the field (shake and a line on a wrong one), and Cancel. `Esc` or Cancel refuses; a click beside it does nothing; opening another panel refuses it. Three wrong answers end the request. With a fingerprint reader PAM asks for the finger first; a password typed meanwhile is sent when it gives up. polkit's own helper checks the password, only polkit can raise the prompt, and one prompt shows at a time. If another agent already holds the session, triton stays out. There is no board for this.
- **Screenshots:** niri's own screenshot UI does the capture. Triton adds the card that follows: bottom left, 5 s, held while the pointer is on it, with the picture, its size, Open, Show in folder and Delete, and a close button where "Copied" was while hovered. A capture that was only copied shows no picture or buttons. niri's own "Screenshot captured" notification is dropped so there is one card, not two. Not built: the markup editor, recording and its countdown, swipe to dismiss.
- **Wallpaper picker:** a shelf along the bottom over the undimmed desktop, which is the preview, with the colours it gives top right. It shows one folder, as dux-shell does: the one holding the wallpaper in use (else `Pictures/Wallpapers`, else Pictures), its folders first; a folder opens with a click or `Enter`, and the arrow or `Backspace` goes up. A shelf longer than the screen keeps the selection in the middle and fades at its edges; the wheel looks along it. `←→` or a click tries one on, `Enter` or a second click keeps it, `R` random, `Esc` or a click on the desktop puts the old one back. Other programs only get the colours once it is kept. The choice survives restarts. Opened by `Super+Shift+W`. Not built: dynamic day/dusk/night sets, per-display and lock screen wallpapers.
- **Notification Center:** everything not yet dealt with, newest group first, up to three cards a group until asked for more; folded groups peek the next card. Opening it takes the toasts down and marks all as seen. `↑↓` select, `Enter` open, `Delete` dismiss, `←→` fold, `c` clear the group. Opened by the bell, the count pill or `Super+N`.
- **Scrolling lists:** every list that scrolls shows a scrollbar in a gutter of its own, never over a row or a button. The launcher and clipboard follow the keyboard selection.
- **Key hints:** one glass strip, `32` high, outside the surface it explains: `12` under the launcher, clipboard and switcher, above the wallpaper shelf, `48` from the bottom of the power menu. Filled caps in the UI font, glyphs for named keys, a pair or a combination in one cap, sentence-case verbs, four at most, plus the switcher's place ("5 of 12") where there is one. A key that only works in some states shows only then (Backspace takes Random's place deeper in the wallpaper folders). It arrives just after its surface. Settings → Bar & Shell → Show key hints, on by default.
- **Controls that do nothing are not shown.** A tile or setting for absent hardware or an unimplemented feature is hidden.
- **Drawn, not built (boards from Dec 2026, at these compact sizes):**
  - *Bar* (`BarLayout`): Inline tray icons and CPU and memory in the right island are left out for now.
  - *Window switcher* (`WindowSwitcher`, `WindowSwitcherStates`): the window itself in each card, captured through niri's `ext-foreign-toplevel-image-capture-source` and `ext-image-copy-capture` (a still per window on open, the selected one live), scaled to fit the `208×130` well with the app icon on its corner. Waits for a niri release with those protocols; 26.04 has neither.
  - *Shell icons* (`IconSets`, built): the shell's own glyphs are Phosphor (ADR 0009): Bold under 20, Regular at 20 and over, Fill for on and selected. App icons stay with the icon theme. Pierre is kept for later.
  - *Dock* (`Dock`) and *Tailscale* (`Tailscale`): for the roadmap's "Later". The dock has no app-grid button; Tailscale is a Quick Settings tile and page only, never in the bar.
- **Light mode:** lock, greeter, power menu, overview chrome and screenshot overlay are always dark. Everything else follows the scheme.

## Resolved Board Conflicts

1. **Shortcuts:** `Super+V` opens Clipboard history; `Super+Shift+V` toggles floating window; `Super+A` toggles Quick Settings; `Super+Shift+W` opens the wallpaper picker. The volume, mute, microphone, brightness and media keys go through `triton msg` and work while the screen is locked; volume and brightness step by 5% and show the OSD even at either end, and a brightness-down at the dimmest step turns the screens off until the next input.
2. **Bar autohide timing:** Reveal delay defaults to `120 ms` (configurable via slider); fullscreen reveal delay is `300 ms`; hide delay is `250 ms`. Touching the top `2 px` reveals after the reveal delay; resting `120 ms` within `8 px` reveals too, so the edge need not be hit and passing through does nothing. Over a fullscreen window only the edge counts.
3. **Centre panel:** Anchored below the bar, centred, with a clean gap; never overlaps it. Once the centre panel is built, music opens there instead.

## Materials

Rules: no glass on glass; Mica falls back to Solid on battery saver; Mica uses `xray: true` (samples wallpaper only), Glass and Thick Glass blur the windows below. Translucent materials raise their alpha in `0.01` steps until text reaches 4.5:1 over the wallpaper, recomputed on wallpaper change; if no alpha does, they fall back to Solid.

| Material | Base Fill | Dark (alpha / blur / sat / bright) | Light (alpha / blur / sat / bright) | `xray` | Highlight & Shadow | Use |
|---|---|---|---|---|---|---|
| **Solid** | `surface_container_low..highest` | `1.00` / `0` / — / — | `1.00` / `0` / — / — | — | None | Text, code, lists, media |
| **Mica** | `surface_container_low` | `0.72` / `48` / `1.4` / `0.80` | `0.78` / `48` / `1.2` / `1.05` | `true` | None | Pinned bar, header bars, sidebars, terminal |
| **Glass** | `surface_container_high` | `0.70` / `32` / `1.5` / `0.85` | `0.82` / `32` / `1.3` / `1.05` | `false` | `1 px` top inset (`#fff` 14%), `floating` | Bar islands, Quick Settings, menus, OSD, toasts |
| **Thick Glass** | `surface_container_high` | `0.90` / `40` / `1.4` / `0.80` | `0.90` / `40` / `1.2` / `1.05` | `false` | `1 px` top inset (`#fff` 14%), `floating_large` | Launcher, switcher, clipboard, big modal panels |

Controls sitting on Glass, Thick Glass, or a scrim use Veil fills (`#fff` at `0.10` / `0.16` dark; `#191C20` at `0.06` / `0.10` light) rather than solid containers.

## Elevation & Shadows

| Token | Value | Use |
|---|---|---|
| `floating` | `0 16px 40px rgb(0 0 0 / 0.45)` | Glass surfaces (bar islands, popovers, Quick Settings, OSD) |
| `floating_large` | `0 30px 80px rgb(0 0 0 / 0.55)` | Thick Glass modal panels (launcher, switcher) |
| `raised` | `0 2px 6px rgb(0 0 0 / 0.50)` | Raised controls and thumbs |
| `window_outline` | `0 0 0 1px rgb(255 255 255 / 0.12)` | Subtle outer rim on floating surfaces |

## Shape & Radii

In-shell shapes use Figma-style corner smoothing (`0.6`). Floating panels and windows stay circular to match niri's window corners. The 9-lobe wave *shape* (as a clip or fill outline) is for identity only: launcher button, avatars, album art, swatches, loading. This does not restrict sine-wave progress indicators (`wavy_progress`, `wavy_ring`) or other wave motifs.

**Wavy progress** follows Material 3. The done part is the wave (`3` amplitude, `40` wavelength, `20` while indeterminate, one wavelength a second), then a `4` gap, then the flat `secondary_container` track with a stop dot at its end. The track is never drawn under the wave. A linear indicator's wave lies flat up to 10% and from 95%. A position that can be dragged (`wavy_slider`) adds an upright handle with a gap either side, and lies flat while paused or held. The ring leaves the gap at both ends of its arc.

| Token | Logical px | Use |
|---|---|---|
| `tiled` | `0` | Tiled windows (no gaps, square corners) |
| `xs` | `8` | Compact chips, badges, key caps |
| `sm` | `12` | Small controls, inner cards |
| `md` | `16` | Default cards, toggled icon buttons |
| `lg` | `20` | Medium containers |
| `xl` / `floating_window` | `28` | Floating windows, large panels |
| `panel` | `24` | Quick Settings, Notification Center |
| `full` | `9999` | Pills, circles (clamped to half height) |
| `list_outer` / `list_inner` | `16` / `4` | Grouped list outer ends vs. inner row joins |
| `connected_end` / `connected_inner` | `16` / `4` | Connected button group outer ends vs. inner joins |

## Motion

Snappy and grounded. Motion has a job (feedback, where something came from, a state change) or it is cut.

- **Everything arrives and leaves; nothing waits first.** Under the pointer: `Motion::ENTER` (160 ms) and `Motion::EXIT` (110 ms). Brought up by a key, and the launcher, clipboard history and switcher: `Motion::KEY_ENTER` (110 ms) and `KEY_EXIT` (80 ms). All `cubic-bezier(0.23, 1, 0.32, 1)`; never ease in; nothing takes over 300 ms. Tuned by eye, and kept: toasts leave on `Motion::ENTER` as they came; the power menu, being rare and full screen, dims over `200 ms` and brings its parts in over `240 ms` in all, the action group growing from `0.92`; the autohide bar slides back up to its edge as it hides.
- **The OSD morphs in place:** its width springs from one reading to the next.
- **Popovers grow from their trigger** (scale `0.96`, origin at the button); dialogs stay centered. Never scale from zero.
- **Buttons answer a press:** they shrink to `0.97` and their corners tighten.
- **Nothing overshoots.** Springs (for what can be interrupted: toggles, sliders, color states) are critically damped.

Under `reduce_motion`, every transition becomes a `120 ms` fade, delays are dropped, looping motion stops and finite keyframes jump to their end. The engine's `Animator` does this automatically.

| Token | Stiffness | Damping Ratio | Use |
|---|---|---|---|
| `spatial_fast` | `2400` | `1.0` | Snappy control state morphs, micro-interactions |
| `spatial_default` | `1800` | `1.0` | Panels opening, bar islands dropping in, layout shifts |
| `spatial_slow` | `900` | `1.0` | Large surface transitions |
| `effects_fast` | `3800` | `1.0` | Quick opacity/color state layers (hover, press) |
| `effects_default` | `2400` | `1.0` | Standard color and opacity transitions |
| `effects_slow` | `1200` | `1.0` | Scrims, crossfades |

Exits only fade.

## Required Empty States Checklist

Include explicit empty states when building each panel:

- [ ] **Notification Center** — no notifications.
- [ ] **Launcher** — no search results matching query.
- [ ] **Quick Settings (Wi-Fi)** — Wi-Fi turned off, and Wi-Fi on with no networks found.
- [ ] **Wallpaper picker** — empty wallpaper folder.
