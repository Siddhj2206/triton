# Audit 2: the codebase

The second of three audits. Audit 1 (`docs/audit-1-design.md`) covered what
Sid sees. This one covers the code underneath:
- whether features hold up end to end when services go missing or restart,
  niri reloads, screens come and go, D-Bus calls fail, two things race, or the
  shell restarts;
- implementations that are janky or more complicated than they need to be;
- code that sits in the wrong layer or module;
- the conventions.

Audit 3 (performance) can start from section 3's notes. Section 1 lists what
was found, section 2 what was fixed, commit by commit, and section 3 what is
still open and why.

Done on `master`, December 2026, `a13c6b8` to `d0693d6`, in 94 commits.
Refactors and engine and kit changes were allowed for this audit. Behaviour
that audit 1 settled was kept unless it was a bug.

Six surveys read the code:
- the shell core;
- the engine;
- the niri integration;
- `triton-services`;
- the UI that should be kit;
- the kit and design crates.

They found about 140 items. Fixes went in eight batches, in order: crash
resilience, outputs, niri and file writes, services, engine, kit, UI
duplication, and shell structure. A few fixes are Sid's own reports from the
real session.

How things were checked:
- `mise run check` passed before every commit.
- Every visual change was compared in headless snapshots (`mise run snap`)
  before and after.
- Nothing ran on the real session or in a nested dev session. Section 3 lists
  what still needs real hardware.

## 1. Findings

### Crashes

- **The retained layout tree can crash a frame.** This is the class behind
  the earlier "shell dies when a popup opens" crash (`ce1a455`).
  - Taffy keeps, for each containing block, a list of the absolutely placed
    boxes it lifted out of flow. That list is refreshed only when Taffy lays
    that block out again.
  - The list goes stale when the block is hidden, cached or emptied. Taffy's
    rounding pass then reads nodes that no longer exist and panics.
  - `ce1a455` closed one way in (a container emptied of its children). At
    least two others were still open: a hidden node losing an absolute
    child, and a node moved out of absolute placement and then removed.
  - A random test found both of them on its first run.
- **A panic on a worker thread killed only that thread.** The process kept
  running. A dead decoder, writer or watcher thread left that subsystem
  frozen with no sign of it.
- **The systemd unit had no watchdog and no start limits.** A shell whose
  loop hung looked alive.
- **After a restart while locked, the shell thought the session was
  unlocked.** A locker that kept crashing was given up on. While the shell
  was down, the lock key did nothing.
- **Smaller crash paths:**
  - `expect`s and indexing that held only by luck (the wallpaper fade, the
    bar fit, launcher actions);
  - a glyph-atlas upload that panicked when texture creation failed;
  - EGL context loss, which froze the shell or panicked.

### Screens and hotplug

- **The engine never reported an unplugged output.** SCTK still lists the
  dying output during the callback, so the app saw no change. A replug was
  not a change either.
- **A surface asked for on a missing output went to another output.** For a
  lock surface that is a protocol error (`duplicate_output`). A refused lock
  was asked for again on every sync.
- **Transients stayed on an unplugged output, still marked open.** Alt+Tab
  stopped working.
- **Real hotplug never re-read the displays.** The keep-display question
  never came back.
- **A screen plugged in during the 20 s keep window never got its profile.**
- **Auto-rotate lost to a saved profile on hotplug.**
- **Fullscreen was judged against output sizes that went stale** after a
  change of scale, mode or rotation.

### niri

- **The event stream was never reconnected.** niri drops slow readers, and a
  niri restart left the shell deaf.
- **Re-reading niri's files after our own writes raced with Settings
  edits.** A stale read could undo an input, shortcut or layout change that
  had just been made.
- **A failed niri reload was only logged.** The check ran on the fragment,
  not the whole config.
- **Writes outside `NiriWriter` ran on the event loop with fsync.** These
  covered prefs, notes, theme files and profiles. A write that was dropped or
  failed left Settings showing a value that was never saved.
- **Owned files were rewritten at every start and on every write.**
  `index.kdl` was rewritten on each setter, and niri reloaded for nothing.
- **The `outputs.kdl` parser was line-based.** It dropped blocks that were
  indented or joined.
- **Smaller niri bugs:**
  - a `border {}` in an included file was read as "on";
  - turning on hover focus dropped the user's own options;
  - a corrupt profiles file looked the same as a missing one and was
    overwritten;
  - revert and keep sent six requests per screen and stopped at the first
    error.
- **The niri code was spread across the crate root.** It was six modules,
  and `niri_config.rs` mixed file I/O, renderers and install logic.

### Services

- **Watching services that exit when idle started them again forever.**
  timedated, hostnamed and GeoClue were restarted about every 30 s.
- **A sound event re-read everything through seven `pactl` processes.**
- **Every NetworkManager signal re-read every saved profile.**
- **The tray re-read every item on anyone's signal.**
- **One slow command froze a whole domain.** For example, a restart-into
  password prompt held up lock handling.
- **The power-saver hold went stale** when power-profiles-daemon restarted.
- **The backlight was picked alphabetically and read only on refresh.** The
  idle dim saved the wrong level.
- **Accounts and the proxy were read once and never followed.**
- **Some failures were silent** (media and tray commands).
- **Notification ids were reused, and polkit leaked its `withdrawn` set.**
- **The hotspot key fell back to `aaaaaaaa`.**
- **A missing system bus at start was final.**
- **The seam leaked.**
  - The shell wrote gsettings, played sounds and ran `locale` itself,
    branching on the backend.
  - The fake backend's optimistic reducer was the real one's, and its diff
    was edited by hand for each field. Eight fields were missing.

### Engine

- **Leaks:**
  - per-surface Wayland objects (viewport, fractional scale, blur) were never
    destroyed;
  - frame intervals grew all session;
  - a removed keyboard left its state behind.
- **Damage:** a full repaint was forgotten by the buffer-age history, so
  stale content came back on older buffers.
- **Structure:**
  - `paint_node` was one 970-line function;
  - `platform/mod.rs` and `ui/mod.rs` each held several modules;
  - the public API exported internals.
- **Wrong layer:** `Theme` and materials were styling inside the engine.
- **Dead code:** `Element::layer` / `LayerCache` had no users and was wrong
  with more than one surface, yet the guide recommended it.
- **Smaller:**
  - `KeyDown` lacked the modifiers that `KeyUp` had;
  - `unsafe` was less scoped than the docs said;
  - a closing surface each held its own timer.

### Kit and design

- **Visible bugs:**
  - a state layer over a transparent fill darkened instead of tinting;
  - the badge asked for a font weight with no face.
- **Copied code:**
  - hover and press were written out about 25 times;
  - the toast had its own button system;
  - the kit had two selectable rows;
  - there were four calling conventions.
- **Default `NodeKey`s collided.**
- **Unused or misplaced:**
  - dead components (checkbox, radio, tooltip);
  - per-surface tokens in `triton-design`;
  - literal sizes inside components;
  - `pill` and `power_menu` named for one surface but living in generic
    modules.
- **A held power-menu cell waited for a drag `End` that might never come.**

### UI that should be kit

These are audit 1's "rebuilt kit pieces", traced in the code:
- three hand-built dialog cards beside an unused kit dialog;
- the lock screen's own power menu, password pill and Caps Lock chip;
- two process tables, neither using a kit row;
- eight section-header variants;
- a third hand-built menu in the tray;
- empty and loading states that bypassed the kit;
- one sidebar written twice (Settings and the System Monitor, which also
  borrowed Settings' tokens);
- the OSD measuring text to size a copy of the kit's button.

`scroll_area` needed a fixed height, so six surfaces worked theirs out by
hand. One of those sums made the System Monitor's details card run off the
bottom of the window.

### Shell structure

- **State duplication:**
  - preferences lived in three places (`ShellState`, `Prefs` and
    `TritonShell`);
  - the stats popout's state sat at the top level;
  - Settings had five "which picker is open" fields.
- **`open_panel` was a chain of special cases per panel.**
- **`send()` intercepted shell intents,** and optimistic changes never rolled
  back when the service call failed.
- **`handle_event` re-entered itself from inside handlers.**
- **The bar owned the global clock.**
- **The IPC server served one client at a time with a 5 s timeout.**
- **Unbounded or polling code:**
  - the list of played sounds grew forever;
  - timed Caffeinate and Do Not Disturb polled every minute;
  - each picture decode got its own thread.
- **Commands thrown away:** `lock_screen` and `locker_event(Locked)` dropped
  theirs.
- **Module layout:**
  - `lib.rs` was a flat list of 60 modules and about 80 re-exports, mostly
    for tests;
  - `policy.rs` and `region.rs` were grab bags;
  - the `settings/` layout mixed one-file-per-page with lumped files.
- **Search catalog:** Settings' search entries were kept by hand and could
  name rows that don't exist.

### Sid's reports during the audit

- **Caffeinate:** its description ran off the card and its seven duration
  rows overflowed it.
- **Do Not Disturb:** its durations were five loose chips.
- **Auto-rotate:** a rotation set by hand was undone by the next niri reload.
- **Power menu:** the "Restart into" row was off-centre, and it showed raw
  "UEFI:" labels.
- **System Monitor:**
  - its details card was cut off at the bottom;
  - it didn't show in the launcher.

## 2. What was fixed

Grouped by batch, in commit order. "Not run for real" points to section 3.

### Crashes

| Commit | Area | What changed |
|---|---|---|
| `8639713` | Engine | A frame that removes an absolutely placed node, or changes a node's `position`, lays out from a fresh Taffy tree. This one rule replaces `ce1a455`'s special case. A solve that panics is retried once on a fresh tree (`LayoutTree::recovered_panics`). A new test, `tests/retained_layout_fuzz.rs`, makes random edits to a retained tree and compares it with a fresh solve: 150 seeds of 60 frames in `check`, more with `TRITON_LAYOUT_SEEDS`. 3,000 seeds pass. With the rule turned off, it fails at seed 1. |
| `cd3913f` | Shell | A new `crash` module. Every panic logs a backtrace and the thread's name. Off the main thread the process aborts, so systemd restarts it rather than leaving a frozen subsystem. Picture decoders run in `crash::contained`, so a bad file fails only that picture. |
| `e401f8c` | Service | Watchdog (30 s, fed from the event loop), ten starts a minute, restart after 500 ms. |
| `2ad2864` | Lock | `triton lock` leaves a pidfile while it holds the session. A restarted shell adopts a live locker and restarts a dead one. A locker that keeps crashing is retried after 5 s, 30 s and then every 120 s, never given up (`LockState::Orphaned` counts as locked). |
| `43aedf3` | Lock | `triton msg lock` becomes `triton lock` itself when no shell answers, so Super+Alt+L locks while the shell is down. |
| `b44f56c` | Shell, engine | Lucky `expect`s and indexing are replaced. A failed atlas upload logs and skips instead of panicking. |
| `f3e880a` | Conventions | rust-conventions §5 sets out the abort policy and when to use `crash::contained`. |
| `26362f2` | Engine | EGL context loss ends the run with `GpuLost`, so systemd restarts the shell instead of it drawing nothing. |

### Screens and hotplug

| Commit | Area | What changed |
|---|---|---|
| `883de40` | Engine | Unplugs are reported. A surface for a missing output waits for it and is never moved. Lock surfaces go one to an output. A refused lock isn't asked for again until the app drops its lock surfaces. |
| `47c307a` | Shell | `on_outputs_changed` is the one entry point. Transients on a gone screen move to the focused screen or close (`OnOutput`). Alt+Tab survives an unplug. New `tests/hotplug.rs`. |
| `6f05a4b` | Displays | A screen plugged in during the keep window gets its profile. The sensor's rotation goes on top of a restored profile. `display-profiles.kdl` is the one source of truth, and `outputs.kdl` is written from it. |
| `5c92e84` | niri | Fullscreen is judged against the engine's current output sizes. The event thread's own output inventory is gone. |
| `ca22810` | Displays | While auto-rotate is on, the built-in screen's Orientation is greyed out ("Follows how the device is held"), as in GNOME. One rule, `auto_rotating`, drives both this and the sensor. |

### niri and file writes

| Commit | Area | What changed |
|---|---|---|
| `2076a32` | niri | The niri code moves to `src/niri/`, and `niri_config` is split into binds, rules and outputs. |
| `0d77687` | niri | `outputs.kdl` is parsed as KDL. Hand-indented and joined blocks are kept. |
| `4904c1c` | niri | `ipc::follow` reconnects the event stream, backing off from 100 ms to 5 s. When niri comes back, the shell reads the displays and files again. The lock's keyboard layouts use the same reader. |
| `2ed01ed` | Writes | One `triton-writer` thread does every file write, in order. A newer write to the same file replaces one still waiting. Reads of niri's files are queued behind pending writes, and a read older than the last write is dropped and redone. A failed write becomes a note, and a full queue re-reads. A broken profiles file is never overwritten. |
| `68e9822` | niri | A failed reload runs `niri validate` on the whole config and says why in a note. Files that hold the same bytes are not rewritten, so niri doesn't reload for nothing. |
| `6bee7c6` | niri | `border {}` in an included file isn't read as "on". Hover focus keeps the user's own options. |
| `9e40109` | niri | Changing a screen uses one connection and sends only the fields that differ. It sends every request and lists each refusal. |
| `b4ceb88` | Wallpaper | The colour seed is worked out on the decode thread, not the UI thread. |

### Services

| Commit | Area | What changed |
|---|---|---|
| `75999b9` | Services | `Changes::on_demand` and reads that don't auto-start, so timedated, hostnamed and GeoClue are no longer started every 30 s. The power-saver hold comes back when power-profiles-daemon restarts. |
| `2c19715` | Network | Saved profiles are cached and dropped only on settings signals. The scan deadline is set once. The hotspot key uses `getrandom`, and the hotspot takes the machine's name. |
| `b4fea07` | Session | Each session action runs as its own task, so a password prompt can't block lock handling. The backlight is chosen by type, as gsd-backlight does, and followed through `EPOLLPRI`. |
| `7245be1` | Services | Accounts are followed live. Fingerprints are read only when they can have changed. Failed media and tray commands give a note. The tray re-reads only the item that signalled. |
| `ec36254` | Notifications, polkit | Spec-correct id reuse, and no leak in polkit's cancel list. |
| `dd16417` | Locks | The Caps and Num Lock files are opened once and read with `pread`. There is still no event source, so the 4 Hz read stays, now cheaper. |
| `0e277cc` | Privacy | `pw-dump` is parsed into slim structs and restarted on a backoff. |
| `d008b69` | Audio | A `pactl subscribe` line drops only the lists it names, so a sound costs one `pactl` call, not seven. |
| `c5d08a4` | Services | A missing bus at start is retried for about 10 s. |
| `668fa37` | Services | `SystemState::predict` is the one optimistic reducer, shared by the real and fake backends. Its diff and `differs` match exhaustively, so a new field is a compile error. |
| `bb72f48` | Services | The whole public seam is in `model.rs`. Network problems are typed. |
| `8d6440f` | Services | gsettings writes, event sounds, opening a folder, measurement units and the proxy go through `Command`s to a new `desktop` domain. The shell no longer branches on the backend for them. |

### Engine

| Commit | Area | What changed |
|---|---|---|
| `c139efa` | Engine | A full repaint reaches the older buffers in the age history. |
| `730820d` | Engine | Per-surface Wayland objects are destroyed. A removed keyboard or pointer is released and forgotten. |
| `f2e0709` | Engine | Frame intervals are capped at 1024. One timer handles every closing surface. |
| `6bc28ba` | Engine | `KeyDown` carries modifiers. |
| `8876db3` | Engine | `Element::layer` and `LayerCache` are deleted. |
| `b56656a` | Engine | `as_bytes` takes only `unsafe trait Pod` types. The crate docs list every `unsafe`. |
| `f7bfe75`, `0869ef9`, `bcc02c4` | Engine | `ui/mod.rs`, `platform/mod.rs` and `paint.rs` are split into modules. |
| `1d80417` | Engine | Internals are private. Tests read frames through a `draw` module. |
| `dde0b1b` | Kit | `Theme` and `.material()` move to the kit (`MaterialExt`). The engine keeps the primitives. |
| `3d0d3a0` | Docs | Engine requests for tweens kept by the shell and charts sized by hand. |

### Kit, design and small shell fixes

| Commit | Area | What changed |
|---|---|---|
| `999193b` | Design | State layers over transparent fills tint, using straight-alpha `over`. |
| `81c96ac` | Kit | One `state_layers(fill, ink)` replaces 25 hover/press pairs. |
| `7e81ee7` | Design | Only the shipped font weights exist. The extra sizes are type roles, and a test walks every role. |
| `d84b1a3` | Kit | Components debug-assert a real key (`require_key`). |
| `12f9925` | Engine | `DragPhase::Cancel` when the pointer leaves mid-drag. The power hold handles it. |
| `1730ff9` | Kit | Toast actions are kit buttons. |
| `187675c` | Kit | List rows and picker rows share their inks. |
| `831f9ed` | Kit | Unused components and their tokens are deleted. |
| `73650fd` | Kit | `pill` is renamed `workspace_pill`. The power menu and toast get their own files. |
| `1f279d4`, `5a7633c`, `26ff3e5` | Design, kit | Repeated literals become tokens. |
| `7619fe5` | Shell | The reduced-motion fade is one constant. |
| `34cc4cd` | Design | `Animated` and the band geometry move to the engine. |
| `629d6d1` | Docs | design-spec says what materials really do. |
| `a114528` | Conventions | rust-conventions §11: kit widget signatures. |
| `20cc306` | Shell | What tests read back (commands, actions, sounds) is one `Recorder`, capped at 512. |
| `fd74495` | Shell | The wall clock lives on `ShellState`. Bar timers are keyed per output. |
| `2776c59` | Shell | Each handler ends in one `after()`. Nothing re-enters `handle_event`. |
| `332cc80` | Shell | Locking closes the switcher. |
| `c2f4241` | Shell | Timed Caffeinate and Do Not Disturb set one timer for their whole remaining time, instead of polling. |
| `123ca6b` | Shell | Pictures decode on two shared threads. |
| `aaac4d9` | IPC | Each connection gets its own thread, at most 16 at once. |

### UI into the kit

| Commit | Area | What changed |
|---|---|---|
| `13220c2` | Kit | `dialog_card` is the one dialog card. Auth, rename and keep-display use it, and the unused dialog is deleted. |
| `ac544e7` | Kit | `scroll_area` takes a `ScrollExtent` (`Fixed`, `AtMost`, `Fill`), and the hand-worked heights go. This fixes the System Monitor's details card running off the window. |
| `431956e` | Lock | The power menu is the kit `menu`. |
| `c197ca7` | Kit | `password_field` has the lock's pill style, status ring, busy ring and dot masking. The lock uses it with the kit's Caps Lock chip. |
| `e1f913e` | Greeter | Its card and tokens are its own, and its buttons are kit buttons. |
| `6bc9968` | Kit | `table_header` and `table_row`, used by the System Monitor and the stats popout. |
| `74d2aa9` | Kit | `section_header` in two styles replaces eight variants. |
| `6a337bb` | Kit | `menu_rows`. The tray menu uses kit rows and keeps its in-place submenus. |
| `e5fef38` | Kit | `loading_state`. `empty_state` is used in the monitor, stats and agenda. |
| `dfeefff` | Kit | `nav_item`, `window_sidebar` and `page_heading`, shared by Settings and the System Monitor. |
| `b930ba0` | Settings | `Setting::selected` and `Setting::on_click`. |
| `55f3a34` | Kit | `button_width`. The OSD no longer copies the button's padding. |
| `af64701` | Settings | `Page::step` no longer falls back silently. |
| `4640c2f` | Kit | `tag` for process state and drive health. The lock, monitor and stats literal sizes become tokens. |
| `e224c53` | Shell | Thick panels are all `r28` (the launcher board, dialogs, the switcher). This settles audit 1's open radius question. |

### Shell structure

| Commit | Area | What changed |
|---|---|---|
| `99c6ceb` | Shell | Each preference lives once, in `state.prefs`. The stats popout's state lives in its view. Loose fields are grouped (`OwnNotes`, `PowerWatch`, `Wheels`, `Files`, `Watching`). |
| `9d1cd22` | Panels | `PanelView::open` and `on_open` effects make `open_panel` one path. |
| `7cf93f2` | Shell | `send()` only reaches the services. Night light and session actions are effects. A failed volume, brightness or power-mode change goes back to what the service last reported. `lock_screen`'s commands are passed on. |
| `48b8946` | Settings | One `Option<OpenList>`, so one inline picker is open at a time. |
| `dca91e6` | Settings | A test renders every page and checks that each search entry names a real row. The orphaned "Scroll method" entry is gone. |
| `5613e6b` | Settings | One module per page under `settings/page/`, with shared rows in `blocks.rs`. |
| `2f775fd` | Shell | `policy.rs` and `region.rs` are split by feature. |
| `d0693d6` | Triton | Modules grouped into `session/`, `theme/`, `surfaces/` and `util/`. Test-only items move to `triton::testing`, and 27 unused re-exports are gone. |

### Sid's reports

| Commit | Area | What changed |
|---|---|---|
| `42da658` | Quick Settings, notifications | Caffeinate's durations (15m to 8h, ∞) and Do Not Disturb's are each one segmented row, with the running choice selected. The description wraps. Segmented rows with six or more cells pad less. New `infinity` icon. `HeadlessSession::tap_node`. |
| `93043ba` | Power | The "Restart into" row is as wide as its targets and centred. Firmware entries lose "UEFI:". |
| `ac544e7` | System Monitor | The details card is whole (see the kit table above). |
| `192a99a` | Dist | The System Monitor has a desktop entry and an icon, so launchers list it. |
| `ca22810` | Displays | Rotation is greyed out while auto-rotating (see the screens table above). |

### Conventions changed

- **§5, panics.** Off the main thread a panic aborts, and decoders use
  `crash::contained`. The old rule assumed a thread could die quietly.
- **§11, kit widget signatures.** A widget either takes a spec struct with
  its context first, or takes positional arguments in the order key, data,
  context, callback. The four styles the kit had grown are listed as not yet
  converted.
- **Module paths** in the conventions and engine requests follow the new
  `session/`, `theme/`, `surfaces/` and `util/` layout.

## 3. Still open

Roughly in order of what matters.

### Not run for real

Everything here was checked with tests and headless snapshots only. These
need the real session or a nested dev session:
- **Crash and lock recovery:**
  - a real abort under systemd and its journal output;
  - the watchdog;
  - adopting a lock across a real shell restart;
  - pressing the lock key with the shell stopped.
- **Screens:**
  - hotplug of a real screen and of the lock screen;
  - fullscreen after a scale change;
  - the auto-rotate sensor;
  - a real `outputs.kdl` round trip.
- **niri:**
  - a niri restart and a slow reader being disconnected;
  - the toast for a failed reload.
- **Services and hardware:**
  - `EPOLLPRI` on a real backlight;
  - polkit and efibootmgr password prompts, and Sid's real "Restart into"
    labels;
  - timedated, hostnamed and GeoClue exiting when idle;
  - real PipeWire and `pactl`;
  - a failing pactl or power-profiles-daemon call rolling back;
  - gsettings writes and `pw-play`.
- **Engine:** GPU context loss and Wayland object counts as popups open and
  close.
- **UI:**
  - a real tray app's menu;
  - typing on the lock screen, the busy ring and the fingerprint tone;
  - niri's blur behind the new `r28` corners;
  - the loading and empty states, which no snapshot reaches.
- **System Monitor in launchers:** needs `mise run install`.

### Left open on purpose

- **Shortcuts are stored as comments in `binds.kdl`.** They are kept as
  `// yours` and `// removed` lines. Moving them to their own file needs a
  migration that reads the comments from existing files, and a mistake there
  would silently drop Sid's shortcuts. It deserves its own change with a
  migration test. Multi-line or hand-reformatted binds are still dropped,
  with a warning.
- **A panic in any `triton-services` task aborts the shell.** This follows
  the abort rule. Before, it froze that domain quietly. A flaky watcher will
  now show up as a shell restart.
- **Caps Lock and Num Lock are still read four times a second.** LED files
  get no change notifications, niri IPC has no lock state, and keyboard
  modifiers reach the shell only while it has focus.
- **The proxy is not followed live.** `gsettings monitor` misses the child
  schemas, so the proxy is re-read when the Network page opens.
- **Startup reads run on the main thread before the loop starts:** dnd,
  calendars, weather, colour and display profiles, and prefs. Also,
  `defaults::choose` writes `mimeapps.list` on the loop. The shell's
  remaining gsettings reads use blocking calls on named threads. These are
  left for audit 3, which measures what the loop spends.
- **KDL emitting is still hand-formatted.** There are seven format-string
  renderers with no shared builder, and `Section` re-parses lines on each
  read.
- **niri IPC stays in `triton`.** Its stream state emits shell events, so
  moving it into `triton-services` didn't come out naturally.
- **A user `output` block after the Triton include still wins in niri,** and
  is overridden again at each profile restore, now with a note.
- **Shared code not built:**
  - no `Transient<T>`: the five transients already end in one line each, and
    a wrapper would touch every view for no fewer bugs;
  - no shared polkit/network `Prompter`: their cancel and retry flows differ;
  - no shared PipeWire client for audio and the camera: it would need a
    PipeWire or Pulse crate.
- **Kit leftovers:**
  - the accent and bar-mode cards are still hand-built (an `option_card`
    when a third appears);
  - the clipboard's message panel stays as the board draws it;
  - the lock's status tick stays custom.
- **A scroller's own gutter** is the one engine gap left in
  `docs/engine-requests.md`. A gutter inside the scroller would make its
  rows narrower than the rows beside it, so it waits on a design choice.
  The Taffy hoisting bug should also go upstream. Locally it is guarded by
  the rebuild rule and the random test.
- **Wrong earlier:** the hotspot key's "modulo bias" claim was wrong (32
  divides 256), and so was the claim that looping motion keeps frames coming
  under reduce motion. A `FitContent` configure ping-pong was not confirmed.

### Closed after the audit

| Commit | What it closed |
|---|---|
| `f1cbfa1` | `ClickHandler` is a newtype with `Debug`; kit specs derive `Debug`. |
| `6735d89` | Paths stretch to their box, so charts fill the width they get. |
| `a4a7a83` | The wallpaper crossfade runs on the animator, with reduced motion. |
| `7181815` | The input method is enabled only while a caret shows, and told where it is. |
| `f24ca03` | The OSD pill springs to its content's measured size; `button_width` goes. |
| `ca617e1` | New pixels under an image damage only where the image is drawn. |
| `e3331b1` | Hover and press fills ease and the press scale springs. |
| `c289c71` | The runtime and `HeadlessSession` share one output model and placement. |
| `288dab5` | A lock screen found dead at startup counts as a crash: one that will not start keeps the session locked, and its retry reaches the loop. |
| `7322ab5` | The stats popout opens on its last reading, by pill or by `triton msg`. |
| `5fa1b62` | The text-field family takes its context first (§11). |

### Notes for audit 3

Hot paths and suspected slow code, from the surveys and the fix batches:

- **Every update redraws everything.**
  - `apply_updates` clones the whole `SystemState`, including clipboard,
    processes and stats, for every service event.
  - Most events answer `RedrawAll`, which repaints every surface on every
    output, including the wallpaper and Settings.
  - An image change forces a full repaint of every surface.
- **The bar's fit loop** shapes each island's text up to seven times per bar
  per redraw.
- **Per-frame work in the engine:**
  - `present` runs `sync_surfaces` and `app.surfaces()` every frame;
  - it copies the draw list every frame;
  - it sets the swap interval every frame;
  - it advances the glyph atlas's generation once per surface, so one
    surface can evict another's glyphs;
  - `surface_id_for_wl` is a linear scan per pointer event.
- **Animations that may never stop:**
  - an animation that changes no pixel still runs view, layout and paint at
    vsync;
  - `keep_display` asks for continuous frames for a 1 Hz countdown.
- **Allocation every frame:**
  - text fields clone their value;
  - masked text is rebuilt;
  - wave lines and rings are re-sampled;
  - charts build two paths per series;
  - rows build keys with `format!`;
  - the process page builds a set of parent ids;
  - Settings search scores all entries;
  - the OSD measures its text;
  - `Easing::slope` runs Newton twice per animated value.
- **niri:**
  - `NiriFiles::read` walks the config four times on every reload, including
    reloads caused by Triton's own writes (`colors.kdl` on each theme
    change);
  - `emit_windows` and `emit_workspaces` rebuild and sort per event;
  - each `NiriAction` opens a new socket;
  - changing a screen now costs one extra `Outputs` round trip.
- **Writes:**
  - prefs saves read, parse and write the whole file (now on the writer
    thread, coalesced);
  - `desktop` spawns one `gsettings set` per write, including slider-like
    streams such as cursor size.
- **Services:**
  - the stats sampler at 2 s;
  - `power::read` makes five D-Bus calls per UPower signal;
  - printers run `lpstat` after every select arm while the page is open;
  - sounds spawn two threads, `gsettings` and `pw-play`;
  - Caps Lock reads at 4 Hz.
- **Wake-ups added in this audit:**
  - the watchdog, every 15 s;
  - a `FocusedWindowChanged` on every tile resize, which returns without a
    redraw.
- **Reuse in the retained tree is by position, not key.** Inserting at the
  head of a long list (notifications, clipboard) re-types every row's node.
- **Housekeeping:**
  - the cargo wrapper's cleanup deleted the audit's working files under
    `target/` once, so the next audit should keep its notes outside
    `target/`;
  - the headless snapshot code still ships in the release binary;
  - many `triton` modules are still `pub` only for tests, and
    `triton::testing` is where to narrow them.
