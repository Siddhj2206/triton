//! A compositor connection that a service task can wait on beside its commands.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

pub(crate) type Failure = Box<dyn std::error::Error + Send + Sync>;

pub(crate) struct Wire<S> {
    connection: Connection,
    queue: EventQueue<S>,
    fd: AsyncFd<OwnedFd>,
}

impl<S: Dispatch<WlRegistry, ()> + 'static> Wire<S> {
    /// Connect to the compositor at `socket` and ask for its globals.
    pub(crate) fn connect(socket: &Path) -> Result<Self, Failure> {
        let connection = Connection::from_socket(UnixStream::connect(socket)?)?;
        let queue: EventQueue<S> = connection.new_event_queue();
        let _registry = connection.display().get_registry(&queue.handle(), ());
        let fd = connection.backend().poll_fd().try_clone_to_owned()?;
        // The replacement is `unsafe`. The concern behind the deprecation is an
        // inner value that swaps its descriptor, which an `OwnedFd` cannot.
        #[expect(deprecated)]
        let fd = AsyncFd::with_interest(fd, Interest::READABLE)?;
        Ok(Self {
            connection,
            queue,
            fd,
        })
    }

    pub(crate) fn handle(&self) -> QueueHandle<S> {
        self.queue.handle()
    }

    /// Hand `state` what has arrived and send what it asked for.
    pub(crate) fn settle(&mut self, state: &mut S) -> Result<(), Failure> {
        self.queue.dispatch_pending(state)?;
        self.connection.flush()?;
        Ok(())
    }

    /// Wait for the compositor to say something. Safe to drop half way.
    pub(crate) async fn read(&self) -> Result<(), Failure> {
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(());
        };
        let mut ready = self.fd.readable().await?;
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(err)) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err.into()),
        }
        // `libwayland` does not say when it found nothing, so ask.
        if !waiting(ready.get_inner().as_fd())? {
            ready.clear_ready();
        }
        Ok(())
    }
}

/// Whether the socket still holds something to read.
fn waiting(fd: BorrowedFd<'_>) -> io::Result<bool> {
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    Ok(poll(&mut fds, Some(&Timespec::default()))? > 0)
}
