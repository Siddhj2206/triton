//! Drawing a surface: view, layout and paint, the regions, buffer-age
//! damage, the swap and frame pacing.

use super::*;

impl<A: ShellApp> Runtime<A> {
    pub(super) fn present(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        self.text.begin_frame();
        // Let the app stage image inserts/updates/removals before view + paint.
        self.sync_app_images();

        let (logical, scale, sizing, is_layer) = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.needs_redraw = false;
            (
                host.logical,
                host.scale,
                host.spec.sizing,
                host.role.layer().is_some(),
            )
        };

        // 1. Build the declarative element tree safely.
        let element = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.animator.begin_frame(now, self.reduce_motion);
            let mut ctx = ViewContext {
                now,
                logical_size: logical,
                scale,
                interaction: &host.interaction,
                text: &mut self.text,
                anim: &mut host.animator,
                images: &self.images,
            };
            let el = self.app.view(id, &mut ctx);
            host.animator.end_frame();
            el
        };

        // 2. Determine available layout constraints. Windows and lock
        //    surfaces are compositor-sized.
        let current = (logical.0 as f32, logical.1 as f32);
        let avail = if is_layer {
            sizing.avail(current)
        } else {
            (Some(current.0), Some(current.1))
        };

        // 3. Layout & paint into DrawList (retained layout tree per surface).
        let built = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            let built = host.layout.layout_and_paint(
                element,
                avail,
                scale,
                &host.interaction,
                &mut host.animator,
                &mut self.text,
                &self.images,
                &mut self.draw_list,
            );
            built.commit_scroll(&mut host.interaction);
            // Glyphs left out for a full atlas are drawn by the next frame.
            if self.text.wants_another_frame() {
                host.needs_redraw = true;
            }
            built
        };

        // 4. Dynamic FitContent resize: if content grew or shrank (e.g. a spring-
        //    morphing workspace island), update layer size + EGL buffer + viewport
        //    *before* swapping so there is NEVER clipping!
        if let SurfaceSize::FitContent { .. } = sizing
            && is_layer
        {
            let want_w = built.content_size.0.ceil().max(1.0) as u32;
            let want_h = built.content_size.1.ceil().max(1.0) as u32;
            if (want_w != logical.0 || want_h != logical.1)
                && let Some(host) = self.hosts.get_mut(&id)
                && let Some(layer) = host.role.layer()
            {
                host.logical = (want_w, want_h);
                layer.set_size(want_w, want_h);
                host.damage.mark_full();
                rebuffer_host(host);
            }
        }

        // 5. Update shaped compositor blur and input regions when changed.
        let Some((bw, bh, egl_surface, regions_changed)) = self.sync_surface_regions(id, built)
        else {
            return;
        };

        if self.keyboard_surface == Some(id) {
            self.sync_text_input();
        }

        // 5b. Diff against the frame on screen. Nothing visible changed and
        //    no full repaint owed: leave EGL alone (no make-current, no
        //    render, no swap), so an idle surface stays idle whatever its
        //    buffer age.
        let atlas_reuse_gen = self.text.atlas_reuse_gen();
        let (current_dirty, front_damage) = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            if host.last_atlas_reuse_gen != atlas_reuse_gen {
                host.damage.mark_full();
            }
            let dirty = self.draw_list.diff_bounds(&host.prev_draw_list);
            let surface_size = (
                i32::try_from(bw).unwrap_or(i32::MAX),
                i32::try_from(bh).unwrap_or(i32::MAX),
            );
            (dirty, host.damage.swap_damage(dirty, surface_size))
        };

        // 6. Render with GLES3 and swap with damage (arming the next vsync
        //    frame callback atomically on the swap commit).
        let swapped = front_damage.is_some_and(|front| {
            self.render_and_swap(id, (bw, bh), egl_surface, current_dirty, front, qh)
        });
        if let Some(host) = self.hosts.get_mut(&id) {
            if swapped {
                // The presented list is the next frame's baseline: swap it
                // in rather than clone it, and hand the old one's storage
                // back to be refilled by the next surface.
                std::mem::swap(&mut self.draw_list, &mut host.prev_draw_list);
                host.last_atlas_reuse_gen = atlas_reuse_gen;
            } else if regions_changed || host.commit_owed {
                host.wl_surface().commit();
            }
            host.commit_owed = false;
        }

        // 7. Sync surface lifecycle (e.g. closing panel finished its spring) and re-arm pacing.
        if let Err(e) = self.sync_surfaces(qh) {
            tracing::error!(%e, "sync_surfaces failed");
        }
        self.finish_present_pacing(id, now, swapped, qh);
    }

    pub(super) fn finish_present_pacing(
        &mut self,
        id: A::SurfaceId,
        now: Instant,
        swapped: bool,
        qh: &QueueHandle<Self>,
    ) {
        let app_animating = self.app.is_animating(id, now);
        let Some(host) = self.hosts.get_mut(&id) else {
            return;
        };
        let still_animating = host.animator.is_animating() || app_animating;
        if swapped {
            // `frame_pending` was armed atomically before `eglSwapBuffers`.
            if !still_animating && !host.needs_redraw {
                host.last_frame = None;
            }
            return;
        }
        host.frame_pending = false;
        if still_animating || host.needs_redraw {
            queue_frame(host, qh);
        } else {
            host.last_frame = None;
        }
    }

    pub(super) fn sync_surface_regions(
        &mut self,
        id: A::SurfaceId,
        mut built: BuiltFrame<A::Message>,
    ) -> Option<(u32, u32, EglSurface, bool)> {
        let host = self.hosts.get_mut(&id)?;
        if host.retiring.is_some() {
            // A lingering surface is click-through and inert.
            built.input_rects.clear();
            built.hits.clear();
        }
        let mut changed = false;
        if host.last_blur != built.blur_rects {
            update_blur_region(&self.compositor, host.effect.as_ref(), &built.blur_rects);
            host.last_blur.clone_from(&built.blur_rects);
            changed = true;
        }
        let shaped = host.spec.shaped_input || host.retiring.is_some();
        if shaped && host.last_input.as_ref() != Some(&built.input_rects) {
            update_input_region(&self.compositor, host.wl_surface(), &built.input_rects);
            host.last_input = Some(built.input_rects.clone());
            changed = true;
        }
        host.built = built;
        host.frames += 1;
        Some((host.buffer.0, host.buffer.1, host.egl_surface, changed))
    }

    pub(super) fn render_and_swap(
        &mut self,
        id: A::SurfaceId,
        (bw, bh): (u32, u32),
        egl_surface: EglSurface,
        current_dirty: Option<DamageRect>,
        front_damage: DamageRect,
        qh: &QueueHandle<Self>,
    ) -> bool {
        if let Err(e) = self.egl.make_current(Some(egl_surface)) {
            tracing::error!(?id, %e, "eglMakeCurrent failed");
            self.stop_if_lost(e);
            return false;
        }
        self.egl.set_swap_interval(0);
        let age = self.egl.buffer_age(egl_surface);
        let surface_size = (
            i32::try_from(bw).unwrap_or(i32::MAX),
            i32::try_from(bh).unwrap_or(i32::MAX),
        );
        let Some(host) = self.hosts.get(&id) else {
            return false;
        };
        let effective = host.damage.compute_damage(age, current_dirty, surface_size);
        // Nothing to repaint (or an empty rect): skip the redraw AND the swap.
        // `record_frame` only tracks actually-presented swaps, matching what
        // `EGL_BUFFER_AGE_KHR` counts, so skipped frames leave history intact.
        let Some(dmg) = effective else {
            return false;
        };
        if dmg.is_empty() {
            return false;
        }
        if let Some(gpu) = &mut self.gpu {
            let mut atlas = self.text.atlas_upload();
            gpu.render(
                bw,
                bh,
                &self.draw_list,
                &mut atlas,
                &mut self.images,
                Some(dmg),
            );
        }
        // Attach the next vsync frame callback BEFORE `eglSwapBuffers` so the
        // buffer attach and frame callback commit atomically in ONE commit.
        let armed_frame = if let Some(host) = self.hosts.get_mut(&id)
            && !host.frame_pending
        {
            host.wl_surface()
                .frame(qh, FrameCallbackData(host.wl_surface().clone()));
            host.frame_pending = true;
            true
        } else {
            false
        };
        // The compositor hears what differs from the frame on screen; the
        // repaint above also repaired what this older buffer missed.
        let egl_rect = front_damage.to_egl_rect(i32::try_from(bh).unwrap_or(i32::MAX));
        match self.egl.swap(egl_surface, &[egl_rect]) {
            Ok(()) => {
                if let Some(host) = self.hosts.get_mut(&id) {
                    host.damage.record_frame(current_dirty);
                }
                true
            }
            Err(e) => {
                if armed_frame && let Some(host) = self.hosts.get_mut(&id) {
                    host.frame_pending = false;
                }
                tracing::error!(?id, %e, "eglSwapBuffers failed");
                self.stop_if_lost(e);
                false
            }
        }
    }

    /// A lost GPU context draws nothing ever again, and rebuilding every
    /// texture, atlas and surface is more than a reset is worth: stop, so
    /// `run` returns the error and the session's supervisor starts the
    /// process again.
    pub(super) fn stop_if_lost(&mut self, err: EngineError) {
        if matches!(err, EngineError::GpuLost) && self.fatal.is_none() {
            tracing::error!("GPU context lost; stopping so the shell is started again");
            self.fatal = Some(err);
            self.signal.stop();
        }
    }

    pub(super) fn schedule_present(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        let can_present_now = self
            .hosts
            .get(&id)
            .is_some_and(|h| h.configured && !h.frame_pending);
        if can_present_now {
            self.present(id, qh);
        } else if let Some(host) = self.hosts.get_mut(&id) {
            queue_frame(host, qh);
        }
    }

    pub(super) fn collect_metrics(&self) -> HashMap<A::SurfaceId, SurfaceMetrics> {
        self.hosts
            .iter()
            .map(|(&id, h)| {
                let (mean, p50, p95, max) = h.intervals.summary();
                (
                    id,
                    SurfaceMetrics {
                        frames: h.frames,
                        logical_size: h.logical,
                        buffer_size: h.buffer,
                        scale: h.scale,
                        interval_ms_mean: mean,
                        interval_ms_p50: p50,
                        interval_ms_p95: p95,
                        interval_ms_max: max,
                    },
                )
            })
            .collect()
    }
}

/// The intervals between a surface's latest animation frames, in ms. Only the
/// last [`FrameIntervals::KEEP`] are kept: the bar animates all session.
#[derive(Default)]
pub(super) struct FrameIntervals(std::collections::VecDeque<f64>);

impl FrameIntervals {
    pub(super) const KEEP: usize = 1024;

    pub(super) fn push(&mut self, ms: f64) {
        if self.0.len() == Self::KEEP {
            self.0.pop_front();
        }
        self.0.push_back(ms);
    }

    /// Mean, median, 95th percentile and maximum; zeros when empty.
    pub(super) fn summary(&self) -> (f64, f64, f64, f64) {
        let mut iv: Vec<f64> = self.0.iter().copied().collect();
        iv.sort_by(f64::total_cmp);
        let pct = |q: f64| {
            if iv.is_empty() {
                0.0
            } else {
                iv[((iv.len() - 1) as f64 * q).round() as usize]
            }
        };
        let mean = if iv.is_empty() {
            0.0
        } else {
            iv.iter().sum::<f64>() / iv.len() as f64
        };
        (mean, pct(0.5), pct(0.95), pct(1.0))
    }
}

pub(super) fn queue_frame<A: ShellApp>(host: &mut SurfaceHost<A>, qh: &QueueHandle<Runtime<A>>) {
    if host.frame_pending || !host.configured {
        return;
    }
    host.wl_surface()
        .frame(qh, FrameCallbackData(host.wl_surface().clone()));
    host.frame_pending = true;
    host.wl_surface().commit();
}

/// Draw this surface again on its next frame.
pub(super) fn redraw<A: ShellApp>(host: &mut SurfaceHost<A>, qh: &QueueHandle<Runtime<A>>) {
    host.needs_redraw = true;
    queue_frame(host, qh);
}

/// The rounded rects as a region. Blur rounds each edge to the nearest pixel;
/// input takes every pixel the shape touches, so no edge goes dead.
pub(super) fn rounded_region(
    compositor: &CompositorState,
    rects: &[BlurRect],
    cover: bool,
) -> Option<Region> {
    let region = Region::new(compositor).ok()?;
    let start = |v: f32| if cover { v.floor() } else { v.round() };
    let extent = |v: f32| if cover { v.ceil() } else { v.round() };
    for br in rects {
        let ox = start(br.rect.x) as i32;
        let oy = start(br.rect.y) as i32;
        let w = extent(br.rect.w).max(1.0) as u32;
        let h = extent(br.rect.h).max(1.0) as u32;
        for (bx, by, bw, bh) in rounded_rect_bands(w, h, br.radii) {
            region.add(ox + bx, oy + by, bw, bh);
        }
    }
    Some(region)
}

pub(super) fn update_blur_region(
    compositor: &CompositorState,
    effect: Option<&ExtBackgroundEffectSurfaceV1>,
    rects: &[BlurRect],
) {
    let Some(effect) = effect else {
        return;
    };
    if rects.is_empty() {
        effect.set_blur_region(None);
    } else if let Some(region) = rounded_region(compositor, rects, false) {
        effect.set_blur_region(Some(region.wl_region()));
    }
}

pub(super) fn update_input_region(
    compositor: &CompositorState,
    surface: &wl_surface::WlSurface,
    rects: &[BlurRect],
) {
    // `set_input_region(None)` means an *infinite* input region, so no rects
    // is an explicit empty region: only that makes a shaped surface
    // click-through.
    if let Some(region) = rounded_region(compositor, rects, true) {
        surface.set_input_region(Some(region.wl_region()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_intervals_keep_only_the_latest() {
        let mut intervals = FrameIntervals::default();
        assert_eq!(intervals.summary(), (0.0, 0.0, 0.0, 0.0));
        for _ in 0..FrameIntervals::KEEP {
            intervals.push(100.0);
        }
        for _ in 0..FrameIntervals::KEEP {
            intervals.push(16.0);
        }
        assert_eq!(intervals.0.len(), FrameIntervals::KEEP);
        assert_eq!(intervals.summary(), (16.0, 16.0, 16.0, 16.0));
    }
}
