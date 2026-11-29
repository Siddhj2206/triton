//! Wallpaper targets and decodes, plus the theme outputs derived from them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;

use super::{SurfaceId, TIMER_WALLPAPER_SETTLE, TritonShell};
use crate::niri_config;
use crate::state::{BackendMode, OutputKey};
use crate::theme_pipeline;
use crate::wallpaper::{WallpaperImage, crossfade_duration};

type Commands = Vec<AppCommand<SurfaceId>>;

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

    fn settle_timer(&self) -> AppCommand<SurfaceId> {
        AppCommand::ScheduleTimer {
            tag: TIMER_WALLPAPER_SETTLE,
            delay: crossfade_duration(self.state.reduce_motion),
        }
    }

    /// Release outgoing textures whose crossfade completed; re-arm if a later
    /// fade is still running.
    pub(super) fn settle_wallpapers(&mut self, now: Instant) -> Commands {
        let mut cmds = vec![AppCommand::RedrawAll];
        if let Some(delay) = self.wallpapers.settle(now) {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TIMER_WALLPAPER_SETTLE,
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

        if image_changed && let Some(active) = &self.state.wallpaper.active_image {
            let next_scheme =
                theme_pipeline::extract_scheme(&active.data, self.state.theme.variant);
            if next_scheme != self.state.theme.scheme {
                self.state.theme.scheme = next_scheme;
                self.sync_external_theme();
            }
        }
    }

    /// Write GTK3/4 `gtk.css`, `triton/colors.kdl`, and (if enabled) invoke
    /// `gsettings`. Strictly gated behind [`BackendMode::RealServices`].
    pub(super) fn sync_external_theme(&self) {
        if self.state.backend != BackendMode::RealServices {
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
    pub(super) fn sync_layer_rules(&self) {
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
        }
    }
}
