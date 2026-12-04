//! Wallpaper targets and decodes, plus the theme outputs derived from them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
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
use crate::theme::pipeline;
use crate::theme::wallpaper::{CROSSFADE_DURATION, WallpaperImage};
use crate::theme::wallpaper_library::{self, Choice, Folder};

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
        let Some(sender) = self.event_sender.clone() else {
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
            .filter_map(|o| self.name_to_key.get(&o.name).copied())
            .collect();
        self.wallpapers.retain_outputs(|key| !unset.contains(key));
        self.refresh_wallpaper_targets(now);
        self.refresh_active_wallpaper();
        vec![AppCommand::RedrawAll]
    }

    /// Keep the chosen wallpaper in `file`, and start with what it holds.
    pub fn set_wallpaper_file(&mut self, file: PathBuf) {
        if let Some(path) = wallpaper_library::load_choice(&file) {
            self.state.wallpaper.default_path = Some(path);
        }
        self.files.wallpaper = Some(file);
    }

    /// A decoded wallpaper landed from the worker thread: queue its GPU upload
    /// (fades begin in `sync_images`) and arm the settle timer when an output
    /// is transitioning to it.
    pub(super) fn wallpaper_ready(&mut self, image: Arc<WallpaperImage>, now: Instant) -> Commands {
        let will_fade = self.wallpapers.will_transition_to(&image.path);
        self.wallpapers.on_decoded(image, now);
        self.refresh_active_wallpaper();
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
    /// (per-output override, else `default_path`) and spawn off-thread decodes
    /// for any path with no decoded pixels yet.
    pub(super) fn refresh_wallpaper_targets(&mut self, now: Instant) {
        let targets: Vec<(OutputKey, PathBuf)> = self
            .state
            .outputs
            .iter()
            .filter_map(|o| {
                let key = *self.name_to_key.get(&o.name)?;
                let path = self.state.wallpaper.path_for(&o.name)?.clone();
                Some((key, path))
            })
            .collect();
        // The largest output, in pixels: a wallpaper is decoded no larger.
        let cover = (self.state.outputs.iter())
            .filter_map(|o| {
                let (w, h) = o.logical_size?;
                let scale = u32::try_from(o.scale_factor.max(1)).unwrap_or(1);
                Some((w * scale, h * scale))
            })
            .fold((0, 0), |(w, h), (ow, oh)| (w.max(ow), h.max(oh)));
        self.wallpapers.set_cover(cover);
        for (key, path) in targets {
            self.wallpapers.request(key, &path, now);
        }
        self.spawn_needed_decodes();
    }

    /// Spawn a `triton-wallpaper` decode worker for every desired path with no
    /// cached pixels and no decode already in flight. Without an event sender
    /// (headless tests inject `WallpaperReady` directly) this is a no-op.
    fn spawn_needed_decodes(&mut self) {
        let Some(sender) = self.event_sender.clone() else {
            return;
        };
        for path in self.wallpapers.undecoded_desires() {
            self.wallpapers.mark_decoding(&path);
            let cover = self.wallpapers.cover();
            let spawned =
                crate::theme::wallpaper::spawn_decode(path.clone(), cover, sender.clone());
            if let Err(err) = spawned {
                warn!(path = %path.display(), error = %err, "failed to spawn wallpaper decode");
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
            .and_then(|name| self.name_to_key.get(name).copied());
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
        self.state.wallpaper.active_image = image;

        if image_changed && self.state.wallpaper.active_image.is_some() {
            let next_scheme = self.scheme_for(self.state.theme.variant);
            if next_scheme != self.state.theme.scheme {
                self.state.theme.scheme = next_scheme;
                self.sync_external_theme();
            }
        }
    }

    /// Write GTK3/4 `gtk.css`, `triton/colors.kdl`, and (if enabled) invoke
    /// `gsettings`. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_external_theme(&mut self) {
        // A wallpaper only being tried on does not reach other programs.
        let previewing = self.state.panel.as_ref().is_some_and(|p| {
            p.is_open() && matches!(&p.view, PanelView::Wallpapers(v) if v.tried.is_some())
        });
        if self.state.backend != BackendMode::RealServices || previewing {
            return;
        }
        let Some(cfg) = self.theme_sync.clone() else {
            return;
        };
        let root = cfg.config_root.clone();
        let scheme = self.state.theme.scheme;
        let variant = self.state.theme.variant;
        let work = move || {
            pipeline::sync_config_files(&root, &scheme, variant)
                .map(drop)
                .map_err(|err| err.to_string())
        };
        // One job for the lot: only the latest colours matter.
        let key = cfg
            .config_root
            .join("niri")
            .join(OWNED_DIR)
            .join("colors.kdl");
        self.write(
            Target::Other,
            key,
            "Could not give apps the new colors",
            work,
        );
        if cfg.apply_gsettings
            && let Some(path) = self.state.wallpaper.default_path.clone()
        {
            share_with_greeter(path);
        }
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
        }
    }

    /// Regenerate `<config_root>/niri/triton/layer-rules.kdl` when bar mode
    /// or theme variant changes. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_layer_rules(&mut self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let (variant, bar_mode) = (self.state.theme.variant, self.state.prefs.bar_mode);
        let write = move |dir: PathBuf| owned::write_layer_rules(&dir, variant, bar_mode).map(drop);
        let failed = "Could not update niri's layer rules";
        self.write_niri(Target::Other, "layer-rules.kdl", failed, write);
    }
}

/// The login screen runs as its own user and cannot read pictures in a home
/// directory, so it gets a copy, where `dist/greetd/enable.sh` made room.
fn share_with_greeter(path: PathBuf) {
    let dir = Path::new("/var/lib/triton-greeter");
    if !dir.is_dir() {
        return;
    }
    let copy = move || {
        use std::os::unix::fs::PermissionsExt;
        // The copy is newer than the picture it was made from: already shared.
        let shared = dir.join("wallpaper");
        let same = |from: std::fs::Metadata, to: std::fs::Metadata| {
            from.len() == to.len() && from.modified().ok() <= to.modified().ok()
        };
        if let (Ok(from), Ok(to)) = (std::fs::metadata(&path), std::fs::metadata(&shared))
            && same(from, to)
        {
            return;
        }
        let new = dir.join(".wallpaper");
        let done = std::fs::copy(&path, &new)
            .and_then(|_| std::fs::set_permissions(&new, PermissionsExt::from_mode(0o644)))
            .and_then(|()| std::fs::rename(&new, &shared));
        if let Err(err) = done {
            warn!(%err, "the login screen keeps its old picture");
        }
    };
    if let Err(err) = std::thread::Builder::new()
        .name("triton-greeter-picture".to_owned())
        .spawn(copy)
    {
        warn!(%err, "the login screen keeps its old picture");
    }
}
