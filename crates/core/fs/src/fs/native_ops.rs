//! Path-level operations for the native backend.
//!
//! On Tier 1 the workspace is a real tree on the store volume and nothing passes through FUSE.
//! Changes are observed afterwards as ordered changesets of paths and applied here through the same
//! namespace operations a FUSE `create`, `write` and `release`, `mkdir`, `unlink` and `rmdir` use,
//! so a file written through either path looks the same.

use std::path::{Component, Path};
use std::sync::atomic::Ordering;

use super::{Access, EIO, EISDIR, ENOENT, ENOTDIR, FileType, Hash, QuickFS, now_ms};
use crate::namespace::{LeaseRequest, PosixAttrs, ROOT_INO, VersionFence, WriteLease};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: Vec<Vec<u8>>,
    pub dir: bool,
    /// Content id of a file's current version (`None` for empty files and directories).
    pub hash: Option<Hash>,
    pub size: u64,
    /// Time of the version that set the current content, Unix ms, assigned by its author; it orders
    /// one author's changes the way that author made them.
    pub mtime_ms: u64,
    /// Whether this device holds the content the tree names. A file whose bytes have not arrived yet
    /// reads as empty; it is not empty, just not known.
    pub known: bool,
    pub record: Option<fs_protocol::FileDocumentId>,
    pub posix: PosixAttrs,
    pub lease: Option<WriteLease>,
    /// The tenancy the current version was written in, and who held the lease in that epoch.
    pub fence: Option<VersionFence>,
    pub fence_holder: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseSource {
    /// Taken or renewed here: no other device arbitrates this workspace.
    Local,
    Granted,
    /// Taken without an answer from the lease authority, which could not be reached: versions written
    /// under it lose to a granted tenancy.
    Optimistic,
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

/// The write lease of the record at `ino`, the tenancy its current version was written in, and who
/// held that tenancy.
fn lease_of(
    ns: &crate::namespace::Namespace,
    ino: u64,
) -> (Option<WriteLease>, Option<VersionFence>, Option<[u8; 32]>) {
    let Some(record) = ns.document_id_for(ino) else {
        return (None, None, None);
    };
    let Some(lease) = ns.write_lease(record) else {
        return (None, None, None);
    };
    let size = ns.getattr(ino).map_or(0, |attr| attr.size);
    let fence = ns.version_fence(record, ns.hash_for(ino).map(|h| *h.as_bytes()), size);
    let holder = fence.and_then(|f| ns.lease_holder(record, f.epoch));
    (Some(lease), fence, holder)
}

fn posix_of(ns: &crate::namespace::Namespace, ino: u64, dir: bool) -> PosixAttrs {
    ns.document_id_for(ino)
        .and_then(|r| ns.posix_attrs(r))
        .unwrap_or_else(|| PosixAttrs::default_for(dir))
}

fn to_errno(error: &std::io::Error) -> i32 {
    crate::errno::code(error)
}

impl QuickFS {
    fn lookup_kind(&self, parent: u64, name: &[u8]) -> Option<(u64, FileType)> {
        self.ns().lookup_kind(parent, name)
    }

    /// The directory at `components`, creating missing directories. A file where a directory
    /// must be is removed first: the changeset that made the path a directory removed it on the
    /// author's side too.
    fn ensure_dir_components(&self, components: &[Vec<u8>]) -> Result<u64, i32> {
        let mut cur = ROOT_INO;
        for name in components {
            cur = match self.lookup_kind(cur, name) {
                Some((ino, FileType::Directory)) => ino,
                Some(_) => {
                    self.delete_named(cur, name, false)?;
                    let ino = self.create_empty_dir(cur, name)?;
                    self.publish();
                    ino
                }
                None => {
                    let ino = self.create_empty_dir(cur, name)?;
                    self.publish();
                    ino
                }
            };
        }
        Ok(cur)
    }

    /// Applies a locally captured directory with its default mode.
    pub fn apply_local_dir(&self, rel: &Path) -> Result<(), i32> {
        self.apply_local_dir_as(rel, PosixAttrs::default_for(true))
    }

    /// Applies a locally captured directory with mode bits `attrs`.
    pub fn apply_local_dir_as(&self, rel: &Path, attrs: PosixAttrs) -> Result<(), i32> {
        let components = self.tree_components(rel)?;
        if components.is_empty() {
            return Ok(());
        }
        self.admit_as(None, None, fs_protocol::file_action::verbs::NEW_FOLDER)?;
        let ino = self.ensure_dir_components(&components)?;
        self.set_posix(ino, attrs, true)
    }

    /// Give `ino` the permission bits of `mode`, as `chmod` and a create's mode do: what replicates of
    /// them ([`PosixAttrs::of_local`]: never setuid, setgid on directories only).
    pub(crate) fn set_mode(&self, ino: u64, mode: u32) -> Result<(), i32> {
        let dir = self.ns().getattr(ino).ok_or(ENOENT)?.kind == FileType::Directory;
        self.set_posix(ino, PosixAttrs::of_local(mode, dir, false), dir)
    }

    fn set_posix(&self, ino: u64, attrs: PosixAttrs, dir: bool) -> Result<(), i32> {
        {
            let mut ns = self.ns();
            let record = ns.document_id_for(ino).ok_or(EIO)?;
            let current = ns
                .posix_attrs(record)
                .unwrap_or_else(|| PosixAttrs::default_for(dir));
            if current == attrs {
                return Ok(());
            }
            if !ns.put_posix_attrs(record, &attrs) {
                return Err(EIO);
            }
        }
        self.publish();
        Ok(())
    }

    /// Applies a locally captured file version with content `data`, written at `mtime_ms` (the file's
    /// own modification time, which peers materialise). Nothing is published when the record already
    /// has exactly this content.
    pub fn apply_local_file(&self, rel: &Path, data: &[u8], mtime_ms: u64) -> Result<(), i32> {
        self.apply_local_file_as(rel, data, mtime_ms, PosixAttrs::default_for(false), None)
    }

    /// [`Self::apply_local_file`] with the file's mode bits, or for a symbolic link (`attrs.symlink`)
    /// whose target bytes are `data`. The attributes are published before the content, so a peer never
    /// shows the new content with the old type or mode. A version written under a write lease carries
    /// its tenancy (`fence`), published in the same change as the content.
    pub fn apply_local_file_as(
        &self,
        rel: &Path,
        data: &[u8],
        mtime_ms: u64,
        attrs: PosixAttrs,
        fence: Option<VersionFence>,
    ) -> Result<(), i32> {
        self.apply_local_version(
            rel,
            super::VersionSource::Bytes(data),
            mtime_ms,
            attrs,
            fence,
        )
        .map_err(|error| to_errno(&error))
    }

    /// Applies a locally captured file version whose content is the file at `snapshot` (immutable while
    /// this runs), described by `manifest` when the capture already computed it. Large content is cloned
    /// into the content store rather than read into memory.
    pub fn apply_local_snapshot(
        &self,
        rel: &Path,
        snapshot: &Path,
        manifest: Option<std::sync::Arc<crate::content::Manifest>>,
        mtime_ms: u64,
        attrs: PosixAttrs,
        fence: Option<VersionFence>,
    ) -> Result<(), i32> {
        self.apply_local_version(
            rel,
            super::VersionSource::File {
                path: snapshot,
                manifest,
                adopt: false,
            },
            mtime_ms,
            attrs,
            fence,
        )
        .map_err(|error| to_errno(&error))
    }

    /// Writes one version of the file at `rel`, keeping why it failed: a store that cannot take the
    /// content says why rather than as a bare `EIO`.
    fn apply_local_version(
        &self,
        rel: &Path,
        source: super::VersionSource<'_>,
        mtime_ms: u64,
        attrs: PosixAttrs,
        fence: Option<VersionFence>,
    ) -> std::io::Result<()> {
        let code = crate::errno::error;
        let _writes = tracing::trace_span!("folder.version").entered();
        let components = self.tree_components(rel).map_err(code)?;
        let Some((name, parents)) = components.split_last() else {
            return Err(code(EISDIR));
        };
        let workspace = self.hydrator.native_workspace(rel);
        // Where the path's folders all stand, the folder and the name in it are found in one
        // look; otherwise they are made below, as a capture of the path makes them.
        let resolved = self.resolve_in_folders(parents, name);
        let existing = match resolved {
            Some((_, found)) => found.map(|(ino, _)| ino),
            None => self.ino_at(&components),
        };
        self.admit_as(
            None,
            existing,
            if existing.is_some() {
                fs_protocol::file_action::verbs::WRITE
            } else {
                fs_protocol::file_action::verbs::NEW_FILE
            },
        )
        .map_err(code)?;
        let (parent, found) = if let Some(resolved) = resolved {
            resolved
        } else {
            let parent = self.ensure_dir_components(parents).map_err(code)?;
            (parent, self.lookup_kind(parent, name))
        };
        let ino = match found {
            Some((ino, FileType::RegularFile)) => ino,
            Some((_, FileType::Directory)) => {
                self.remove_subtree(parent, name).map_err(code)?;
                return self
                    .create_local_file(parent, name, source, mtime_ms, attrs, fence, workspace);
            }
            Some(_) => return Err(code(libc::EINVAL)),
            None => {
                return self
                    .create_local_file(parent, name, source, mtime_ms, attrs, fence, workspace);
            }
        };
        self.set_posix(ino, attrs, false).map_err(code)?;
        self.commit_version_at(ino, source, mtime_ms, fence, workspace)
    }

    /// A new file is published with its content as its first version and its attributes in the same
    /// changeset. A version written under a lease starts empty, so its content carries the tenancy.
    fn create_local_file(
        &self,
        parent: u64,
        name: &[u8],
        source: super::VersionSource<'_>,
        mtime_ms: u64,
        attrs: PosixAttrs,
        fence: Option<VersionFence>,
        workspace: Option<collab_types::WorkspaceId>,
    ) -> std::io::Result<()> {
        let code = crate::errno::error;
        if fence.is_some() {
            let ino = self
                .create_empty_file_stamped(parent, name, mtime_ms)
                .map_err(code)?;
            self.publish();
            self.set_posix(ino, attrs, false).map_err(code)?;
            return self.commit_version_at(ino, source, mtime_ms, fence, workspace);
        }
        let (stored, _) = self.store_version_blocking(source, None, workspace)?;
        let (hash, byte_len) = stored.map_or((None, 0), |(hash, len)| (Some(hash), len));
        let ino = self
            .create_file_stamped(parent, name, mtime_ms, hash, byte_len)
            .map_err(code)?;
        self.publish();
        // A record made now has no attributes of its own yet, so it stands at the default ones:
        // only other attributes are written.
        if attrs == PosixAttrs::default_for(false) {
            return Ok(());
        }
        self.set_posix(ino, attrs, false).map_err(code)
    }

    /// Applies a locally captured removal. Removing a path that is already gone succeeds: the change it
    /// describes holds.
    pub fn apply_local_remove(&self, rel: &Path) -> Result<(), i32> {
        let components = self.tree_components(rel)?;
        let Some((name, parents)) = components.split_last() else {
            return Err(libc::EBUSY);
        };
        let mut parent = ROOT_INO;
        for segment in parents {
            match self.lookup_kind(parent, segment) {
                Some((ino, FileType::Directory)) => parent = ino,
                _ => return Ok(()),
            }
        }
        let found = self.lookup_kind(parent, name);
        if let Some((ino, _)) = found {
            self.admit_as(None, Some(ino), fs_protocol::file_action::verbs::TRASH)?;
        }
        match found {
            None => Ok(()),
            Some((_, FileType::Directory)) => self.remove_subtree(parent, name),
            Some(_) => match self.delete_named(parent, name, false) {
                Err(ENOENT) => Ok(()),
                other => other,
            },
        }
    }

    /// Applies a locally captured rename of `from` to `to`: the record keeps its identity, so its
    /// history, access and every reference to it follow, and a directory brings its subtree. A record
    /// already at `to` is replaced as `rename(2)` replaces it, in one signed transaction.
    ///
    /// `ENOENT` when `from` is not a record here. The caller falls back to a removal and a creation,
    /// which loses identity but never content.
    pub fn apply_local_move(&self, from: &Path, to: &Path) -> Result<(), i32> {
        let source = self.tree_components(from)?;
        let target = self.tree_components(to)?;
        let (Some((name, parents)), Some((new_name, new_parents))) =
            (source.split_last(), target.split_last())
        else {
            return Err(libc::EBUSY);
        };
        if target.starts_with(&source) {
            return Err(libc::EINVAL);
        }
        let parent = self.ino_at(parents).ok_or(ENOENT)?;
        let Some((ino, _)) = self.lookup_kind(parent, name) else {
            return Err(ENOENT);
        };
        self.check_existing_name(parent, name)?;
        self.admit_as(None, Some(ino), fs_protocol::file_action::verbs::MOVE)?;
        let new_parent = self.ensure_dir_components(new_parents)?;
        self.check_new_name(new_parent, new_name)?;
        self.rename_named(parent, name, new_parent, new_name)?;
        self.publish();
        Ok(())
    }

    /// Removes a directory and everything below it, deepest first, each as its own signed delete.
    fn remove_subtree(&self, parent: u64, name: &[u8]) -> Result<(), i32> {
        let Some((ino, kind)) = self.lookup_kind(parent, name) else {
            return Ok(());
        };
        self.check_existing_name(parent, name)?;
        if kind != FileType::Directory {
            return Err(ENOTDIR);
        }
        let children = self.ns().readdir(ino).unwrap_or_default();
        for (_, child_kind, child) in children {
            let child = child.as_bytes();
            if child == b"." || child == b".." {
                continue;
            }
            if child_kind == FileType::Directory {
                self.remove_subtree(ino, child)?;
            } else {
                match self.delete_named(ino, child, false) {
                    Ok(()) | Err(ENOENT) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        match self.delete_named(parent, name, true) {
            Ok(()) | Err(ENOENT) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Changes to the native mount's filtered view independent of file edits.
    pub(crate) fn file_policy_revisions(&self) -> Option<tokio::sync::watch::Receiver<u64>> {
        self.enforcement
            .as_ref()
            .map(|(policy, _)| policy.subscribe_revision())
    }

    /// Every file and directory this mount may read, parents before children. Taken while no changeset
    /// is being applied, so it holds each changeset entirely or not at all.
    pub fn tree_snapshot(&self) -> Vec<TreeEntry> {
        let mut out = Vec::new();
        let mut stack: Vec<(u64, Vec<Vec<u8>>)> = vec![(ROOT_INO, Vec::new())];
        while let Some((dir, prefix)) = stack.pop() {
            let entries = self.visible_entries(dir).unwrap_or_default();
            for (ino, kind, name) in entries {
                let name = match listed(name.as_bytes()) {
                    Listed::Entry(name) => name,
                    // The directory's own links (`.`, `..`) are how a listing
                    // reaches it and its parent, not entries of it.
                    Listed::Link => continue,
                    Listed::Unprojectable => {
                        tracing::warn!(
                            target: "tilo_fs::native",
                            ino,
                            "not projecting an entry whose name is not one path component",
                        );
                        continue;
                    }
                };
                let mut path = prefix.clone();
                path.push(name.to_vec());
                let (hash, size, mtime_ms, known, record, posix, lease) = {
                    let ns = self.ns();
                    let (attr, hash) = ns.attr_and_hash(ino).unzip();
                    let mtime_ms = attr
                        .as_ref()
                        .and_then(|a| a.mtime.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
                    let known = true;
                    (
                        hash.flatten(),
                        attr.map_or(0, |a| a.size),
                        mtime_ms,
                        known,
                        ns.document_id_for(ino),
                        posix_of(&ns, ino, kind == FileType::Directory),
                        lease_of(&ns, ino),
                    )
                };
                let dir_entry = kind == FileType::Directory;
                out.push(TreeEntry {
                    path: path.clone(),
                    dir: dir_entry,
                    hash,
                    size,
                    mtime_ms,
                    known,
                    record,
                    posix,
                    lease: lease.0,
                    fence: lease.1,
                    fence_holder: lease.2,
                });
                if dir_entry {
                    stack.push((ino, path));
                }
            }
        }
        out
    }

    /// Publishes `device`'s changeset mark ([`crate::namespace::ChangesetMark`]).
    pub fn put_changeset_mark(&self, device: [u8; 32], mark: &crate::namespace::ChangesetMark) {
        {
            let mut ns = self.ns();
            if !ns.put_changeset_mark(device, mark) {
                return;
            }
        }
        self.publish();
    }

    pub fn changeset_marks(&self) -> Vec<([u8; 32], crate::namespace::ChangesetMark)> {
        self.ns().changeset_marks()
    }

    /// Runs `apply` (a changeset's worth of the path-level operations above) as one changeset, made
    /// durable at once: content is synced once rather than once per file, and the durability hook
    /// persists the namespace that places its files. Nothing is announced until both are on disk.
    pub fn changeset<T>(&self, apply: impl FnOnce() -> T) -> T {
        self.changeset_open.store(true, Ordering::Release);
        let store = std::sync::Arc::clone(&self.hydrator.store);
        store.defer_sync();
        let value = apply();
        if let Err(error) = self.hydrator.block_on(store.end_deferred_sync()) {
            eprintln!("content stays pending: {error:#}");
        }
        let durable = true;
        if durable
            && let Some(hook) = self.durability_hook.get()
            && let Err(error) = hook()
        {
            eprintln!("the namespace placing the changeset stays pending: {error}");
        }
        self.changeset_open.store(false, Ordering::Release);
        if durable {
            self.announce();
        }
        // Not durable yet: the next changeset announces these with its own,
        // once both are on disk.
        value
    }

    /// [`crate::hydration::Hydrator::key_run`] for this mount's workspace content: `apply` seals
    /// and opens files under one fetch of each workspace's keys. Answers whether they moved while
    /// it ran, so what it sealed must be sealed again.
    pub fn key_run<T>(&self, apply: impl FnOnce() -> T) -> (T, bool) {
        self.hydrator.key_run(apply)
    }

    /// Makes the content of the files at `paths` local, many at a time, so the reads that follow
    /// find it here rather than each waiting on the network in turn. What cannot be had now is
    /// left to the read of it, which says why.
    pub fn fetch_paths<'a>(&self, paths: impl IntoIterator<Item = &'a Path>) {
        /// Files fetched at once: enough to keep a slow route busy, few enough that the first
        /// of them arrive while the rest are asked for.
        const AT_ONCE: usize = 32;
        let wanted: Vec<Hash> = paths
            .into_iter()
            .filter_map(|rel| {
                let ino = self.ino_at(&self.tree_components(rel).ok()?)?;
                self.check_access(ino, Access::Read).ok()?;
                if self.stage(ino).is_some() {
                    return None;
                }
                self.ns().hash_for(ino)
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let hydrator = &self.hydrator;
        self.hydrator
            .block_on(futures_util::StreamExt::for_each_concurrent(
                futures_util::stream::iter(wanted),
                AT_ONCE,
                |hash| async move {
                    let _ = hydrator
                        .hydrate_range(hash, 0, u64::MAX, crate::hydration::Priority::Foreground)
                        .await;
                },
            ));
    }

    /// Makes every new version of the file at `rel` fail with `errno`, or none when `None`.
    #[cfg(test)]
    pub(crate) fn fail_versions_at(&self, rel: &Path, errno: Option<i32>) {
        let ino = self
            .tree_components(rel)
            .ok()
            .and_then(|components| self.ino_at(&components))
            .expect("the file is in the tree");
        *self.commit_fault.lock().unwrap() = errno.map(|errno| (ino, errno));
    }

    pub fn record_clock_ms() -> u64 {
        now_ms()
    }

    /// The folder at `parents` and what `name` in it is, looked up under one hold of the
    /// namespace; `None` when one of `parents` is missing or not a folder.
    fn resolve_in_folders(
        &self,
        parents: &[Vec<u8>],
        name: &[u8],
    ) -> Option<(u64, Option<(u64, FileType)>)> {
        let mut ns = self.ns();
        let mut parent = ROOT_INO;
        for folder in parents {
            match ns.lookup_kind(parent, folder)? {
                (ino, FileType::Directory) => parent = ino,
                _ => return None,
            }
        }
        let found = ns.lookup_kind(parent, name);
        drop(ns);
        Some((parent, found))
    }

    fn ino_at(&self, components: &[Vec<u8>]) -> Option<u64> {
        let mut cur = ROOT_INO;
        for name in components {
            cur = self.lookup_kind(cur, name)?.0;
        }
        Some(cur)
    }

    /// The record protocol's current state of one path.
    pub fn entry_at(&self, rel: &Path) -> Option<TreeEntry> {
        let components = self.tree_components(rel).ok()?;
        let ino = self.ino_at(&components)?;
        if !self.ino_in_view(ino) {
            return None;
        }
        let ns = self.ns();
        let (attr, hash) = ns.attr_and_hash(ino)?;
        let mtime_ms = attr
            .mtime
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let known = true;
        Some(TreeEntry {
            path: components,
            dir: attr.kind == FileType::Directory,
            hash,
            size: attr.size,
            mtime_ms,
            known,
            record: ns.document_id_for(ino),
            posix: posix_of(&ns, ino, attr.kind == FileType::Directory),
            lease: lease_of(&ns, ino).0,
            fence: lease_of(&ns, ino).1,
            fence_holder: lease_of(&ns, ino).2,
        })
    }

    /// The whole file at `rel` as a reader of the mount sees it, hydrated first when it is not
    /// local.
    pub fn read_path(&self, rel: &Path) -> Result<Vec<u8>, i32> {
        let components = self.tree_components(rel)?;
        let ino = self.ino_at(&components).ok_or(ENOENT)?;
        self.check_access(ino, Access::Read)?;
        let attr = self.ns().getattr(ino);
        if attr.is_some_and(|attr| attr.kind == FileType::Directory) {
            return Err(EISDIR);
        }
        self.read_full_blocking(ino).map_err(|e| to_errno(&e))
    }

    /// Up to `len` bytes of the file at `rel` from `offset`, as [`Self::read_path`] reads it; only that
    /// range is hydrated.
    pub fn read_path_range(&self, rel: &Path, offset: u64, len: u64) -> Result<Vec<u8>, i32> {
        let components = self.tree_components(rel)?;
        let ino = self.ino_at(&components).ok_or(ENOENT)?;
        // One namespace lock for the inode's kind and content.
        let view = self.inode_view(ino, false).ok_or(ENOENT)?;
        self.check_view_access(&view, Access::Read)?;
        if view.attr.kind == FileType::Directory {
            return Err(EISDIR);
        }
        if let Some(stage) = self.stage(ino) {
            return self
                .read_stage_blocking(&stage, offset, len)
                .map_err(|e| to_errno(&e));
        }
        let Some(hash) = view.hash else {
            return Ok(Vec::new());
        };
        self.hydrator
            .block_on(
                self.hydrator
                    .read_scoped(hash, offset, len, self.inode_workspace(ino)),
            )
            .map_err(|_| EIO)
    }

    /// The entries of the directory at `rel`, as [`Self::tree_snapshot`]
    /// describes them.
    pub fn list_path(&self, rel: &Path) -> Result<Vec<TreeEntry>, i32> {
        let components = self.tree_components(rel)?;
        let ino = self.ino_at(&components).ok_or(ENOENT)?;
        if !self.ino_in_view(ino) {
            return Err(ENOENT);
        }
        if self.lookup_kind_of(ino) != Some(FileType::Directory) {
            return Err(ENOTDIR);
        }
        let entries = self.visible_entries(ino).unwrap_or_default();
        Ok(entries
            .into_iter()
            .filter(|(_, _, name)| name != "." && name != "..")
            .filter_map(|(_, _, name)| {
                self.entry_at(&rel.join(crate::node::host_name(name.as_bytes())))
            })
            .collect())
    }

    fn lookup_kind_of(&self, ino: u64) -> Option<FileType> {
        self.ns().getattr(ino).map(|attr| attr.kind)
    }

    /// Writes the file at `snapshot` (immutable while this runs) as the whole file at `rel`, as a create
    /// or an open, write and close of the mount would ([`Self::apply_local_snapshot`]). A failure
    /// says why: the store's own reason, not only an errno.
    pub fn write_path(&self, rel: &Path, snapshot: &Path, mtime_ms: u64) -> std::io::Result<()> {
        self.apply_local_version(
            rel,
            super::VersionSource::File {
                path: snapshot,
                manifest: None,
                adopt: false,
            },
            mtime_ms,
            PosixAttrs::default_for(false),
            None,
        )
    }

    pub fn write_lease_at(&self, rel: &Path) -> Option<WriteLease> {
        let components = self.tree_components(rel).ok()?;
        let ino = self.ino_at(&components)?;
        let ns = self.ns();
        ns.write_lease(ns.document_id_for(ino)?)
    }

    pub fn lease_holder_of(&self, record: [u8; 16], epoch: u64) -> Option<[u8; 32]> {
        self.ns().lease_holder(
            fs_protocol::FileDocumentId(uuid::Uuid::from_bytes(record)),
            epoch,
        )
    }

    pub fn claim_lease_authority(&self, me: [u8; 32]) {
        {
            let mut ns = self.ns();
            if ns.lease_authority() == Some(me) || !ns.put_lease_authority(me) {
                return;
            }
        }
        self.publish();
    }

    pub fn lease_authority(&self) -> Option<[u8; 32]> {
        self.ns().lease_authority()
    }

    /// Acquires the write lease of `rel` for `me`. A live lease `me` holds is renewed; another device's
    /// live lease is `Err(Some(lease))`. A free lease comes from the workspace's lease authority when
    /// that is another device: `me` asks and waits up to `wait`, and takes the lease optimistically when
    /// none comes.
    pub fn acquire_write_lease(
        &self,
        rel: &Path,
        me: [u8; 32],
        ttl: std::time::Duration,
        wait: std::time::Duration,
    ) -> Result<(WriteLease, LeaseSource), Option<WriteLease>> {
        let components = self.tree_components(rel).map_err(|_| None)?;
        let ino = self.ino_at(&components).ok_or(None)?;
        let (record, current, authority) = {
            let ns = self.ns();
            let record = ns.document_id_for(ino).ok_or(None)?;
            (record, ns.write_lease(record), ns.lease_authority())
        };
        let now = now_ms();
        let held = current.filter(|l| l.is_live(now));
        let asks = match (held, authority) {
            (Some(l), _) if l.holder != me => return Err(Some(l)),
            // Renewal, or nobody else arbitrates.
            (Some(_), _) | (None, None) => None,
            (None, Some(a)) if a == me => None,
            (None, Some(a)) => Some(a),
        };
        let Some(_authority) = asks else {
            let granted = authority == Some(me) && held.is_none();
            return self
                .take_lease(record, me, ttl, granted)
                .map(|l| (l, LeaseSource::Local));
        };
        let nonce = tilo_clock::unix_now_ns();
        {
            let mut ns = self.ns();
            if !ns.put_lease_request(record, me, LeaseRequest { nonce }) {
                return Err(None);
            }
        }
        self.publish();
        let before = current.map_or(0, |l| l.epoch);
        let started = std::time::Instant::now();
        let answer = loop {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let lease = self.ns().write_lease(record);
            let now = now_ms();
            match lease {
                Some(l) if l.holder == me && l.granted && l.epoch > before && l.is_live(now) => {
                    break Some(Ok(l));
                }
                Some(l) if l.holder != me && l.is_live(now) => break Some(Err(l)),
                _ => {}
            }
            if started.elapsed() >= wait {
                break None;
            }
        };
        {
            let mut ns = self.ns();
            ns.remove_lease_request(record, me);
        }
        self.publish();
        match answer {
            Some(Ok(lease)) => Ok((lease, LeaseSource::Granted)),
            Some(Err(lease)) => Err(Some(lease)),
            None => self
                .take_lease(record, me, ttl, false)
                .map(|l| (l, LeaseSource::Optimistic)),
        }
    }

    /// Answers pending lease requests as the workspace's lease authority: each request for a lease
    /// nobody holds is granted with a new epoch, one at a time, so of two devices asking at once exactly
    /// one gets it. `answered` remembers requests already decided. Returns the grants.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "requests are answered one at a time under one namespace lock, so two grants cannot interleave"
    )]
    pub fn arbitrate_lease_requests(
        &self,
        ttl: std::time::Duration,
        answered: &mut std::collections::HashSet<(fs_protocol::FileDocumentId, [u8; 32], u64)>,
    ) -> Vec<(std::path::PathBuf, WriteLease)> {
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let mut granted = Vec::new();
        let granted_any = {
            let mut ns = self.ns();
            for (record, device, request) in ns.lease_requests() {
                if !answered.insert((record, device, request.nonce)) {
                    continue;
                }
                let current = ns.write_lease(record);
                let Ok(lease) = WriteLease::take(current, device, now_ms(), ttl_ms) else {
                    continue;
                };
                let lease = WriteLease {
                    granted: true,
                    ..lease
                };
                if ns.put_write_lease(record, &lease) {
                    let path = ns
                        .ino_for_document_id(record)
                        .and_then(|ino| ns.path_for(ino))
                        .map(|p| std::path::PathBuf::from(p.trim_start_matches('/')))
                        .unwrap_or_default();
                    granted.push((path, lease));
                }
            }
            !granted.is_empty()
        };
        if granted_any {
            self.publish();
        }
        granted
    }

    fn take_lease(
        &self,
        record: fs_protocol::FileDocumentId,
        me: [u8; 32],
        ttl: std::time::Duration,
        granted: bool,
    ) -> Result<WriteLease, Option<WriteLease>> {
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let taken = {
            let mut ns = self.ns();
            let current = ns.write_lease(record);
            let mut lease = WriteLease::take(current, me, now_ms(), ttl_ms).map_err(Some)?;
            if granted && current.is_none_or(|c| c.epoch != lease.epoch) {
                lease.granted = true;
            }
            if current == Some(lease) {
                return Ok(lease);
            }
            let written = ns.put_write_lease(record, &lease);
            drop(ns);
            if !written {
                return Err(None);
            }
            lease
        };
        self.publish();
        Ok(taken)
    }

    /// Takes or renews the write lease of the file at `rel` for device `me` and broadcasts the change.
    /// `Err(Some(lease))` is another device's live lease; `Err(None)` means there is no such file.
    pub fn take_write_lease(
        &self,
        rel: &Path,
        me: [u8; 32],
        ttl: std::time::Duration,
    ) -> Result<WriteLease, Option<WriteLease>> {
        let components = self.tree_components(rel).map_err(|_| None)?;
        let ino = self.ino_at(&components).ok_or(None)?;
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let taken = {
            let mut ns = self.ns();
            let record = ns.document_id_for(ino).ok_or(None)?;
            let current = ns.write_lease(record);
            let lease = WriteLease::take(current, me, now_ms(), ttl_ms).map_err(Some)?;
            if current == Some(lease) {
                return Ok(lease);
            }
            let written = ns.put_write_lease(record, &lease);
            drop(ns);
            if !written {
                return Err(None);
            }
            lease
        };
        self.publish();
        Ok(taken)
    }

    /// Releases `me`'s lease of `rel`: it keeps its holder and epoch and lapses now, so the next writer
    /// takes it with a new epoch.
    pub fn release_write_lease(&self, rel: &Path, me: [u8; 32], now: u64) {
        let Ok(components) = self.tree_components(rel) else {
            return;
        };
        let Some(ino) = self.ino_at(&components) else {
            return;
        };
        {
            let mut ns = self.ns();
            let Some(record) = ns.document_id_for(ino) else {
                return;
            };
            match ns.write_lease(record) {
                Some(lease) if lease.holder == me && lease.is_live(now) => {
                    let released = WriteLease {
                        expires_ms: now,
                        ..lease
                    };
                    if !ns.put_write_lease(record, &released) {
                        return;
                    }
                }
                _ => return,
            }
        }
        self.publish();
    }

    /// Every write lease on a file this mount can see, by path.
    pub fn write_leases_by_path(&self) -> Vec<(std::path::PathBuf, WriteLease)> {
        let leases = self.ns().write_leases();
        leases
            .into_iter()
            .filter_map(|(record, lease)| {
                let path = {
                    let ns = self.ns();
                    let ino = ns.ino_for_document_id(record)?;
                    ns.path_for(ino)?
                };
                let rel = std::path::PathBuf::from(path.trim_start_matches('/'));
                Some((rel, lease))
            })
            .collect()
    }
}

/// Whether a namespace entry's name is exactly one path component.
///
/// The native backend turns these names into real paths under the live tree, as root, and a name
/// merged from a peer's document is whatever bytes the peer wrote: a separator, a NUL or a dot-link
/// must never reach `Path::join`, or `../../etc/cron.d/x` would leave the tree and `/etc/cron.d/x`
/// would replace it.
#[derive(Debug, PartialEq, Eq)]
enum Listed<'a> {
    /// An entry of the directory, named by one path component.
    Entry(&'a [u8]),
    Link,
    /// An entry whose name is not one path component: it cannot be a file or folder anywhere else.
    Unprojectable,
}

fn listed(name: &[u8]) -> Listed<'_> {
    if name == b"." || name == b".." {
        Listed::Link
    } else if projectable_name(name) {
        Listed::Entry(name)
    } else {
        Listed::Unprojectable
    }
}

pub fn projectable_name(name: &[u8]) -> bool {
    !name.is_empty() && name != b"." && name != b".." && !name.contains(&b'/') && !name.contains(&0)
}

#[cfg(test)]
mod projectable_name_tests {
    use super::{Listed, listed, projectable_name};

    tilo_test_env::scenario! {
        fn only_plain_single_components_are_projectable_names;

        phase a_directorys_own_links_are_not_entries_nor_unprojectable_names;
        {
            assert_eq!(listed(b"."), Listed::Link);
            assert_eq!(listed(b".."), Listed::Link);
            assert_eq!(listed(b"notes.md"), Listed::Entry(b"notes.md"));
            assert_eq!(listed(b"a/b"), Listed::Unprojectable);
            assert_eq!(listed(b""), Listed::Unprojectable);
        }

        phase only_single_components_are_projected;
        {
            for name in [&b"notes.md"[..], b"..hidden", b"a b", "é.txt".as_bytes()] {
                assert!(projectable_name(name), "{name:?} is one component");
            }
            for name in [
                &b""[..],
                b".",
                b"..",
                b"../etc",
                b"../../../../etc/cron.d/x",
                b"/etc/cron.d/x",
                b"a/b",
                b"a\0b",
            ] {
                assert!(!projectable_name(name), "{name:?} must not be projected");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
