//! The session lock: asking for it, releasing it, and what the compositor
//! answers.

use smithay_client_toolkit::session_lock::{
    SessionLockHandler, SessionLockSurface, SessionLockSurfaceConfigure,
};

use super::*;

/// Whether the session lock has been requested, granted or neither.
pub(super) enum LockPhase {
    Unlocked,
    /// `lock` sent; waiting for `locked` or `finished`. Holds the lock
    /// object alive (dropping it destroys the request). Lock surfaces are
    /// created now: the compositor sends `locked` once each output has one.
    Pending(SessionLock),
    Locked(SessionLock),
    /// The lock was refused or ended by the compositor. It is not asked for
    /// again until the app has let go of every lock surface, so an app that
    /// keeps them does not loop lock, refuse, lock.
    Refused,
}

impl LockPhase {
    /// The lock that lock surfaces are created on, once it has been requested.
    pub(super) fn session_lock(&self) -> Option<&SessionLock> {
        match self {
            Self::Unlocked | Self::Refused => None,
            Self::Pending(lock) | Self::Locked(lock) => Some(lock),
        }
    }
}

impl<A: ShellApp> Runtime<A> {
    /// Whether a lock surface already covers `output`; the protocol allows
    /// one per output.
    pub(super) fn has_lock_surface(&self, output: &wl_output::WlOutput) -> bool {
        self.hosts
            .values()
            .any(|h| matches!(&h.role, Role::Lock(_, on) if on == output))
    }

    /// Request or release the session lock to match whether any lock surface
    /// is wanted.
    pub(super) fn sync_lock(&mut self, want: bool, qh: &QueueHandle<Self>) {
        match (&self.lock, want) {
            (LockPhase::Unlocked, true) => match self.lock_state.lock(qh) {
                Ok(lock) => {
                    tracing::debug!("session lock requested");
                    self.lock = LockPhase::Pending(lock);
                }
                Err(e) => {
                    tracing::warn!(%e, "ext-session-lock-v1 unavailable; cannot lock");
                    self.lock = LockPhase::Refused;
                    let cmds = self
                        .app
                        .on_session_lock(SessionLockEvent::Denied, Instant::now());
                    self.apply_commands(cmds, qh);
                }
            },
            (LockPhase::Locked(lock), false) => {
                lock.unlock();
                self.lock = LockPhase::Unlocked;
                let cmds = self
                    .app
                    .on_session_lock(SessionLockEvent::Unlocked, Instant::now());
                self.apply_commands(cmds, qh);
            }
            // The app has let go of its lock surfaces: it may ask again.
            (LockPhase::Refused, false) => self.lock = LockPhase::Unlocked,
            // Pending + unwanted: settled in `locked` / `finished`.
            _ => {}
        }
    }
}

impl<A: ShellApp> SessionLockHandler for Runtime<A> {
    fn locked(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, session_lock: SessionLock) {
        tracing::debug!("session locked");
        self.lock = LockPhase::Locked(session_lock);
        let cmds = self
            .app
            .on_session_lock(SessionLockEvent::Locked, Instant::now());
        // Creates the lock surfaces, or unlocks at once if none is wanted now.
        self.flush_app_commands(cmds, qh, "session locked");
    }

    fn finished(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, session_lock: SessionLock) {
        // Denied, or a granted lock was ended by the compositor. Dropping the
        // last handle destroys the lock object, as the protocol asks.
        drop(session_lock);
        self.lock = LockPhase::Refused;
        let lock_hosts: Vec<A::SurfaceId> = self
            .hosts
            .iter()
            .filter(|(_, h)| matches!(h.role, Role::Lock(..)))
            .map(|(id, _)| *id)
            .collect();
        for id in lock_hosts {
            self.destroy_surface(id);
        }
        let cmds = self
            .app
            .on_session_lock(SessionLockEvent::Denied, Instant::now());
        self.flush_app_commands(cmds, qh, "session lock finished");
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(surface.wl_surface()) else {
            return;
        };
        let (w, h) = configure.new_size;
        self.resize_host(id, w, h);
        self.present(id, qh);
    }
}
