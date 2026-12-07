//! Where a device shows the workspace a mount serves. A workspace's tree is rooted at its own
//! files, as every copy of it is; the device lays each workspace it holds out at
//! `.workspaces/<id>` ([`tilo_paths::WORKSPACE_TREES_DIR`]). The mount shows that layout: its
//! root and `.workspaces` are the device's folders, which no tree holds, and `.workspaces/<id>`
//! is the tree's root.
//!
//! Two kinds of path meet here. A device path is what a program on the device sees and what
//! access is granted on (`/.workspaces/<id>/brief/plan.md`); a tree path is what the namespace
//! answers and is handed back (`/brief/plan.md`). The mount turns one into the other here and
//! nowhere else: the namespace never learns the layout.
//!
//! A mount that serves no workspace yet (and every mount that is not a device's, such as a
//! test's) shows its tree as it is, at the mount's root.

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::acl::{Access, AclHandle, IdentityKey};
use crate::namespace::ROOT_INO;
use crate::node::{FileAttr, FileType, INodeNo};

use super::QuickFS;

/// The kernel's inode of `.workspaces`. Far above any inode the namespace hands out, which
/// counts up from its root.
pub const TREES_INO: u64 = 1 << 62;
/// The kernel's inode of `.workspaces/<id>`, the tree's root: the namespace's own root inode is
/// the mount's root, which is the device's.
pub const SERVED_INO: u64 = TREES_INO + 1;

/// The workspace a mount shows at `.workspaces/<id>`, once it is named. Clones share it: the
/// mount stands before the session names its workspace, and whoever learns the name tells the
/// mount through its clone.
#[derive(Clone, Debug, Default)]
pub struct Layout(Arc<OnceLock<String>>);

/// What a kernel inode is on a laid-out mount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    /// The mount's root, the device's: it holds `.workspaces`.
    Root,
    /// `.workspaces`, the device's: it holds the workspace served.
    Trees,
    /// A node of the tree, by the namespace's inode.
    Tree(u64),
}

impl Layout {
    /// Show `workspace`'s tree at `.workspaces/<workspace>` from now on.
    ///
    /// # Errors
    /// `workspace` names no workspace's folder, or the mount already shows another workspace.
    pub fn serve(&self, workspace: &str) -> Result<(), String> {
        if !tilo_paths::is_workspace_tree_id(workspace) {
            return Err(format!("{workspace:?} names no workspace's folder"));
        }
        let served = self.0.get_or_init(|| workspace.to_owned());
        if served != workspace {
            return Err(format!(
                "the mount shows {served}; it cannot show {workspace} as well"
            ));
        }
        Ok(())
    }

    /// The workspace shown, once one is.
    #[must_use]
    pub fn served(&self) -> Option<&str> {
        self.0.get().map(String::as_str)
    }

    /// The device path of `tree_path`, a namespace path (`/` is the tree's root).
    #[must_use]
    pub fn device_path(&self, tree_path: &str) -> String {
        let Some(served) = self.served() else {
            return tree_path.to_owned();
        };
        let trees = tilo_paths::WORKSPACE_TREES_DIR;
        match tree_path.trim_start_matches('/') {
            "" => format!("/{trees}/{served}"),
            rest => format!("/{trees}/{served}/{rest}"),
        }
    }

    /// The tree path of `device_path`, `None` when it is not in the tree shown (the device's
    /// own folders, another workspace's).
    #[must_use]
    pub fn tree_path(&self, device_path: &str) -> Option<String> {
        let Some(served) = self.served() else {
            return Some(device_path.to_owned());
        };
        let mut rest = device_path.trim_start_matches('/').splitn(3, '/');
        if rest.next() != Some(tilo_paths::WORKSPACE_TREES_DIR) || rest.next() != Some(served) {
            return None;
        }
        Some(format!("/{}", rest.next().unwrap_or("")))
    }

    /// [`Self::device_path`] of a path relative to the tree's root, relative to the mount's.
    #[must_use]
    pub fn device_relative(&self, tree_relative: &Path) -> PathBuf {
        match self.served() {
            Some(served) => Path::new(tilo_paths::WORKSPACE_TREES_DIR)
                .join(served)
                .join(tree_relative),
            None => tree_relative.to_path_buf(),
        }
    }

    /// The components of `device` below the tree's root, `None` when `device` is not in the tree
    /// shown.
    pub(crate) fn tree_components(&self, device: Vec<Vec<u8>>) -> Option<Vec<Vec<u8>>> {
        let Some(served) = self.served() else {
            return Some(device);
        };
        let mut device = device.into_iter();
        if device.next()?.as_slice() != tilo_paths::WORKSPACE_TREES_DIR.as_bytes()
            || device.next()?.as_slice() != served.as_bytes()
        {
            return None;
        }
        Some(device.collect())
    }

    /// What the kernel's inode `kernel` is.
    pub(crate) fn node(&self, kernel: u64) -> Node {
        if self.served().is_none() {
            return Node::Tree(kernel);
        }
        match kernel {
            ROOT_INO => Node::Root,
            TREES_INO => Node::Trees,
            SERVED_INO => Node::Tree(ROOT_INO),
            ino => Node::Tree(ino),
        }
    }

    /// The kernel's inode of the namespace's inode `tree`.
    pub(crate) fn kernel_ino(&self, tree: u64) -> u64 {
        if tree == ROOT_INO && self.served().is_some() {
            SERVED_INO
        } else {
            tree
        }
    }
}

/// A workspace's access list as a mount evaluates it: on tree paths, each answered for the
/// device path it is shown at, which is where access is granted.
#[derive(Clone)]
pub(crate) struct LaidOutAcl {
    acl: AclHandle,
    layout: Layout,
}

impl LaidOutAcl {
    pub(crate) const fn new(acl: AclHandle, layout: Layout) -> Self {
        Self { acl, layout }
    }

    pub(crate) fn permits(&self, identity: &IdentityKey, tree_path: &str, access: Access) -> bool {
        self.acl
            .permits(identity, &self.layout.device_path(tree_path), access)
    }

    pub(crate) fn visible(&self, identity: &IdentityKey, tree_path: &str) -> bool {
        self.acl
            .visible(identity, &self.layout.device_path(tree_path))
    }

    pub(crate) fn protects_workspace_tree(&self, tree_path: &str) -> bool {
        self.acl
            .protects_workspace_tree(&self.layout.device_path(tree_path))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.acl.revision()
    }

    pub(crate) fn subscribe_revision(&self) -> tokio::sync::watch::Receiver<u64> {
        self.acl.subscribe_revision()
    }
}

/// Splits a root-relative path into its name components. Anything that is not a plain name (`..`, a
/// root, a prefix) is refused.
pub fn path_components(rel: &Path) -> Result<Vec<Vec<u8>>, i32> {
    rel.components()
        .map(|c| match c {
            Component::Normal(name) => Ok(name.as_encoded_bytes().to_vec()),
            Component::CurDir => Ok(Vec::new()),
            _ => Err(libc::EINVAL),
        })
        .filter(|c| !matches!(c, Ok(v) if v.is_empty()))
        .collect()
}

impl QuickFS {
    /// Show the tree at the device's layout, at `.workspaces/<id>` once `layout` names the
    /// workspace. Given before the access list ([`Self::with_acl`]), which is evaluated on the
    /// paths the layout shows.
    #[must_use]
    pub fn with_layout(mut self, layout: Layout) -> Self {
        debug_assert!(
            self.enforcement.is_none(),
            "the layout is given before the access list"
        );
        self.layout = layout;
        self
    }

    /// The workspace `tree_path` is in, as the hydrator scopes a workspace's file keys: by the
    /// device path it is shown at.
    pub(super) fn scoped_workspace(&self, tree_path: &str) -> Option<collab_types::WorkspaceId> {
        self.hydrator
            .scoped_workspace(&self.layout.device_path(tree_path))
    }

    /// The tree components of `rel`, a path relative to the mount's root, as the path API takes
    /// it: `ENOENT` for a path outside the tree shown.
    pub(super) fn tree_components(&self, rel: &Path) -> Result<Vec<Vec<u8>>, i32> {
        let device = path_components(rel)?;
        self.layout.tree_components(device).ok_or(libc::ENOENT)
    }

    /// The attributes of the device's folder `kernel` (the root or `.workspaces`): a folder
    /// nobody writes, dated as the tree's root.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn device_folder_attr(&self, req: &fuser::Request, kernel: u64) -> FileAttr {
        let dated = self
            .ns_read()
            .getattr(ROOT_INO)
            .map_or(std::time::UNIX_EPOCH, |root| root.mtime);
        let attr = FileAttr {
            ino: INodeNo(kernel),
            size: 0,
            blocks: 0,
            atime: dated,
            mtime: dated,
            ctime: dated,
            crtime: dated,
            kind: FileType::Directory,
            perm: 0o555,
            nlink: 3,
            uid: 0,
            gid: 0,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        };
        self.owned_by(req, attr)
    }

    /// Whether the tree's root is in the caller's view: whether `.workspaces` lists it.
    fn shows_tree(&self) -> bool {
        self.layout.served().is_some() && self.ino_in_view(ROOT_INO)
    }

    /// The kernel inode of `name` in the device's folder `folder`, as `lookup` finds it.
    pub(super) fn device_child(&self, folder: Node, name: &[u8]) -> Option<u64> {
        match folder {
            Node::Root => (name == tilo_paths::WORKSPACE_TREES_DIR.as_bytes()).then_some(TREES_INO),
            Node::Trees => (self.shows_tree()
                && self.layout.served().map(str::as_bytes) == Some(name))
            .then_some(SERVED_INO),
            Node::Tree(_) => None,
        }
    }

    /// The device's folder `folder` as `readdir` lists it, by kernel inode.
    pub(super) fn device_listing(
        &self,
        folder: Node,
    ) -> Vec<(u64, FileType, fs_protocol::FileNameV1)> {
        let mut listing = Vec::with_capacity(3);
        match folder {
            Node::Root => {
                listing.push((ROOT_INO, FileType::Directory, ".".into()));
                listing.push((ROOT_INO, FileType::Directory, "..".into()));
                listing.push((
                    TREES_INO,
                    FileType::Directory,
                    tilo_paths::WORKSPACE_TREES_DIR.into(),
                ));
            }
            Node::Trees => {
                listing.push((TREES_INO, FileType::Directory, ".".into()));
                listing.push((ROOT_INO, FileType::Directory, "..".into()));
                if self.shows_tree()
                    && let Some(served) = self.layout.served()
                {
                    listing.push((SERVED_INO, FileType::Directory, served.into()));
                }
            }
            Node::Tree(_) => {}
        }
        listing
    }

    /// A listing of the tree's folder `dir` by kernel inode: the tree's root's `..` is
    /// `.workspaces`.
    pub(super) fn kernel_listing(
        &self,
        dir: u64,
        entries: Vec<(u64, FileType, fs_protocol::FileNameV1)>,
    ) -> Vec<(u64, FileType, fs_protocol::FileNameV1)> {
        entries
            .into_iter()
            .map(|(ino, kind, name)| {
                let ino = if dir == ROOT_INO && name == ".." && self.layout.served().is_some() {
                    TREES_INO
                } else {
                    self.layout.kernel_ino(ino)
                };
                (ino, kind, name)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "207953f8-1cd4-47a9-9b7e-c0c49d69934d";

    #[test]
    fn paths_turn_into_each_other_at_the_workspace_folder() {
        let layout = Layout::default();
        assert_eq!(
            layout.device_path("/a.md"),
            "/a.md",
            "nothing served: as it is"
        );
        layout.serve(ID).unwrap();
        assert_eq!(layout.device_path("/"), format!("/.workspaces/{ID}"));
        assert_eq!(
            layout.device_path("/brief/a.md"),
            format!("/.workspaces/{ID}/brief/a.md")
        );
        assert_eq!(
            layout.tree_path(&format!("/.workspaces/{ID}")).as_deref(),
            Some("/")
        );
        assert_eq!(
            layout
                .tree_path(&format!("/.workspaces/{ID}/brief/a.md"))
                .as_deref(),
            Some("/brief/a.md")
        );
        assert_eq!(layout.tree_path("/.workspaces/other/a.md"), None);
        assert_eq!(layout.tree_path("/a.md"), None);
        assert_eq!(
            layout.tree_components(vec![b".workspaces".to_vec(), ID.into(), b"a.md".to_vec()]),
            Some(vec![b"a.md".to_vec()])
        );
        assert_eq!(layout.tree_components(vec![b"a.md".to_vec()]), None);
        assert!(layout.serve("other").is_err(), "one workspace per mount");
        assert!(layout.serve(ID).is_ok());
    }

    #[test]
    fn kernel_inodes_put_the_tree_root_under_the_workspace_folder() {
        let layout = Layout::default();
        assert_eq!(layout.node(ROOT_INO), Node::Tree(ROOT_INO));
        assert_eq!(layout.kernel_ino(ROOT_INO), ROOT_INO);
        layout.serve(ID).unwrap();
        assert_eq!(layout.node(ROOT_INO), Node::Root);
        assert_eq!(layout.node(TREES_INO), Node::Trees);
        assert_eq!(layout.node(SERVED_INO), Node::Tree(ROOT_INO));
        assert_eq!(layout.node(7), Node::Tree(7));
        assert_eq!(layout.kernel_ino(ROOT_INO), SERVED_INO);
        assert_eq!(layout.kernel_ino(7), 7);
    }

    #[test]
    fn only_plain_names_are_accepted() {
        assert_eq!(
            path_components(Path::new("a/./b")).unwrap(),
            vec![b"a".to_vec(), b"b".to_vec()]
        );
        assert!(path_components(Path::new("../x")).is_err());
        assert!(path_components(Path::new("/abs")).is_err());
        assert!(path_components(Path::new("")).unwrap().is_empty());
    }
}
