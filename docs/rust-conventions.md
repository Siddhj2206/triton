# Rust conventions

Rules for code in this repo, each with a one-line **why**. They describe the repo as it is. Things we plan but have not built are listed at the end under "Planned" and are not rules yet. Target: a long-running desktop process where resident memory and idle CPU matter, on Rust 1.100 and edition 2024.

**The gate is `mise run check`**, defined in `mise.toml`:

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -D warnings`
- `cargo test --workspace --all-targets`
- `cargo test --workspace --doc`

Doctests are load-bearing: `docs/engine-guide.md` is compiled as one. `mise.toml` is the source of truth; if a convention needs a different command, change the task in the same commit.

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
- **`#[non_exhaustive]` goes on event, command and error enums that cross a crate boundary.** Why: adding a variant must not silently break downstream matches.
- **Don't add a trait with a single implementation just to mock it.** Introduce one when a real second implementation exists. An example today: services run on a fake backend unless `--real-services` is passed.

## 4. Naming

- **Crates are `triton-*` kebab-case; modules are `snake_case`.**
- **Types name the domain term, not the pattern** (`SurfaceSpec`, `Scheme`, `Animator`). Suffixes like `Manager`, `Handler` and `Service` need a reason.
- **Layer-shell namespaces are `triton-<role>`** (`triton-bar`, `triton-osd`). Why: niri `layer-rule`s match on them, so they are user-facing API.

## 5. Errors

- **Library crates use `thiserror` enums** where a caller can act on the difference.
- **Binaries use `anyhow` with `.context(..)`** at `main` and task roots.
- **No `unwrap()` outside tests** (`clippy::unwrap_used`, made an error by `-D warnings`). Use `expect("why this cannot fail")` for real invariants. Why: a panic in a daemon is a visible outage. `#[test]` code is exempt via `clippy.toml`.

## 6. Logging

- **Use `tracing` everywhere, with `tracing-subscriber`'s `EnvFilter` installed once in each binary's `main`.** `RUST_LOG` overrides; mise sets `triton_engine=debug,info`.
- **Log at `debug`/`trace` in anything per-event or per-frame.** An idle shell logs nothing.

## 7. Testing

- **Behaviour tests cross a module's interface** (`crates/<x>/tests/*.rs`, or `#[cfg(test)]` next to a pure function). Why: they survive refactors.
- **UI is tested headlessly.** `HeadlessSession` covers layout, paint, animation and input with a virtual clock. `HeadlessRenderer` renders through the real shaders to pixels or PNG with no display. Assert on `frame().nodes` / `tree_json()` for structure and on pixels for rendering.
- **No sleeping in tests or code; time and randomness are arguments.** `ctx.now` and `HeadlessSession::advance`.
- **Never test against the real session.** D-Bus work uses a private bus; the nested dev session isolates everything (AGENTS.md).
- **UI changes are also verified by looking:** `mise run snap` / `dev` / `dev:showcase`.

## 8. Formatting and linting

- **`rustfmt.toml`:** stable options only (`use_field_init_shorthand`, `use_try_shorthand`).
- **Workspace clippy:**
  - `all` + `pedantic` as warnings, made errors by `-D warnings`.
  - The pedantic lints that fight UI and pixel math are allowed centrally in `Cargo.toml`.
  - Restriction lints we want: `dbg_macro`, `todo`, `unwrap_used`.
- **Quiet a pedantic lint locally when needed.** If one fires on code that is clear as written, use `#[allow(clippy::<lint>, reason = "...")]` on the item; don't restructure code just to satisfy it. If the same lint keeps firing across the codebase for no benefit, propose allowing it in `Cargo.toml`.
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
- **No polling timers.** Wait on an event; timers go through `TimerScheduler` with a deadline. Why: idle CPU is a product goal.
- **Use bounded queues; coalesce latest-wins state at the sender.** Why: a growing queue is a memory leak.
- **Files we own are written atomically** (temp file in the same directory, then rename). Why: niri and our own watchers reload whatever they see.

## Planned (not rules yet)

Adopt these when the code that needs them lands, and update this file in the same change.

- A tokio `current_thread` runtime for D-Bus services (zbus), with `clippy::await_holding_lock` and `large_futures` enabled at that point.
- `cargo deny` (licences: MIT-compatible, no GPL/AGPL; no openssl) and `cargo machete` as mise tasks.
- `insta` snapshots if structured-data tests (rendered KDL, surface plans) outgrow plain assertions.
- `kdl` (v2 document model) for reading users' hand-written niri config read-only (ADR-0004 provenance).
- Release profile tuning (`lto`, `codegen-units = 1`, `panic = "unwind"` so one crashing service doesn't take the shell down). Measure binary size and RSS when it's added.
- A `triton-settings` binary, if Settings ever needs to outlive the shell. The lock and login screens are subcommands of `triton`.
