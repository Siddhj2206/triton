//! Wallpaper targets and decodes, plus the theme outputs derived from them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

use tracing::warn;
use triton_design::color::Variant;
use triton_engine::AppCommand;
use triton_services::xdg;

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::owned;
use crate::niri::owned::OWNED_DIR;
use crate::state::{BackendMode, OutputKey, ShellEvent};
use crate::surfaces::panel::PanelView;
use crate::theme::wallpaper::{CROSSFADE_DURATION, WallpaperImage};
use crate::theme::wallpaper_library::{self, Choice, Folder};
use crate::theme::{backdrop, pipeline};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Update the wallpaper target globally or per output and kick off any
    /// needed off-thread decode.
    pub(super) fn set_wallpaper(
        &mut self,
        path: PathBuf,
        output: Option<String>,
        now: Instant,
    ) -> Commands {
        if let Some(output_name) = output {
            self.state.wallpaper.per_output.insert(output_name, path);
        } else {
            // A new global default retargets every output without an explicit
            // per-output override.
            self.state.wallpaper.default_path = Some(path);
        }
        self.refresh_wallpaper_targets(now);
        let mut cmds = vec![AppCommand::RedrawAll];
        if self.wallpapers.has_active_fades() {
            cmds.push(self.settle_timer());
        }
        cmds
    }

    fn choice(&self) -> Choice {
        Choice {
            per_output: self.state.wallpaper.per_output.clone(),
            default_path: self.state.wallpaper.default_path.clone(),
        }
    }

    /// The picker opened: remember the colours to go back to and read the
    /// folders. The view took what it shows from the state as it opened.
    pub(super) fn picker_opened(&mut self) {
        self.before_preview = Some(self.state.theme.scheme);
        self.browse_wallpapers(None);
    }

    /// List `folder` for the picker, or the one it opens in. Off the UI
    /// thread: a large folder takes a while.
    pub(super) fn browse_wallpapers(&self, folder: Option<PathBuf>) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(sender) = self.runtime.event_sender.clone() else {
            return;
        };
        let in_use = self.choice().on(self.state.target_output_name()).cloned();
        let spawned = thread::Builder::new()
            .name("triton-wallpapers".to_owned())
            .spawn(move || {
                let folder = folder.or_else(|| {
                    let (home, config) = xdg::home().zip(xdg::config_home())?;
                    let pictures = wallpaper_library::pictures_dir(&home, &config);
                    Some(wallpaper_library::start_dir(in_use.as_deref(), &pictures))
                });
                if let Some(folder) = folder {
                    let listed = wallpaper_library::list(&folder);
                    let _ = sender.send(ShellEvent::WallpapersScanned(listed));
                }
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to spawn the wallpaper scan");
        }
    }

    pub(super) fn wallpapers_scanned(&mut self, listed: Folder) -> Commands {
        let moved = listed.path != self.state.wallpapers.path;
        self.state.wallpapers = listed;
        let target = self.state.target_output_name().map(str::to_owned);
        let state = &mut self.state;
        if let Some(crate::surfaces::panel::Panel {
            view: PanelView::Wallpapers(view),
            ..
        }) = &mut state.panel
            && (moved || view.tried.is_none())
        {
            view.reveal(&state.wallpapers, target.as_deref());
        }
        self.refresh_pictures();
        let mut cmds: Vec<_> = self.centre_wallpaper().into_iter().collect();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// Show `path` everywhere, without telling the rest of the desktop.
    pub(super) fn preview_wallpaper(&mut self, path: PathBuf, now: Instant) -> Commands {
        self.state.wallpaper.per_output.clear();
        self.set_wallpaper(path, None, now)
    }

    pub(super) fn commit_wallpaper(&mut self, path: PathBuf, now: Instant) -> Commands {
        self.before_preview = None;
        if let Some(file) = self.files.wallpaper.clone() {
            let path = path.clone();
            let to = file.clone();
            let work = move || {
                wallpaper_library::save_choice(&to, &path)
                    .then_some(())
                    .ok_or_else(|| "not written".to_owned())
            };
            self.write(
                Target::Other,
                file,
                "Could not remember the wallpaper",
                work,
            );
        }
        self.state.wallpaper.per_output.clear();
        let cmds = self.set_wallpaper(path, None, now);
        self.sync_external_theme();
        cmds
    }

    pub(super) fn restore_wallpaper(&mut self, choice: Choice, now: Instant) -> Commands {
        // With nothing set before, there is no image to take colours from.
        if let Some(scheme) = self.before_preview.take() {
            self.state.theme.scheme = scheme;
        }
        self.state.wallpaper.per_output = choice.per_output;
        self.state.wallpaper.default_path = choice.default_path;
        // An output with nothing to go back to lets go of the previewed one.
        let unset: Vec<OutputKey> = self
            .state
            .outputs
            .iter()
            .filter(|o| self.state.wallpaper.path_for(&o.name).is_none())
            .filter_map(|o| self.registry.name_to_key.get(&o.name).copied())
            .collect();
        self.wallpapers.retain_outputs(|key| !unset.contains(key));
        self.refresh_wallpaper_targets(now);
        self.refresh_active_wallpaper();
        vec![AppCommand::RedrawAll]
    }

    /// Keep the chosen wallpaper in `file`, and start with what it holds.
    ///
    /// Restores the cached accent seed and QOI backdrop (falling back to a
    /// single synchronous decode if the cache is missing/stale) so frame 1,
    /// `colors.kdl`, and GTK CSS never flash the default theme or a blank screen.
    pub fn set_wallpaper_file(&mut self, file: PathBuf) {
        let dir = file.parent();
        if let Some(dir) = dir {
            self.state.wallpaper.cached_seed = backdrop::kept_seed(dir);
        }
        if let Some(path) = wallpaper_library::load_choice(&file) {
            self.state.wallpaper.default_path = Some(path.clone());
            let loaded = dir
                .and_then(|d| backdrop::kept_wallpaper(d, Some(&path)))
                .or_else(|| {
                    WallpaperImage::decode(&path, crate::theme::wallpaper::COVER_4K)
                        .ok()
                        .map(|image| backdrop::KeptWallpaper {
                            image,
                            cover: crate::theme::wallpaper::COVER_4K,
                        })
                });
            if let Some(kept) = loaded {
                let image = Arc::new(kept.image);
                self.state.wallpaper.mean_luminance = image.mean_luminance;
                self.state.wallpaper.cached_seed = Some(image.seed);
                self.wallpapers
                    .seed_cached(image, kept.cover, Instant::now());
                self.state.wallpaper.active_image = self.wallpapers.image_for_path(&path);
            }
        }
        self.state.theme.scheme = self.scheme_for(self.state.theme.variant);
        self.files.wallpaper = Some(file);
    }

    /// A decoded wallpaper landed from the worker thread: queue its GPU upload
    /// (fades begin in `sync_images`) and arm the settle timer when an output
    /// is transitioning to it.
    pub(super) fn wallpaper_ready(&mut self, image: Arc<WallpaperImage>, now: Instant) -> Commands {
        let will_fade = self.wallpapers.will_transition_to(&image.path);
        let cache_decoded = !self.previewing_wallpaper()
            && self.state.wallpaper.default_path.as_deref() == Some(image.path.as_path())
            && !self.state.outputs.is_empty();
        let decoded_for_cache = cache_decoded.then(|| Arc::clone(&image));
        self.wallpapers.on_decoded(image, now);
        self.refresh_active_wallpaper();
        if let Some(decoded) = decoded_for_cache {
            let dirs = self.screen_dirs();
            if !dirs.is_empty() {
                keep_decoded_picture_soon(decoded, self.wallpapers.cover(), dirs);
            }
        }
        let mut cmds = vec![AppCommand::RedrawAll];
        if will_fade || self.wallpapers.has_active_fades() {
            cmds.push(self.settle_timer());
        }
        cmds
    }

    fn settle_timer(&self) -> AppCommand<SurfaceId, TimerTag> {
        AppCommand::ScheduleTimer {
            tag: TimerTag::WallpaperSettle,
            delay: CROSSFADE_DURATION,
        }
    }

    /// Release outgoing textures whose crossfade completed; re-arm if a later
    /// fade is still running.
    pub(super) fn settle_wallpapers(&mut self, now: Instant) -> Commands {
        let mut cmds = vec![AppCommand::RedrawAll];
        if let Some(delay) = self.wallpapers.settle(now) {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::WallpaperSettle,
                delay,
            });
        }
        self.refresh_active_wallpaper();
        cmds
    }

    /// Point every connected output at its effective wallpaper path
    /// (per-output override, else `default_path`) and queue off-thread decodes
    /// for any path with no decoded pixels yet, sized per path to the largest
    /// output showing it.
    pub(super) fn refresh_wallpaper_targets(&mut self, now: Instant) {
        let mut targets: Vec<(OutputKey, PathBuf)> = Vec::new();
        let mut path_covers: std::collections::HashMap<PathBuf, (u32, u32)> =
            std::collections::HashMap::new();
        let mut max_cover = (0u32, 0u32);
        for o in &self.state.outputs {
            let px = o.physical_size.or_else(|| {
                o.logical_size.map(|(w, h)| {
                    let scale = u32::try_from(o.scale_factor.max(1)).unwrap_or(1);
                    (w * scale, h * scale)
                })
            });
            if let Some((ow, oh)) = px {
                max_cover = (max_cover.0.max(ow), max_cover.1.max(oh));
            }
            let Some(&key) = self.registry.name_to_key.get(&o.name) else {
                continue;
            };
            let Some(path) = self.state.wallpaper.path_for(&o.name).cloned() else {
                continue;
            };
            if let Some((ow, oh)) = px {
                path_covers
                    .entry(path.clone())
                    .and_modify(|(w, h)| {
                        *w = (*w).max(ow);
                        *h = (*h).max(oh);
                    })
                    .or_insert((ow, oh));
            }
            targets.push((key, path));
        }
        self.wallpapers.set_cover(max_cover);
        for (key, path) in targets {
            self.wallpapers.request(key, &path, now);
        }
        self.spawn_needed_decodes(&path_covers);
        // A new wallpaper, or new screens to cover.
        self.keep_for_screens();
    }

    /// Queue desired undecoded wallpapers onto the single latest-wins decode
    /// worker. Without an event sender (headless tests inject `WallpaperReady`
    /// directly) this is a no-op.
    fn spawn_needed_decodes(
        &mut self,
        path_covers: &std::collections::HashMap<PathBuf, (u32, u32)>,
    ) {
        let Some(sender) = self.runtime.event_sender.clone() else {
            return;
        };
        self.wallpapers.prune_pending_decodes();
        let jobs = self.wallpapers.undecoded_desires_with_covers(path_covers);
        for (path, cover) in &jobs {
            self.wallpapers.mark_decoding_with(path, *cover);
        }
        if let Err(err) = self.wallpaper_decoder.schedule(jobs.clone(), &sender) {
            warn!(error = %err, "failed to schedule wallpaper decode");
            for (path, _) in jobs {
                self.wallpapers.on_decode_failed(&path);
            }
        }
    }

    /// Refresh `mean_luminance` / `active_image` in shell state from the
    /// decoded image committed to the focused output — the freshest desired
    /// image once its decode landed, otherwise whatever is still displayed.
    ///
    /// When the active image changes, re-extracts the Material 3 scheme
    /// in-process for the current variant and syncs external desktop theme
    /// outputs if [`BackendMode::RealServices`] is active.
    pub(super) fn refresh_active_wallpaper(&mut self) {
        let target_key = self
            .state
            .target_output_name()
            .and_then(|name| self.registry.name_to_key.get(name).copied());
        let desired_image = target_key
            .and_then(|key| self.wallpapers.desired_path(key))
            .and_then(|path| self.wallpapers.image_for_path(&path));
        let image = desired_image
            .or_else(|| target_key.and_then(|key| self.wallpapers.displayed_image(key)));

        let image_changed = match (&self.state.wallpaper.active_image, &image) {
            (Some(prev), Some(next)) => !Arc::ptr_eq(prev, next),
            (None, None) => false,
            _ => true,
        };

        self.state.wallpaper.mean_luminance = image.as_ref().map_or(0.0, |img| img.mean_luminance);
        if let Some(img) = &image {
            self.state.wallpaper.cached_seed = Some(img.seed);
        }
        self.state.wallpaper.active_image = image;

        if image_changed && self.state.wallpaper.active_image.is_some() {
            let next_scheme = self.scheme_for(self.state.theme.variant);
            if next_scheme != self.state.theme.scheme {
                self.state.theme.scheme = next_scheme;
                self.sync_external_theme();
            } else {
                self.keep_for_screens();
            }
        }
    }

    fn previewing_wallpaper(&self) -> bool {
        self.state.panel.as_ref().is_some_and(|p| {
            p.is_open() && matches!(&p.view, PanelView::Wallpapers(v) if v.tried.is_some())
        })
    }

    /// Where the lock and login screens look for the wallpaper and colours:
    /// beside the remembered wallpaper, and the login screen's own folder,
    /// which `dist/greetd/enable.sh` makes, on the real session.
    fn screen_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = (self.files.wallpaper.as_deref())
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .into_iter()
            .collect();
        let real = self.state.backend == BackendMode::RealServices
            && self
                .theme_sync
                .as_ref()
                .is_some_and(|cfg| cfg.apply_gsettings);
        if real && Path::new(backdrop::GREETER_DIR).is_dir() {
            dirs.push(PathBuf::from(backdrop::GREETER_DIR));
        }
        dirs
    }

    /// Keep what the lock and login screens need to open looking like the
    /// shell: its colours, and the wallpaper decoded to the screens' size.
    pub(super) fn keep_for_screens(&mut self) {
        let dirs = self.screen_dirs();
        let Some(first) = dirs.first().cloned() else {
            return;
        };
        if self.previewing_wallpaper() {
            return;
        }
        if let Some(seed) = self.accent_seed() {
            let to = dirs.clone();
            let work = move || backdrop::keep_accent(seed, &to);
            let failed = "Could not keep the colours for the lock screen";
            self.write(Target::Other, first.join(backdrop::ACCENT), failed, work);
        }
        // Keep the decoded backdrop in sync for lock and greeter. Before
        // outputs connect, copy/sync using the cover we already loaded (or
        // wait for outputs if none is cached yet).
        if let Some(path) = self.state.wallpaper.default_path.clone()
            && (!self.state.outputs.is_empty() || self.state.wallpaper.active_image.is_some())
        {
            keep_picture_soon(path, self.wallpapers.cover(), dirs);
        }
    }

    /// Write GTK3/4 `gtk.css`, `triton/colors.kdl`, and (if enabled) invoke
    /// `gsettings`. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_external_theme(&mut self) {
        // A wallpaper only being tried on does not reach other programs.
        if self.previewing_wallpaper() {
            return;
        }
        self.keep_for_screens();
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(cfg) = self.theme_sync.clone() else {
            return;
        };
        let root = cfg.config_root.clone();
        let scheme = self.state.theme.scheme;
        let variant = self.state.theme.variant;
        let bar_mode = self.state.prefs.bar_mode;
        let work = move || {
            pipeline::sync_config_files_for_bar(&root, &scheme, variant, bar_mode)
                .map(drop)
                .map_err(|err| err.to_string())
        };
        // One job for the lot: only the latest colours matter.
        let key = cfg
            .config_root
            .join("niri")
            .join(OWNED_DIR)
            .join("theme.kdl");
        self.write(
            Target::Other,
            key,
            "Could not give apps the new colors",
            work,
        );
        // GTK 3 only reads the shell's colours through adw-gtk3.
        if cfg.apply_gsettings && Path::new("/usr/share/themes/adw-gtk3").is_dir() {
            let theme = match self.state.theme.variant {
                Variant::Dark => "adw-gtk3-dark",
                Variant::Light => "adw-gtk3",
            };
            self.desktop_setting(crate::accessibility::INTERFACE, "gtk-theme", theme);
        }
        if cfg.apply_gsettings {
            let scheme = pipeline::color_scheme(self.state.theme.variant);
            self.desktop_setting(crate::accessibility::INTERFACE, "color-scheme", scheme);
            let accent = pipeline::accent_color_name(self.state.theme.scheme.primary);
            self.desktop_setting(crate::accessibility::INTERFACE, "accent-color", accent);
        }
    }

    /// Regenerate `<config_root>/niri/triton/theme.kdl` when bar mode
    /// or theme variant changes. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_layer_rules(&mut self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let scheme = self.state.theme.scheme;
        let (variant, bar_mode) = (self.state.theme.variant, self.state.prefs.bar_mode);
        let write =
            move |dir: PathBuf| owned::write_theme(&dir, &scheme, variant, bar_mode).map(drop);
        let failed = "Could not update niri's theme";
        self.write_niri(Target::Other, "theme.kdl", failed, write);
    }
}

static LATEST_KEEP: AtomicU64 = AtomicU64::new(0);

/// Keep an already-decoded wallpaper for the lock and login screens on a
/// thread of its own (QOI encode only, no re-decode). Only the latest wish is
/// written.
fn keep_decoded_picture_soon(decoded: Arc<WallpaperImage>, cover: (u32, u32), dirs: Vec<PathBuf>) {
    let mine = LATEST_KEEP.fetch_add(1, Ordering::Relaxed) + 1;
    let keep = move || {
        let wanted = || LATEST_KEEP.load(Ordering::Relaxed) == mine;
        if let Err(err) =
            backdrop::keep_decoded_picture(&decoded.path, cover, &decoded, &dirs, &wanted)
        {
            warn!(%err, "the lock screen keeps its old picture");
        }
    };
    if let Err(err) = thread::Builder::new()
        .name("triton-keep-backdrop".to_owned())
        .spawn(keep)
    {
        warn!(%err, "the lock screen keeps its old picture");
    }
}

/// Keep `wallpaper` for the lock and login screens on a thread of its own:
/// it decodes, which must hold up neither the shell nor its other writes.
/// Only the latest wish is written.
fn keep_picture_soon(wallpaper: PathBuf, cover: (u32, u32), dirs: Vec<PathBuf>) {
    let mine = LATEST_KEEP.fetch_add(1, Ordering::Relaxed) + 1;
    let keep = move || {
        let wanted = || LATEST_KEEP.load(Ordering::Relaxed) == mine;
        if let Err(err) = backdrop::keep_picture(&wallpaper, cover, &dirs, &wanted) {
            warn!(%err, "the lock screen keeps its old picture");
        }
    };
    if let Err(err) = thread::Builder::new()
        .name("triton-keep-backdrop".to_owned())
        .spawn(keep)
    {
        warn!(%err, "the lock screen keeps its old picture");
    }
}
