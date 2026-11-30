# Audit: dux-shell against Triton (November 2026)

- dux-shell: `479b1434de3fb5077c2471072e2155e177ce14c5`, "Theme Antigravity IDE via the VS Code extension (#3836)", 21 October 2026.
- Triton: `a08cb75` on `redesign/compact-shell`.
- Method: reading and grepping both trees. Nothing was built or run, so every behaviour described here is inferred from code.

Paths under `crates/` are Triton's; paths under `quickshell/`, `core/`, `assets/` and `distro/` are dux-shell's. Sizes: S is about a day, M a few days, L a week or more. Line numbers are as of the commits above.

## Summary

The surfaces Triton has are in good shape. The gaps that matter are in what happens over a long-running session and on other people's files. Five things should be fixed before daily driving:

1. Triton overwrites the user's `gtk.css` for GTK 3 and 4 on every start, with no backup.
2. The bar, lock and greeter clocks are anchored to a monotonic clock once, so they should be wrong after every suspend.
3. Restarting or crashing the shell service can kill the lock screen and leave a locked session with no easy way back.
4. Audio stops updating for good if PipeWire restarts.
5. Nothing suspends an idle machine, and nothing can be installed outside the dev loop.

Against dux-shell, the largest feature gaps that fall inside Triton's scope are display configuration, input and keyboard layout settings, network cases beyond a plain WPA password, removable drives, the clock's calendar popover, input methods, accessibility and localisation. Several things the first audit recorded as done (service readiness, `doctor`, an install task, the niri capability probe, `msg dpms`, saved night light) did not survive the rewrite.

Much of dux-shell is out of scope by Triton's own rule, and some of it should not be copied at all.

## Prioritised list

### Must have before daily driving

| # | Item | Size |
|---|---|---|
| W1 | Stop overwriting the user's `gtk.css` | S |
| W2 | Make the clock follow wall time across suspend, DST and timezone changes | S |
| W3 | Never strand a locked session when the shell restarts or the locker gives up | S to M |
| W4 | Resubscribe to audio after PipeWire restarts | S |
| W5 | Write through symlinks and keep file modes | S |
| F1 | Suspend on idle, with separate battery and mains timeouts | S to M |
| F2 | An install path: binary, unit, PAM service, greetd files | M |

### Should have for 1.0

| # | Item | Size |
|---|---|---|
| W6 | Reconnect and re-register after other services restart | M |
| W7 | Show failures to the user | S to M |
| W8 | Bluetooth pairing with PIN and passkey | M |
| W9 | `ActivationToken` for notification clicks | S to M |
| W10 | Unit hardening: readiness, compositor binding | S |
| W11 | Config reload, and keep hand edits | M |
| W12 | CLI: relative paths, honest replies, `--version`, a safe bare `triton` | S |
| W13 | Bound memory held by notification images and clipboard history | S |
| F3 | Display configuration: resolution, scale, refresh, rotation, VRR, arrangement | L |
| F4 | Keyboard layouts, and mouse and touchpad settings | M to L |
| F5 | NetworkManager secret agent, hidden and enterprise Wi-Fi, VPN | L |
| F6 | Removable drive mounting | M |
| F7 | Calendar popover from the bar clock | M |
| F8 | External monitor brightness, keyboard backlight, external changes | M |
| F9 | Night light schedule, temperature and persistence | S to M |
| F10 | Input method support (`text-input-v3`) | L |
| F11 | Accessibility baseline | L |
| F12 | `triton doctor` | S to M |
| F13 | CI, README, LICENSE | S |

### Nice to have

F14 localisation, F15 per-app notification settings, timed Do Not Disturb and sounds, F16 per-app volume, F17 greeter and lock refinements, F18 default apps, users, date and time, region, F19 switch user, F20 airplane mode and captive portals, F21 first-run, F22 per-output wallpaper persistence, F23 keep-awake toggle, F24 theming beyond colours, F25 shell completions and one IPC schema, F26 config backup.

## Our own weaknesses

### W1. `gtk.css` is overwritten (must, S)

`write_gtk_css` (`crates/triton/src/theme_pipeline.rs:377-391`) replaces `~/.config/gtk-3.0/gtk.css` and `gtk-4.0/gtk.css`. `configure_theme_sync` (`crates/triton/src/main.rs:163,247`) calls it on every `--real-services` start, and every theme change calls it again. There is no header check, backup or opt-out. Anyone with their own CSS loses it on first run.

dux-shell writes its colours to `dank-colors.css`, adds one `@import` line to `gtk.css`, and refuses to touch a user-managed symlink (`quickshell/scripts/gtk.sh:122-155`). Do the same: write `triton.css` beside `gtk.css` and add the import once. This matches ADR-0004's approach for niri.

### W2. The clock does not survive suspend (must, S)

`BarClock` (`crates/triton/src/bar.rs:110-150`) reads `SystemTime` and the UTC offset once, then advances by `Instant` elapsed time. `BarClock::system` is called at construction (`bar.rs:293`, `lock/mod.rs:371`, `greeter/mod.rs:587`) and `set_clock` is only used by headless tests. On Linux `Instant` does not advance during suspend, so after resume the bar should be behind by the time asleep. A DST change, timezone change or large NTP step is missed too. The lock screen is exposed as well, because it often starts just before sleep. The minute timer is scheduled from the same source.

Read wall time and the offset at each tick, keeping the injectable source for tests, and redraw on logind's `PrepareForSleep(false)`, which `crates/triton-services/src/session.rs:233-243` already receives. The format is also fixed at 24-hour (`format_time`); GNOME has a 12/24-hour setting (nice, S). Worth testing by hand first: this is the cheapest finding to confirm.

### W3. A locked session can be stranded (must, S to M)

- The shell starts `triton lock` as a child with `process_group(0)` (`crates/triton/src/locker.rs:70-78`). A new process group does not leave the systemd cgroup, and `systemd/triton.service` sets no `KillMode=`, so the default kills the whole cgroup. A shell crash, restart or update should therefore take the locker with it.
- niri then keeps the session locked. The restarted shell begins as `LockState::Unlocked` (`locker.rs:108-114`) and never reads logind's `LockedHint`; `session.rs:255` only sets it.
- `Super+Alt+L` is not `allow-when-locked`; only `XF86` keys are (`crates/triton/src/niri_config.rs:99-101,321`).
- The same dead end follows when the locker crashes more than three times in a minute (`locker.rs:20-21`).

Ways out today are a TTY (`loginctl lock-session`) or staying idle until the five minute idle step relocks.

Fix: start the locker in its own scope or set `KillMode=process`; at startup, if `LockedHint` is set, start the locker; allow the lock bind while locked. dux-shell relocks a restarted shell from `lockedHint` (`quickshell/Modules/Lock/Lock.qml:86-90`) and retries a lost lock (`Lock.qml:147-157`). Keeping the lock in a separate process is still the better design.

### W4. Audio dies with PipeWire (must, S)

When `pactl subscribe` ends, `run` sets `subscription = None`, logs "audio will not update" and never retries (`crates/triton-services/src/audio.rs:244-262`). The same happens if `pactl` is missing at start. Resubscribe with backoff and reread. dux-shell uses Quickshell's native PipeWire binding (`quickshell/Services/PipewireAudioBackend.qml`).

### W5. Atomic writes replace symlinks (must, S)

`fs_util::atomic_write` (`crates/triton/src/fs_util.rs:28-60`) renames a new file over the destination. If `config.kdl` or `gtk.css` is a symlink (stow, chezmoi, home-manager), the link becomes a regular file and the dotfiles copy silently stops being used. The original mode is not kept. This reaches the user's own niri `config.kdl` through `ensure_include_line` (`niri_config.rs:446-475`). Resolve the link before choosing the temp path and copy permissions. dux-shell detects read-only and permission-denied settings files and stops writing (`quickshell/Common/SettingsData.qml:3794-3805`).

### W6. Services are set up once (should, M)

- D-Bus connections are tried once (`crates/triton-services/src/runtime.rs:184-198`).
- The polkit agent registers once and returns on failure (`polkit.rs:451-454`); nothing re-registers after polkitd restarts.
- The BlueZ pairing agent registers once (`bluetooth.rs:173`) and is lost when `bluetoothd` restarts.
- The notification server and tray watcher call `request_name` once (`notifications.rs:366`, `tray.rs:535`). If another daemon holds the name at start, they never try again.
- The tray does not scan the bus for items that already exist; there is no `ListNames` in `tray.rs` (`media.rs` has one). Apps that do not re-register when the watcher reappears vanish after a shell restart. dux-shell has a recovery pass for this (`core/internal/server/trayrecovery/recovery.go`).
- Each domain is a bare `tokio::spawn` (`runtime.rs:210-260`). A panic ends one service silently; the panic hook (`main.rs:275-278`) only logs.

Watch `NameOwnerChanged` for polkit, BlueZ and the owned names, restart a domain that exits, and report per-service health in `msg status`. niri's event stream is not reconnected either, which matters little because losing the compositor ends the Wayland client and the unit restarts it.

Related: `niri_ipc.rs:609-626` re-queries outputs only when an unknown output name appears, so a mode or scale change on a known output leaves the geometry used for fullscreen detection stale.

### W7. Failures are invisible (should, S to M)

`Event::SessionActionFailed` only logs (`crates/triton/src/shell/system.rs:181-184`), so a refused suspend or shutdown does nothing on screen. Bluetooth connect failures, brightness writes and preference saves are likewise log lines. dux-shell has a toast service with error toasts (for example `quickshell/Services/AudioService.qml:855-861`). Use an inline error on the row that failed, or a shell notification.

### W8. Bluetooth cannot pair devices that need a code (should, M)

The agent declares `NoInputNoOutput` (`crates/triton-services/src/bluetooth.rs:100-111`) and implements only release and cancel. Keyboards, phones and car kits that need passkey entry or confirmation cannot pair. dux-shell has a pairing broker and modal (`core/internal/server/bluez`, `quickshell/Modals/BluetoothPairingModal.qml`). GNOME Shell and Settings both handle this. Move it to must if you use a Bluetooth keyboard.

### W9. Clicking a notification may not raise the app (should, S to M)

The server emits `NotificationClosed`, `ActionInvoked` and `NotificationReplied` (`crates/triton-services/src/notifications.rs`) but never `ActivationToken`. On Wayland an app usually needs that token to focus itself. It requires requesting an `xdg-activation` token for the click. Related: desktop entries' `DBusActivatable` and `Path=` are ignored when launching (`apps.rs:287,312`).

### W10. The systemd unit (should, S)

`systemd/triton.service` is `Type=simple` with `WantedBy=graphical-session.target`. Enabling it starts Triton in every graphical session, GNOME included, and nothing waits for the shell to be ready. dux-shell is `Type=notify` with reload and restart status (`assets/systemd/dms.service`) and is wired to the compositor's unit with `add-wants` (`core/internal/config/session_units.go`). The binds also run bare `triton` from `PATH` while the unit runs `/usr/bin/triton`.

`install` appends an include that needs niri 26.04 without checking the version or running `niri validate` (`niri_config.rs:36-38,268,446`). If `config.kdl` does not exist it creates one holding only the include (`niri_config.rs:447-475`), which would replace niri's default configuration.

### W11. Preferences are read once and rewritten whole (should, M)

Preferences load at startup (`crates/triton/src/shell/prefs.rs:29`, `prefs.rs:112`) and are not watched. `save` writes all five known keys from memory (`prefs.rs:146-180`). Unknown content is kept, but a hand edit to a known key made while Triton runs is overwritten the next time any setting changes, which contradicts `docs/design-spec.md` ("hand edits are kept"). There is no config version. dux-shell watches its files and migrates by version (`SettingsData.qml:1842-1855,3725-3735`, `quickshell/Common/settings/SettingsStore.js`).

### W12. CLI details (should, S)

- `triton msg wallpaper <path>` passes a relative path through (`crates/triton/src/cli.rs:819-828`), and the daemon resolves it against its own directory.
- The daemon answers "wallpaper updated" before the image is decoded (`shell/ipc.rs:39-43`).
- Bare `triton` starts a daemon with the fake backend (`cli.rs:135-147`), a trap once installed.
- There is no `--version`, no completions, and the usage text is written apart from the parser. The protocol has no version.
- The IPC server handles one connection at a time (`ipc.rs:309-328`).

### W13. Memory and process use (should, S)

- Notification images are kept as raw RGBA up to 1024 by 1024 (`crates/triton-services/src/notifications.rs:29`) with a history of 100 (`crates/triton/src/notifications/mod.rs:20`). The ceiling is about 400 MB. Downscale to display size.
- Clipboard entries may be 8 MiB each (`clipboard.rs:36`) with 100 unpinned kept and pinned ones uncounted (`history.rs:9,141`): about 800 MB or more. Cap total bytes.
- Every NetworkManager signal burst rereads all objects and then each saved profile's settings (`network.rs:160-200`). Cache profiles.
- Each audio refresh spawns five `pactl` processes (`audio.rs:143-149`).
- `refresh_pictures` starts a thread per picture (`shell/system.rs:464-485`); `docs/rust-conventions.md` asks for bounded work.

None of these were measured.

## Features by area

Each entry gives what Triton has today, where dux-shell does it, and why it matters.

### Power, idle and lock

**F1. Suspend on idle (must, S to M).** Triton dims at four minutes and locks and powers off screens at five, fixed (`crates/triton-services/src/idle.rs:30-31`, `shell/system.rs:191-212`). It never suspends, and does not distinguish battery from mains. An unplugged laptop left open drains. dux-shell has per-source monitor, lock and suspend timeouts, a post-lock screen timeout and a fade before locking (`quickshell/Services/IdleService.qml:18-25`). Add the timeouts to the Power page, and give the lock a short grace period. Locking before suspend already works (`session.rs:200-260`), though the engine requests list a one second delay.

**F17. Lock and greeter refinements (nice, M).** No fingerprint, no keyboard layout indicator, no media or notifications on the lock screen. Session files are parsed without `DesktopNames` or `TryExec` (`crates/triton-services/src/greetd.rs:173-190`), and the greeter sets `XDG_SESSION_TYPE` and `XDG_SESSION_DESKTOP` but not `XDG_CURRENT_DESKTOP` (`greeter/mod.rs:530-535`); setting it is a small "should". The PAM service falls back to `login` and no PAM file ships (`lock/auth.rs:81-87`). dux-shell: `quickshell/Modules/Lock`, `quickshell/Modules/Greetd`, `dms auth` for PAM management.

**F19. Switch user (nice, M).** GNOME Shell has it; Triton has none. dux-shell: `quickshell/Modals/SwitchUserModal.qml`.

**F23. Keep awake (nice, S).** dux-shell has a timed idle inhibitor (`SessionService.qml`, `idleInhibitedUntil`). Triton has none. GNOME has no native toggle, so this is optional under the scope rule.

### Displays, brightness and multiple monitors

Handled today: a bar per output, workspaces filtered by output, lock and greeter surfaces per output, fractional scale, night light applied to new outputs, and panels dropped with their output.

**F3. Display configuration (should, L).** The Displays page offers brightness and night light only (`crates/triton/src/settings/pages.rs`, `displays`). Users must edit niri KDL for resolution, scale, refresh, rotation, VRR and arrangement. The roadmap names only arrangement. dux-shell has the full set with a canvas, saved profiles and a confirm-or-revert dialog (`quickshell/Modules/Settings/DisplayConfig`, `quickshell/Modals/DisplayConfirmationModal.qml`, `core/internal/server/wlroutput`). Write an owned include file per ADR-0004, and make the revert timer part of the first version. ICC profiles (dux-shell `core/internal/server/wayland`) are nice to have.

**F8. Brightness (should, M).** Only the first `/sys/class/backlight` device is used (`crates/triton-services/src/session.rs:34`). No DDC for external monitors, no keyboard backlight, and outside changes are only seen when a panel asks for a refresh (`panel/mod.rs:221`). dux-shell: `core/internal/server/brightness` (DDC, udev, software). GNOME does not do DDC, so that part is nice to have.

**F9. Night light (should, S to M).** Fixed 4000 K (`night_light.rs:25`), manual only, and not in preferences (no field in `crates/triton/src/prefs.rs`), so it is off after a restart. dux-shell has schedules, sunset by location and two temperatures (`quickshell/Common/SessionData.qml`, `nightMode*`). GNOME Settings has schedule and temperature.

**F22. Per-output wallpaper (nice, S).** IPC accepts `--output`, but only one path is saved (`wallpaper_library.rs:159`) and keeping a wallpaper clears per-output choices (`shell/wallpaper.rs:112-126`).

### Input, keyboard, accessibility, language

**F4. Keyboard, mouse and touchpad (should, M to L).** Triton shows an OSD on layout change (`crates/triton/src/niri_ipc.rs:503-515`) and nothing else: no indicator, switcher or settings, and no layout shown at lock or login. Mouse and touchpad pages are on the roadmap. dux-shell: layouts, variants, repeat, per-window memory, and touchpad options (`quickshell/Modules/Settings/KeyboardTab.qml`, `MouseTouchpadTab.qml`, the `KeyboardLayoutName` bar widget).

**F10. Input methods (should, L).** There is no `text-input-v3`; `crates/triton-kit/src/input.rs:33-41` has only an unused preedit hook. CJK users cannot type in the launcher, search, replies or Wi-Fi fields through an IME. Compose and dead keys do work through SCTK's compose handling. dux-shell gets this from Qt.

**F11. Accessibility (should, L).** No AccessKit or AT-SPI, no high contrast, no text scaling; only reduce motion. GNOME Shell has all of these. Start with text scale and contrast (M), then the accessibility tree. dux-shell is only partly there (some `Accessible.` annotations and RTL), so it is not much of a model.

**F14. Localisation (nice for 1.0, M to set up).** Strings are English literals, dates use English arrays (`bar.rs`, `format_date`). Only desktop entry names are localised (`apps.rs`). dux-shell has `I18n.tr` and 22 languages (`quickshell/translations/poexports`). Pick the mechanism before the string count grows.

### Network and devices

**F5. Network (should, L).** Triton joins visible networks with a PSK (`crates/triton-services/src/network.rs:250-262`). Empty SSIDs are filtered out (`network.rs:108`) with no join-by-name; there is no NetworkManager secret agent, no 802.1x, no VPN, and wired state is a single bool (`model.rs:61`). Without a secret agent, a stored password that stops working or a VPN that prompts has nowhere to ask. GNOME Shell and Settings do all of this. Order: secret agent, VPN toggle, hidden network, enterprise. dux-shell: `core/internal/server/network` (agent, VPN, hotspot, cellular, secret service, QR) and the Network settings tabs.

**F20. Airplane mode, captive portal (nice, S to M).** Absent. Both are GNOME Shell features.

**F6. Removable drives (should, M).** There is no udisks use anywhere. GNOME Shell mounts and offers to eject; with niri alone, a USB stick only appears once a file manager mounts it. I found no removable drive handling in dux-shell either (only a code comment mentions UDisks); this comes from the scope rule.

**F16. Per-app volume (nice, M).** `audio.rs` lists sinks, sources and recorders but no playback streams. GNOME Settings has Volume Levels. dux-shell: `quickshell/Services/AudioService.qml`, `Modules/ControlCenter/Details/AudioOutputDetail.qml`.

Printers: GNOME Settings configures them, so they are in scope on paper. Recommend skip; other tools cover it. dux-shell: `core/internal/server/cups`.

### Shell surfaces

**F7. Calendar popover (should, M).** The bar clock has no click action. GNOME Shell shows a calendar, events, world clocks and weather there, so they are in scope and absent from the roadmap. Ship the month grid first (S); events and weather are nice to have. dux-shell: `quickshell/Modules/DDash`, `Services/CalendarService.qml`, `Services/WeatherService.qml`.

**F15. Notifications (nice, M).** No per-app settings, no timed or scheduled Do Not Disturb, no sounds or volume feedback, no D-Bus activation file, history in memory only. Hover pauses toasts already. dux-shell: `NotificationRules` settings, `doNotDisturbUntil`, do-not-disturb during screen sharing, history on disk, `Sounds` tab. Digital wellbeing (`core/internal/server/wellbeing`) is a GNOME Settings feature, so in scope, but skip for 1.0.

**F18. Remaining settings panels (nice, L together).** The roadmap lists Windows, Mouse, Apps and Users. GNOME Settings also has date and time, region and language, privacy and online accounts. Default apps is the most useful of these. dux-shell: `DefaultAppsTab`, `UsersTab`, `LocaleTab`, `AutoStartTab`. XDG autostart itself is handled by the session under `niri-session`, so Triton need only edit entries, if anything. Online accounts: skip. Keyring and password prompts were not checked.

**F24. Theming (nice, M).** Triton sets GTK CSS, niri colours and `color-scheme`. It does not set the GTK 3 theme (`adw-gtk3`), accent colour, icon theme, cursor or fonts, and Flatpak access to the CSS was not checked. dux-shell: `quickshell/scripts/gtk.sh`, `qt.sh`, Theme tabs.

**F21. First run (nice, M).** None. dux-shell shows a welcome flow with a doctor page (`quickshell/Modals/Greeter`) and a changelog modal. A doctor command covers most of the value.

### Out of scope under the rule

Notepad, process list and system monitor, file browser, colour picker, QR generator, system updater, trash, terminal multiplexer launcher, dock, desktop widgets, Tailscale, lyrics and video screensaver are apps or extras that neither GNOME Shell nor GNOME Settings provides as part of the shell. Screenshots belong to niri, and Triton already shows the result card. The launcher already has a calculator (`crates/triton/src/calc.rs`).

## Architecture

**Config and settings layering.** Triton keeps a small `~/.config/triton/config.kdl` plus single-purpose files in the state directory, and owned niri includes. This is much clearer than dux-shell's `SettingsData.qml` (about 4100 lines) with a spec and a store beside it. Take three things from dux-shell: watching the file (W11), a version field with migrations, and treating a read-only file as read-only (W5). Defaults, then user file, then GUI overrides in the state directory would solve the hand edit problem without rewriting what the user wrote.

**Hot reload.** niri includes reload through niri's watcher. Triton's own config does not reload. See W11.

**IPC and CLI.** One Unix socket with JSON request and reply is right. dux-shell has a much larger surface: `ipc list`, dozens of targets, and a CLI covering brightness, DPMS, outputs, clipboard, keybinds, doctor, backup and setup (`core/cmd/dms`). Worth taking: `--version`, a protocol version, `ipc list` or completions generated from one table (F25), caller-side path resolution, and `msg dpms`. Leave the rest.

**Theming of external apps.** Computing colours in process with `material-colors` is better than dux-shell's matugen subprocess and some two dozen templates. How the files are installed is worse (W1).

**Plugins.** Triton has none, which is the right choice for 1.0. dux-shell loads user QML into the shell process from `~/.config/dms/plugins`, with a git-backed registry and a manifest schema (`quickshell/PLUGINS`). The manifest lists permissions; I found no sandbox and did not check what enforces them. If extension is ever wanted, start with a data-only or out-of-process protocol.

**Process model and recovery.** One shell daemon, services on one current-thread tokio runtime, and separate lock and greeter processes. This is sound and better than dux-shell's two-language pair for security and for reasoning. What is missing is recovery: supervision inside the process (W6), cgroup separation for the locker (W3), readiness (W10).

**Privilege separation.** Good. PAM runs in the lock process, login goes through greetd, polkit uses its helper and only accepts requests from the authority. Two gaps: `Secret` (`crates/triton-services/src/model.rs:13`) is not zeroed on drop, and the PAM service file is not shipped. Do not copy dux-shell's tooling that escalates through sudo, doas or run0 (`core/internal/privesc`) to install packages and change system files.

**Diagnostics and logging.** `tracing` to stderr with `RUST_LOG` (`main.rs:265-270`), which reaches the journal under the unit. No `doctor`, no service health, no way to raise the log level at runtime. dux-shell's doctor checks versions, dependencies, config files, systemd units, the settings portal and fonts (`core/cmd/dms/commands_doctor.go`). **F12 (should, S to M):** `triton doctor` reporting niri version, include installed, bus name owners, PAM file, `pactl`, portal and unit state.

**Testing.** A strength: about 550 `#[test]` functions, fake backends, service tests and headless snapshots. There is no CI (no `.github`). dux-shell runs Go and QML tests in CI (`.github/workflows/go-ci.yml`, `qml-tests.yml`) and includes a sleep-lock test. Add `mise run check` to CI (part of F13), and tests for the failure paths above: service restart, resume, symlinked config.

**Packaging and versioning.** Version 0.1.0, `publish = false`, MIT declared in `Cargo.toml` but no LICENSE or README at the root. **F2 (must, M):** `mise run install` for the binary, unit, `/etc/pam.d/triton-lock` and greetd files. A Fedora package can follow. dux-shell ships packaging for many distributions, a Nix flake, `dms update` and a changelog; its breadth is not needed. **F26 (nice, S):** dux-shell has `dms backup create|restore`; with config this small, documentation is enough.

**Performance and memory.** The retained engine and bounded queues are good. See W13.

## Status of the earlier audit

From `docs/audits/dux-shell-and-noctalia.md`, which describes the retired implementation. That file should be marked superseded.

| Item | Today |
|---|---|
| `add-wants niri.service`, `Type=notify`, `BusName=`, `sd_notify` | Lost. The unit is `Type=simple`, `WantedBy=graphical-session.target`; no `sd_notify` |
| `optional=true` includes | Present (`niri_config.rs:38`) |
| Capability probe with `niri validate` | Lost; only a doc comment mentions it |
| `mise run install` | Lost; `mise.toml` has no install task |
| `triton doctor` | Lost |
| Suspend waits for a secure lock | Present, rebuilt on a logind delay inhibitor (`session.rs`) |
| Persisted settings | Present as `config.kdl` plus a state file for DND. Night light is no longer saved |
| Toast hover pause | Present (`notifications/mod.rs:340-350`, test at 496) |
| Serialised last-wins wallpaper pipeline | Appears present in a new form (`shell/wallpaper.rs:229-230`); I did not trace every race |
| `msg status` and request/reply | Present (`cli.rs:522`) |
| niri keyboard layout events | Present |
| niri DPMS | Used by idle; `triton msg dpms off|on` is lost |
| `ShowHotkeyOverlay` on `Mod+Slash` | Lost; no such bind, though a comment at `niri_config.rs:405` mentions the overlay |
| `inhibit.rs` removed | Still right: no ScreenSaver server in the tree. The bus-owner report went with `doctor` |
| Three-layer config and hot reload | Open (W11) |
| One IPC schema, caller working directory | Open (W12, F25) |
| Idle grace fade and DPMS pair | Open. A dim step covers part of it; the `msg` pair is gone |
| Toast stable slots and history file | History file open. Updated toasts keep their place |
| Click shield and unloading panels | Appears present: popovers use a full-output overlay surface (`panel/mod.rs:250-265`) created per panel |
| `config get/set` | Open. Low value until config grows |
| Plugin slot design | Open. Recommend dropping |
| PAM helper binary | Superseded by greetd and a separate lock process |

## What not to copy

- **In-process lock screen.** Triton's separate process is better once W3 is fixed.
- **Unsandboxed plugin registry.** Third-party code in the process that draws password prompts.
- **Multi-compositor support.** niri only is deliberate; the abstraction would cost every feature.
- **One large settings object.** Keep preferences typed, small and per domain.
- **App features** listed under "Out of scope". Each is permanent maintenance.
- **Dock, island and frame bar variants.** They conflict with one design source (ADR-0006).
- **Dozens of third-party theme templates and a matugen subprocess.** Offer GTK and niri, and let users template the rest.
- **Editing PAM or `/etc` with sudo from the shell's own tooling.** Packaging should install system files.
- **`curl | sh` installer.**
- **Config writes from the UI layer, and a second socket for subscriptions.**

## What could not be checked

- Nothing was run on either side. W2, W3, W4, W6, W9 and W13 are inferences from code and platform semantics; confirm each with a test before and after fixing. For W3, use a nested session.
- dux-shell was surveyed by module, service, settings tab and command names, with selected files read. Its QML and Go were not read in full, so details of how well its features work are unverified.
- Triton's rendering, bar, launcher and panel code was not reviewed line by line, and visual fidelity to the design boards was not part of this.
- Memory, CPU and battery use were not measured.
- Not checked: keyring prompting, portals, Flatpak access to theme files, behaviour on GPU reset or after long suspend, hotplug under real hardware, and greeter behaviour with several users or outputs.
- Noctalia, the other subject of the earlier audit, was not looked at again.
