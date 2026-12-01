//! Wallpaper targets and decodes, plus the theme outputs derived from them.

use crate::TimerTag;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use tracing::warn;
use triton_design::color::Variant;
use triton_engine::AppCommand;
use triton_services::xdg;

use super::{SurfaceId, TritonShell};
use crate::niri_config;
use crate::panel::PanelView;
use crate::state::{BackendMode, OutputKey, ShellEvent};
use crate::theme_pipeline;
use crate::themes;
use crate::wallpaper::{WallpaperImage, crossfade_duration};
use crate::wallpaper_library::{self, Choice, Folder};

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

    /// The picker opened: remember what to go back to and read the folders.
    pub(super) fn picker_opened(&mut self) {
        let before = self.choice();
        let scheme = self.state.theme.scheme;
        self.before_preview = Some(scheme);
        let Some(mut panel) = self.state.panel.take() else {
            return;
        };
        if let PanelView::Wallpapers(view) = &mut panel.view {
            view.before = before;
            view.reveal(&self.state);
        }
        self.state.panel = Some(panel);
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
        if let Some(mut panel) = self.state.panel.take() {
            if let PanelView::Wallpapers(view) = &mut panel.view
                && (moved || view.tried.is_none())
            {
                view.reveal(&self.state);
            }
            self.state.panel = Some(panel);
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
        if let Some(file) = self.wallpaper_file.clone() {
            let path = path.clone();
            // `fsync` can stall; never on the UI thread.
            let events = self.event_sender.clone();
            let spawned = thread::Builder::new()
                .name("triton-wallpaper-choice".to_owned())
                .spawn(move || {
                    if !wallpaper_library::save_choice(&file, &path)
                        && let Some(events) = events
                    {
                        let _ =
                            events.send(ShellEvent::NotSaved("Could not remember the wallpaper"));
                    }
                });
            if let Err(err) = spawned {
                warn!(%err, "cannot remember the wallpaper");
            }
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
        self.wallpaper_file = Some(file);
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
            delay: crossfade_duration(self.state.reduce_motion),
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
            if let Err(err) = crate::wallpaper::spawn_decode(path.clone(), sender.clone()) {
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
        let Some(cfg) = &self.theme_sync else {
            return;
        };
        if let Err(err) = theme_pipeline::sync_config_files(
            &cfg.config_root,
            &self.state.theme.scheme,
            self.state.theme.variant,
        ) {
            warn!(
                dir = %cfg.config_root.display(),
                error = %err,
                "failed to sync GTK/niri theme files"
            );
            self.unsaid.push("Could not give apps the new colours");
        }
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
            themes::set_gsettings("gtk-theme", theme.to_owned());
        }
        if cfg.apply_gsettings
            && let Err(err) =
                theme_pipeline::apply_gsettings(self.state.theme.variant, self.state.backend)
        {
            warn!(error = %err, "failed to apply gsettings color-scheme");
        }
    }

    /// Regenerate `<config_root>/niri/triton/layer-rules.kdl` when bar mode
    /// or theme variant changes. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_layer_rules(&mut self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(cfg) = &self.theme_sync else {
            return;
        };
        let niri_dir = cfg.config_root.join("niri");
        if let Err(err) =
            niri_config::write_layer_rules(&niri_dir, self.state.theme.variant, self.state.bar_mode)
        {
            warn!(
                dir = %niri_dir.display(),
                error = %err,
                "failed to sync niri layer-rules.kdl"
            );
            self.unsaid.push("Could not update niri's layer rules");
        }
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
        let new = dir.join(".wallpaper");
        let done = std::fs::copy(&path, &new)
            .and_then(|_| std::fs::set_permissions(&new, PermissionsExt::from_mode(0o644)))
            .and_then(|()| std::fs::rename(&new, dir.join("wallpaper")));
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
