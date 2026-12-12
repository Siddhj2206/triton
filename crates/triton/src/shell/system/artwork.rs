use super::*;
impl TritonShell {
    /// Pictures some surface wants right now.
    fn wanted_pictures(&self) -> HashSet<PictureKey> {
        let mut wanted = HashSet::new();
        let real = self.state.backend == BackendMode::RealServices;
        let popover = self.state.panel.as_ref().is_some_and(
            |p| matches!(&p.view, PanelView::Centre(view) if view.view == crate::surfaces::panel::centre::CentreView::Music),
        );
        let players = &self.state.system.media;
        let current = self.state.media.current(players);
        let listed_players = if popover { players.as_slice() } else { &[] };
        wanted.extend(
            current
                .into_iter()
                .chain(listed_players)
                .filter_map(media::art_key),
        );
        let listed = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == PanelKind::Notifications);
        for entry in self.state.inbox.entries() {
            if listed || entry.on_screen(Instant::now()).is_some() {
                wanted.extend(card::pictures(entry, &self.state, real));
            }
        }
        wanted.extend(self.state.screenshot.as_ref().and_then(|s| s.picture(real)));
        let appearance = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.page == Page::Appearance);
        if appearance && real {
            wanted.extend(settings::hero_key(&self.state));
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Clipboard(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        let tray_open = self
            .state
            .panel
            .as_ref()
            .is_some_and(|p| p.kind() == PanelKind::Tray);
        if tray_open {
            // Named icons come from the host's theme, which the fake never has.
            wanted.extend(
                self.state
                    .system
                    .tray
                    .iter()
                    .filter_map(pictures::tray_key)
                    .filter(|k| real || matches!(k, PictureKey::TrayPixels(..))),
            );
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Wallpapers(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        let users = self
            .state
            .settings
            .as_ref()
            .is_some_and(|s| s.page == Page::Users);
        if users && real {
            let account = self.state.system.account.as_ref();
            wanted.extend(
                account
                    .and_then(|a| a.icon.clone())
                    .into_iter()
                    .chain(self.state.catalog.faces.iter().cloned())
                    .map(PictureKey::File),
            );
        }
        // The fake backend never reads the host's icon theme.
        if !real {
            return wanted;
        }
        if let Some(preview) = &self.state.preview {
            let windows = crate::surfaces::preview::windows_on(&self.state, preview.workspace);
            wanted.extend(
                windows
                    .iter()
                    .filter_map(|w| crate::surfaces::preview::icon_key(w, &self.state)),
            );
        }
        if let Some(app_id) = self
            .state
            .focused_window
            .as_ref()
            .and_then(|w| w.app_id.as_deref())
            && let Some(icon) =
                apps::find_by_app_id(&self.state.apps, app_id).and_then(|a| a.icon.clone())
        {
            wanted.insert(PictureKey::Icon(icon));
        }
        if let Some(panel) = &self.state.panel
            && let PanelView::Launcher(view) = &panel.view
        {
            wanted.extend(view.pictures(&self.state));
        }
        wanted
    }

    fn sent_pixels(&self, key: &PictureKey) -> Option<NotificationImage> {
        match key {
            &PictureKey::Pixels(id, _) => self.state.inbox.get(id)?.note.image.clone(),
            PictureKey::TrayPixels(..) => self.state.system.tray.iter().find_map(|app| match &app
                .icon
            {
                TrayIcon::Pixels(image) if pictures::tray_key(app).as_ref() == Some(key) => {
                    Some(image.clone())
                }
                _ => None,
            }),
            _ => None,
        }
    }

    /// The PNG behind a clipboard picture.
    fn clip_png(&self, key: &PictureKey) -> Option<Arc<[u8]>> {
        let &PictureKey::Clip(id) = key else {
            return None;
        };
        let entries = self.state.system.clipboard.as_deref()?;
        match &entries.iter().find(|e| e.id == id)?.content {
            ClipContent::Image { png, .. } => Some(Arc::clone(png)),
            _ => None,
        }
    }

    /// Decode any picture newly needed: on the [`Decoders`] when there is an
    /// event loop to report to, inline for headless runs.
    ///
    /// [`Decoders`]: crate::pictures::Decoders
    pub(in crate::shell) fn refresh_pictures(&mut self) {
        let wanted = self.wanted_pictures();
        let mut new = self.state.pictures.retain(wanted);
        self.decode_shelf(&mut new);
        for key in new {
            // Pixels a notification carried need no file, only copying.
            let pixels = self.sent_pixels(&key);
            let png = self.clip_png(&key);
            let load = move || match (pixels, png) {
                (Some(image), _) => pictures::from_pixels(key, &image),
                (None, Some(png)) => pictures::from_png(key, &png),
                (None, None) => pictures::decode(key),
            };
            let Some(sender) = self.runtime.event_sender.clone() else {
                self.state.pictures.finish(load());
                continue;
            };
            if self.runtime.decoders.is_none() {
                self.runtime.decoders = crate::pictures::Decoders::start();
            }
            let queued = self.runtime.decoders.as_ref().is_some_and(|decoders| {
                decoders.run(move || {
                    let _ = sender.send(ShellEvent::PictureReady(load()));
                })
            });
            if !queued {
                warn!("no picture decoder is running; a picture stays undrawn");
                self.runtime.decoders = None;
            }
        }
    }

    /// A shelf can hold hundreds of wallpapers: take its thumbnails out of
    /// `new` and make them one after another on a single worker, from the
    /// cache when it has them, until the picker is gone.
    fn decode_shelf(&mut self, new: &mut Vec<PictureKey>) {
        let Some(sender) = self.runtime.event_sender.clone() else {
            return;
        };
        let Some(PanelView::Wallpapers(view)) = self.state.panel.as_ref().map(|p| &p.view) else {
            if let Some(stop) = self.runtime.shelf_stop.take() {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return;
        };
        let mut asked: HashSet<_> = new.iter().cloned().collect();
        let shelf: Vec<_> = view
            .pictures(&self.state)
            .into_iter()
            .filter(|key| asked.remove(key))
            .collect();
        if shelf.is_empty() {
            return;
        }
        let taken: HashSet<_> = shelf.iter().cloned().collect();
        new.retain(|key| !taken.contains(key));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = std::sync::Arc::clone(&stop);
        if let Some(old) = self.runtime.shelf_stop.replace(stop) {
            old.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let cache = triton_services::xdg::cache_home().map(|c| c.join("triton/thumbnails"));
        let spawned = thread::Builder::new()
            .name("triton-thumbnails".to_owned())
            .spawn(move || {
                for key in shelf {
                    if stopped.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    let decoded = match &key {
                        PictureKey::Thumbnail(path) => pictures::Decoded {
                            data: pictures::thumbnail(path, cache.as_deref()),
                            key,
                        },
                        _ => pictures::decode(key),
                    };
                    if sender.send(ShellEvent::PictureReady(decoded)).is_err() {
                        return;
                    }
                }
            });
        if let Err(err) = spawned {
            warn!(%err, "failed to spawn thumbnail decode");
        }
    }
}
