//! A Browser page belongs to the computer that is showing it. Its
//! author-only row lives in the daemon's memory. Keep a handle for its
//! window while that daemon is replaced. Only the device's resource
//! service fills or reads it. Neither an address nor a form crosses the
//! shell's link, and a closed or protected window leaves no handle.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tilo_app_id::apps::BROWSER;
use tilo_app_launch::links::HostedProcess;
use tilo_workspace_service::workspaces::PAGE_MEMORY_BYTES;
use tokio::sync::oneshot;

use super::{Apps, Launches, Page};

#[derive(Default)]
pub(super) struct Windows {
    held: BTreeMap<(u32, u64), Arc<Window>>,
    retiring: BTreeMap<(u32, u64), oneshot::Receiver<()>>,
}

/// The shell assigned both the instance and connection when binding
/// this process. A late close on another connection cannot retire it.
pub(super) struct Window {
    pid: u32,
    workspace: String,
    instance: u64,
    connection: u64,
    item: String,
    live: AtomicBool,
    slot: OwnedFd,
    // Order a change of the selected item after its previous registration.
    serial: tokio::sync::Mutex<()>,
}

fn blank() -> std::io::Result<OwnedFd> {
    let slot = tilo_shm::create("tilo-window", PAGE_MEMORY_BYTES)?;
    tilo_shm::seal_sizes(&slot)?;
    Ok(slot.into())
}

impl Windows {
    pub(super) fn matching(
        &self,
        process: &HostedProcess,
        pages: &[Page],
    ) -> BTreeMap<u64, Arc<Window>> {
        pages
            .iter()
            .filter_map(|page| {
                self.held
                    .get(&(process.launcher_pid, page.instance))
                    .filter(|held| held.workspace == process.workspace && held.item == page.item)
                    .map(|held| (page.instance, Arc::clone(held)))
            })
            .collect()
    }

    fn remove(&mut self, pid: u32, instance: u64, connection: u64) -> Option<Arc<Window>> {
        let key = (pid, instance);
        if self.held.get(&key)?.connection != connection {
            return None;
        }
        let window = self.held.remove(&key)?;
        window.live.store(false, Ordering::Release);
        Some(window)
    }

    /// A connection can be protected and later show another ordinary
    /// item. The release of the first must finish before the second
    /// registers under that same window number.
    fn after_close(&mut self, key: (u32, u64)) -> Option<oneshot::Receiver<()>> {
        self.retiring
            .retain(|_, rx| matches!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        self.retiring.remove(&key)
    }
}

impl Apps {
    /// Called only after matching the tab to its assigned shell-ui
    /// connection. The daemon independently verifies the launch and
    /// decides which of its own local records may be kept.
    pub(crate) fn remember_page(
        &self,
        pid: u32,
        workspace: &str,
        instance: u64,
        connection: u64,
        item: &str,
    ) {
        let mut state = self.state.borrow_mut();
        let Some(launches) = state.launches.clone() else {
            return;
        };
        let (Some(runtime), Some(generation)) =
            (launches.link_runtime(), launches.linked_generation())
        else {
            return;
        };
        if !state
            .links
            .as_ref()
            .is_some_and(|links| links.owns_window(BROWSER, workspace, pid, instance))
        {
            return;
        }
        let windows = &mut state.recovery.memory;
        let key = (pid, instance);
        if windows.held.get(&key).is_some_and(|held| {
            held.connection == connection && held.workspace == workspace && held.item == item
        }) {
            return;
        }
        let slot = match blank() {
            Ok(slot) => slot,
            Err(error) => {
                tracing::warn!(%error, "this window cannot keep its page through a restart");
                return;
            }
        };
        let held = Arc::new(Window {
            pid,
            workspace: workspace.to_owned(),
            instance,
            connection,
            item: item.to_owned(),
            live: AtomicBool::new(true),
            slot,
            serial: tokio::sync::Mutex::new(()),
        });
        let retired = windows.after_close(key);
        let previous = windows.held.insert(key, Arc::clone(&held));
        if let Some(previous) = &previous {
            previous.live.store(false, Ordering::Release);
        }
        let (done, after) = oneshot::channel();
        windows.retiring.insert(key, after);
        drop(state);
        runtime.spawn(async move {
            if let Some(retired) = retired {
                let _ = retired.await;
            }
            if let Some(previous) = previous {
                previous.release(&launches, generation).await;
            }
            held.register(&launches, generation, false).await;
            drop(done);
        });
    }

    pub(crate) fn forget_page(&self, pid: u32, instance: u64, connection: u64) {
        let mut state = self.state.borrow_mut();
        let Some(held) = state.recovery.memory.remove(pid, instance, connection) else {
            return;
        };
        let Some(launches) = state.launches.clone() else {
            return;
        };
        let (Some(runtime), Some(generation)) =
            (launches.link_runtime(), launches.linked_generation())
        else {
            return;
        };
        let key = (pid, instance);
        let (done, after) = oneshot::channel();
        let previous = state.recovery.memory.retiring.insert(key, after);
        drop(state);
        runtime.spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            held.release(&launches, generation).await;
            drop(done);
        });
    }
}

impl Window {
    async fn release(&self, launches: &Launches, generation: u64) {
        let _serial = self.serial.lock().await;
        if let Some((shell, ticket)) = self.admission(launches, generation).await
            && let Err(error) = shell.release_page(ticket, self.instance).await
        {
            tracing::debug!(%error, "the window ended after its service");
        }
    }
    async fn admission(
        &self,
        launches: &Launches,
        generation: u64,
    ) -> Option<(runtime_collab::ShellClient, u64)> {
        let issued = launches.ticket_of(self.pid)?;
        let current = launches.recorded_ticket(generation, issued).await?;
        launches.recoverable_window(self.pid, BROWSER, &self.workspace)?;
        Some(current)
    }

    pub(super) async fn register(
        &self,
        launches: &Launches,
        generation: u64,
        restore: bool,
    ) -> bool {
        let _serial = self.serial.lock().await;
        let Some((shell, ticket)) = self.admission(launches, generation).await else {
            return false;
        };
        if !self.live.load(Ordering::Acquire) {
            return false;
        }
        let Ok(memory) = self.slot.try_clone() else {
            tracing::warn!("the window could not hand back its page memory");
            return false;
        };
        if let Err(error) = shell
            .retain_page(ticket, self.instance, &self.item, memory, restore)
            .await
        {
            tracing::warn!(%error, restore, "the window's own page was not retained");
            return false;
        }
        true
    }

    /// This case gets one stream. Another window, or a proposal that
    /// arrived after this one, cannot complete it.
    pub(super) async fn finish(
        &self,
        launches: &Launches,
        generation: u64,
        reply: Option<std::os::unix::net::UnixStream>,
    ) {
        let accepted = match reply {
            Some(reply) => confirmed(reply).await,
            None => false,
        };
        let _serial = self.serial.lock().await;
        if !self.live.load(Ordering::Acquire) {
            return;
        }
        let Some((shell, ticket)) = self.admission(launches, generation).await else {
            return;
        };
        let result = if accepted {
            shell.confirm_page(ticket, self.instance, &self.item).await
        } else {
            shell.release_page(ticket, self.instance).await
        };
        if let Err(error) = result {
            tracing::warn!(%error, "the device could not confirm the retained window");
        }
    }
}

async fn confirmed(stream: std::os::unix::net::UnixStream) -> bool {
    use tokio::io::AsyncReadExt as _;
    let read = async {
        stream.set_nonblocking(true)?;
        let mut reply = tokio::net::UnixStream::from_std(stream)?;
        reply.read_u8().await
    };
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(20), read).await,
        Ok(Ok(1))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::os::unix::net::UnixStream;

    #[tokio::test]
    async fn page_recovery_confirmation_belongs_only_to_its_attempt() {
        let (first, ended) = UnixStream::pair().unwrap();
        let (next, mut owned) = UnixStream::pair().unwrap();
        let (other, mut wrong) = UnixStream::pair().unwrap();
        drop(ended);
        owned.write_all(&[1]).unwrap();
        wrong.write_all(&[2]).unwrap();
        assert!(!confirmed(first).await);
        assert!(!confirmed(other).await);
        assert!(confirmed(next).await);
    }
}
