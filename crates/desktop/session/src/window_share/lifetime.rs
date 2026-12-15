//! A native publisher holds its page grant from before the signed write until
//! Stop. A session that comes back can retire the exact grant of a dead publisher
//! when it still has both the receipt and the window's original placement.
//! This neither subscribes a viewer nor changes the layout.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;

use iroh::EndpointId;
use tilo_action_policy::{Grantee, Role, WorkspacePolicy};
use tilo_desktop_model::window_share::{grant_issuer, window_node};
use tilo_desktop_model::{Layout, TabId, TileContent, WorkspaceId, peer_salt_of};
use tilo_files::native::{lock::FileLock, private};
use tilo_session_client::membership::Membership;

use super::{WindowShares, WorkspaceView, device_key};

/// The full local identity of a window grant. The salt in the tab id alone
/// cannot establish which computer ran it.
#[derive(Clone)]
struct Page {
    device: EndpointId,
    person: String,
    workspace: String,
    app: String,
    tab: TabId,
}

impl Page {
    fn granted(&self, policy: &WorkspacePolicy) -> bool {
        let node = window_node(&self.workspace, &self.app, self.tab);
        let mut exact = policy.everyone.iter().filter(|entry| entry.scope == node);
        self.workspace == policy.workspace
            && grant_issuer(policy, &self.app, self.tab) == Some(self.person.as_str())
            && exact.next().is_some_and(|entry| entry.role == Role::Viewer)
            && exact.next().is_none()
    }

    /// No title, address, page contents or access keys enter the login directory.
    fn key(&self) -> blake3::Hash {
        let mut key = blake3::Hasher::new_derive_key("tilo-session page grant v1");
        key.update(self.device.as_bytes());
        for field in [&self.person, &self.workspace, &self.app] {
            key.update(&field.len().to_le_bytes());
            key.update(field.as_bytes());
        }
        key.update(&self.tab.to_le_bytes());
        key.finalize()
    }
}

/// A held receipt, including while the workspace processes a grant or its withdrawal.
pub(super) struct Lease {
    page: Page,
    lock: FileLock,
}

impl Lease {
    /// Lock the same inode for the whole grant. Neither Stop nor recovery
    /// replaces the file, so two publishers cannot both acquire it.
    fn begin(dir: &Path, page: Page) -> io::Result<Self> {
        let file = private::lock_file(&dir.join(page.key().to_hex().as_str()))?;
        let lock = FileLock::try_exclusive(file)?;
        lock.set_len(0)?;
        Ok(Self { page, lock })
    }

    fn confirm(&self) -> io::Result<()> {
        let mut file = self.lock.file();
        file.write_all(self.page.key().as_bytes())
    }

    fn expired(dir: &Path, page: Page) -> Option<Self> {
        // No proof if the old publisher predates receipts, is starting,
        // still holds its file, or left an incomplete or different receipt.
        let expected = page.key();
        let path = dir.join(expected.to_hex().as_str());
        if !path.try_exists().ok()? {
            return None;
        }
        let file = private::lock_file(&path).ok()?;
        let lock = FileLock::try_exclusive(file).ok()?;
        let mut receipt = [0; 32];
        let mut file = lock.file();
        if file.metadata().ok()?.len() != 32 {
            return None;
        }
        file.read_exact(&mut receipt).ok()?;
        (receipt == *expected.as_bytes()).then_some(Self { page, lock })
    }

    pub(super) fn workspace(&self) -> &str {
        &self.page.workspace
    }

    pub(super) async fn end(
        self,
        view: &Arc<WorkspaceView>,
        id: WorkspaceId,
    ) -> Result<(), String> {
        let policy = view.policy(self.workspace())?;
        if self.page.granted(&policy) {
            let node = window_node(self.workspace(), &self.page.app, self.page.tab);
            Membership::of(view, id)
                .set_scoped_role(Grantee::role(Role::Viewer), node, None)
                .await?;
        }
        self.lock.set_len(0).map_err(|error| error.to_string())
    }
}

/// The page being shared and any older placements the layout can still identify.
pub(super) struct Publisher {
    page: Page,
    earlier: Vec<TabId>,
}

impl WindowShares {
    pub(super) fn publisher_of(
        &self,
        tree: &Layout,
        device: EndpointId,
        workspace: &str,
        app: &str,
        tab: TabId,
    ) -> Publisher {
        let page = Page {
            device,
            person: self.person.clone(),
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            tab,
        };
        let earlier = tree
            .workspaces
            .iter()
            .filter(|held| held.policy.workspace == workspace)
            .flat_map(tilo_desktop_model::Workspace::tabs)
            .filter(|shown| match &shown.tile {
                TileContent::HostedWindow { host, app_id, .. } if app_id == app => {
                    device_key(host) == Some(device)
                }
                _ => false,
            })
            .map(|shown| shown.id)
            .filter(|old| {
                *old != tab
                    && peer_salt_of(*old) == self.salt
                    && !self.pages.contains_key(old)
                    && !self.hosted.contains_key(old)
                    && !self.writing.borrow().contains_key(old)
                    && !self.starting.iter().any(|start| start.tab == *old)
            })
            .collect();
        Publisher { page, earlier }
    }
}

impl Publisher {
    pub(super) async fn publish(
        self,
        view: &Arc<WorkspaceView>,
        id: WorkspaceId,
    ) -> Result<Option<Lease>, String> {
        let dir = tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))
            .map(|root| root.join("page-grants"));
        let lease = dir
            .as_deref()
            .map(|dir| {
                private::directory(dir)?;
                Lease::begin(dir, self.page.clone())
            })
            .transpose()
            .map_err(|error| error.to_string())?;
        let node = window_node(&self.page.workspace, &self.page.app, self.page.tab);
        Membership::of(view, id)
            .set_scoped_role(Grantee::role(Role::Viewer), node, Some(Role::Viewer))
            .await?;
        if let Some(lease) = &lease
            && let Err(error) = lease.confirm()
        {
            tracing::warn!(%error, "the grant was signed but its receipt could not be kept");
        }
        if let Some(dir) = dir {
            for tab in self.earlier {
                let old = Page {
                    tab,
                    ..self.page.clone()
                };
                if let Some(expired) = Lease::expired(&dir, old)
                    && let Err(error) = expired.end(view, id).await
                {
                    tracing::warn!(%error, tab, "the workspace did not end the old page grant");
                }
            }
        }
        Ok(lease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(tab: TabId) -> Page {
        Page {
            device: iroh::SecretKey::from_bytes(&[81; 32]).public(),
            person: "Ada".into(),
            workspace: "Shared".into(),
            app: "so.example.page".into(),
            tab,
        }
    }

    #[test]
    fn only_the_ended_page_with_a_complete_grant_can_be_retired() {
        use tilo_workspace_service::workspaces::fixtures::needed;

        let dir = needed(tempfile::tempdir(), "a private login directory");
        let root = dir.path();
        let ended = needed(Lease::begin(root, page(1)), "first publisher");
        let running = needed(Lease::begin(root, page(2)), "second publisher");
        let starting = needed(Lease::begin(root, page(3)), "unconfirmed publisher");
        needed(ended.confirm(), "first grant receipt");
        needed(running.confirm(), "second grant receipt");
        assert!(Lease::expired(root, page(1)).is_none());
        drop(ended);
        let retired = Lease::expired(root, page(1));
        assert!(retired.is_some());
        assert!(Lease::begin(root, page(1)).is_err());
        assert!(Lease::expired(root, page(2)).is_none());
        assert!(Lease::expired(root, page(3)).is_none());
        assert!(Lease::expired(root, page(4)).is_none());
        drop(starting);
        assert!(Lease::expired(root, page(3)).is_none());
        drop(retired);
        let mut other = page(1);
        other.workspace = "Elsewhere".into();
        assert!(Lease::expired(root, other).is_none());
        let mut other = page(1);
        other.device = iroh::SecretKey::from_bytes(&[82; 32]).public();
        assert!(Lease::expired(root, other).is_none());
        let mut other = page(1);
        other.person = "Ben".into();
        assert!(Lease::expired(root, other).is_none());
        let mut other = page(1);
        other.app = "so.example.another".into();
        assert!(Lease::expired(root, other).is_none());
        let waiting = needed(Lease::begin(root, page(1)), "replacement publisher");
        assert!(Lease::expired(root, page(1)).is_none());
        drop(waiting);
        assert!(Lease::expired(root, page(1)).is_none());
    }

    #[test]
    fn a_page_receipt_never_withdraws_another_grant() {
        let first = page(1);
        let second = page(2);
        let mut policy = WorkspacePolicy::new(&first.workspace, first.person.clone());
        let scope = window_node(&first.workspace, &first.app, first.tab);
        policy.share_with_everyone(&scope, Some(Role::Viewer), &first.person);
        assert!(first.granted(&policy));
        assert!(!second.granted(&policy));
        policy.share_with_everyone(&scope, Some(Role::Editor), &first.person);
        assert!(!first.granted(&policy));
        policy.share_with_everyone(&scope, Some(Role::Viewer), "Ben");
        assert!(!first.granted(&policy));
        policy.share_with_everyone(&scope, None, &first.person);
        assert!(!first.granted(&policy));
    }
}
