# Rust conventions

How code in this repo is written, each rule with a one-line **why**. A rule that gets in the way of good code is wrong: change it here. Target: a long-running desktop process where resident memory and idle CPU matter, on Rust 1.100 and edition 2024.

**The gate is `mise run check`**, defined in `mise.toml`:

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -D warnings`
- `cargo test --workspace --all-targets`
- `cargo test --workspace --doc`

Doctests are load-bearing: `crates/triton-engine/GUIDE.md` is compiled as one. `mise.toml` is the source of truth; if a convention needs a different command, change the task in the same commit.

## 1. Toolchain

- **The toolchain is pinned in `mise.toml`.** We don't add a `rust-toolchain.toml`. Why: two pins drift, and mise is already the entry point for every task.
- **`rust-version` in `[workspace.package]` equals the mise pin.** Bump both in one commit. Why: this is an application; we test one toolchain and carry no compatibility shims.
- **Native libraries come from `nx`, never from system `-devel` packages.** A crate that probes pkg-config gets a link-only `.pc` file in `dev/pkgconfig/`. Why: Fedora Atomic is immutable.

## 2. Workspace and Cargo.toml

The real manifest is the root `Cargo.toml`; read it rather than a copy here.

- **Virtual root manifest; crates live under `crates/` (`members = ["crates/*"]`).**
- **Shared config is centralised in the root manifest.** Versions go in `[workspace.dependencies]`, metadata in `[workspace.package]`, lints in `[workspace.lints]`. Every member opts in with `x.workspace = true` and `[lints] workspace = true`. Why: one edit bumps a dependency. Workspace lints are not inherited automatically.
- **Workspace dependencies use `default-features = false`; members list the features they need.**
  - Why: nobody pays for features they don't use.
  - If a build fails on a missing feature or item, enable that feature in the member's `Cargo.toml`.
- **Commit `Cargo.lock`.** Why: reproducible builds.
- **Pin with `=` only for a stated reason, in a comment.** Why: an unexplained pin is never removed.
- **Check weight before adding a crate** (`cargo tree -d`, `cargo build --timings`). Prefer crates already in `Cargo.lock` (e.g. `zeno` came in free via `swash`).
- **Crate boundaries:**
  - `triton-design` has zero runtime dependencies.
  - `triton-kit` stays free of D-Bus, tokio and niri IPC.
- **Git dependencies need a pinned `rev` and a comment saying why.**

## 3. Crates and modules

- **Default to modules. Add a crate only when it earns the boundary.** It earns it when:
  - a second consumer exists today, or
  - it is a separate binary or process, or
  - a heavy dependency set should stay out of fast-iteration builds, or
  - the compiler should forbid a dependency edge.

  Why: crates cost manifests and `pub` surface.
- **Layering is one-way:** `triton-design` → `triton-engine` → `triton-kit` → binaries. Never invert it.
- **Where new code goes:**
  - A missing *primitive* (a new paint feature, layout capability or animation tool) belongs in the engine.
  - A missing *styled component* belongs in the kit.
  - Neither needs special permission.
- **Keep module interfaces small.** A module's interface is a few items re-exported at its root; everything else is `pub(crate)` or private. Why: callers and tests depend only on the interface.
  - In the `triton` crate the root re-exports only what `main.rs` and the shell's own code use; anything else the integration tests reach for goes in `triton::testing`, so test-only surface is visible as such.
  - Its modules are grouped by area: `niri/`, `session/` (lock, locker, greeter), `theme/`, `surfaces/` (bar, panels, notifications, OSD), `settings/`, `shell/` and `util/`.
- **No `#[non_exhaustive]`.** Every crate here is built together, and a wildcard arm hides the variant someone forgot. Match exhaustively.
- **Don't add a trait with a single implementation just to mock it.** Introduce one when a real second implementation exists. An example today: services run on a fake backend unless `--real-services` is passed.

## 4. Naming

- **Crates are `triton-*` kebab-case; modules are `snake_case`.**
- **Types name the domain term, not the pattern** (`SurfaceSpec`, `Scheme`, `Animator`). Suffixes like `Manager`, `Handler` and `Service` need a reason.
- **Layer-shell namespaces are `triton-<role>`** (`triton-bar`, `triton-osd`). Why: niri `layer-rule`s match on them, so they are user-facing API.

## 5. Errors

- **Library crates use `thiserror` enums** where a caller can act on the difference.
- **Binaries use `anyhow` with `.context(..)`** at `main` and task roots.
- **No `unwrap()` outside tests** (`clippy::unwrap_used`, made an error by `-D warnings`). Use `expect("why this cannot fail")` for real invariants. Why: a panic in a daemon is a visible outage. `#[test]` code is exempt via `clippy.toml`.
- **A panic off the main thread ends the process** (`crates/triton/src/crash.rs`), so systemd or the shell restarts it whole instead of leaving it half-alive. Code that decodes what other programs made (images, SVGs) runs inside `crash::contained`, where a panic is a failed decode. Why: a dead worker thread used to leave a shell that drew but whose keys did nothing.

## 6. Logging

- **Use `tracing` everywhere, with `tracing-subscriber`'s `EnvFilter` installed once in each binary's `main`.** `RUST_LOG` overrides; mise sets `triton_engine=debug,info`.
- **Log at `debug`/`trace` in anything per-event or per-frame.** An idle shell logs nothing.

## 7. Testing

- **Behaviour tests cross a module's interface** (`crates/<x>/tests/*.rs`, or `#[cfg(test)]` next to a pure function). Why: they survive refactors.
- **UI is tested headlessly.** `HeadlessSession` covers layout, paint, animation and input with a virtual clock. `HeadlessRenderer` renders through the real shaders to pixels or PNG with no display. Assert on `frame().nodes` / `tree_json()` for structure and on pixels for rendering.
- **No sleeping in tests or code; time and randomness are arguments.** `ctx.now` and `HeadlessSession::advance`.
- **Never test against the real session.** D-Bus work uses a private bus; the nested dev session isolates everything (AGENTS.md).
- **UI changes are also verified by looking:** `mise run snap` / `mise run dev`.

## 8. Formatting and linting

- **`rustfmt.toml`:** stable options only (`use_field_init_shorthand`, `use_try_shorthand`).
- **Workspace clippy is the default `all` set**, made errors by `-D warnings`, plus `dbg_macro`, `todo` and `unwrap_used`. Why: `pedantic` made code worse to satisfy it.
- **`disallowed_methods`** (`clippy.toml`) bans `thread::sleep`, `Command::output` and `Command::status` to protect idle CPU and the event loop.
  - A legitimate use takes `#[expect(clippy::disallowed_methods, reason = "...")]`.
  - Shelling out (`gsettings`, `pactl`, `wpctl`) is fine off the hot path: spawn on a named thread or detached (see `theme_pipeline::apply_gsettings`).
- **`unsafe_code = "deny"` workspace-wide.**
  - Every module that needs `unsafe` has a scoped `#![allow(unsafe_code)]` with a reason, and every block has a `// SAFETY:` comment.
  - Today that is GL/EGL/Wayland FFI in `triton-engine` (`platform/`, `gpu/`, texture uploads in `text/`).
  - `triton-kit` and `triton` are `#![forbid(unsafe_code)]`.

## 9. Profiles

The repo builds dependencies at `opt-level = 2` even in dev (`[profile.dev.package."*"]`), so the shell is smooth while iterating. Don't add allocator swaps (jemalloc, mimalloc) or linker changes speculatively: measure RSS or link time first.

## 10. Concurrency

- **Never block the Wayland/calloop thread.** Blocking work (file I/O, image decode, subprocesses, sockets) goes on a named thread (`std::thread::Builder::name`) and reports back through the event channel.
- **No polling timers.** Wait on an event; timers are `AppCommand::ScheduleTimer` with a deadline (the engine's one `TimerScheduler` arms a single calloop timer). Why: idle CPU is a product goal.
- **Use bounded queues; coalesce latest-wins state at the sender.** Why: a growing queue is a memory leak.
- **Files we own are written atomically** (temp file in the same directory, then rename). Why: niri and our own watchers reload whatever they see.

## 11. Kit widgets

A kit widget is a function returning an `Element<M>`, in one of two shapes. Why: a caller can guess a widget's arguments without opening it.

- **A widget with more than a few settings takes a spec struct**, context first and the spec last: `button(theme, interaction, anim, Button { key, label, ..Default::default() })`. Context is always in the order `theme`, `interaction`, `anim`, `text_engine`, each only if the widget needs it.
- **A small widget is positional**: key, then its data, then the same context, then its callback: `switch(key, checked, disabled, theme, interaction, anim, on_toggle)`.
- **Callbacks:** a spec field is `Option<ClickHandler<M>>`; a positional callback is `impl Fn() -> M` when the widget is useless without it, `Option<ClickHandler<M>>` when it may be inert.
- **Every widget has its own key.** A spec's `Default` key is the kit's unkeyed sentinel, which fails a debug assertion when built, so two widgets never share hover, press and animation.
- **A field also takes its text state**, between the context and the spec: `text_input(theme, interaction, text_engine, state, TextInput { .. })`. `search_header` takes its filter chips after the spec, like children.

