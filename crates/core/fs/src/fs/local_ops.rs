//! Path-level write operations on [`QuickFS`] used by FUSE (`set_mode`) and direct store writes
//! (`apply_local_dir`, `write_path`).

use std::path::Path;

use super::{Access, EIO, EISDIR, ENOENT, ENOTDIR, FileType, QuickFS};
use crate::namespace::{PosixAttrs, ROOT_INO, VersionFence};

impl QuickFS {
    fn lookup_kind(&self, parent: u64, name: &[u8]) -> Option<(u64, FileType)> {
        self.ns().lookup_kind(parent, name)
    }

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
        let components = self.tree_components(rel)?;
        if components.is_empty() {
            return Ok(());
        }
        let within = self.deepest_folder(&components);
        self.admit_within(
            None,
            (None, Some(within)),
            fs_protocol::file_action::verbs::NEW_FOLDER,
        )?;
        let ino = self.ensure_dir_components(&components)?;
        self.set_posix(ino, PosixAttrs::default_for(true), true)
    }

    /// The deepest folder on `components` that is there: where the first of the rest is made,
    /// and the folders a Deny on writing holds that off from.
    fn deepest_folder(&self, components: &[Vec<u8>]) -> u64 {
        let mut at = ROOT_INO;
        for name in components {
            match self.lookup_kind(at, name) {
                Some((ino, FileType::Directory)) => at = ino,
                _ => break,
            }
        }
        at
    }

    /// Give `ino` the permission bits of `mode`, as `chmod` and a create's mode do.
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
        let resolved = self.resolve_in_folders(parents, name);
        let existing = match resolved {
            Some((_, found)) => found.map(|(ino, _)| ino),
            None => self.ino_at(&components),
        };
        let within = resolved.map_or_else(|| self.deepest_folder(parents), |(parent, _)| parent);
        self.admit_within(
            None,
            (existing, Some(within)),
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

    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the file creation parameters passed from apply_local_version"
    )]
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
        if attrs == PosixAttrs::default_for(false) {
            return Ok(());
        }
        self.set_posix(ino, attrs, false).map_err(code)
    }

    /// Applies a locally captured file version with content `data`.
    pub fn apply_local_file(&self, rel: &Path, data: &[u8], mtime_ms: u64) -> Result<(), i32> {
        self.apply_local_version(
            rel,
            super::VersionSource::Bytes(data),
            mtime_ms,
            PosixAttrs::default_for(false),
            None,
        )
        .map_err(|error| crate::errno::code(&error))
    }

    /// Reads the whole file at `rel`.
    pub fn read_path(&self, rel: &Path) -> Result<Vec<u8>, i32> {
        let components = self.tree_components(rel)?;
        let ino = self.ino_at(&components).ok_or(ENOENT)?;
        self.check_access(ino, Access::Read)?;
        let attr = self.ns().getattr(ino);
        if attr.is_some_and(|attr| attr.kind == FileType::Directory) {
            return Err(EISDIR);
        }
        self.read_full_blocking(ino)
            .map_err(|e| crate::errno::code(&e))
    }

    /// Reads up to `len` bytes of the file at `rel` starting at `offset`.
    pub fn read_path_range(&self, rel: &Path, offset: u64, len: u64) -> Result<Vec<u8>, i32> {
        let components = self.tree_components(rel)?;
        let ino = self.ino_at(&components).ok_or(ENOENT)?;
        let view = self.inode_view(ino, false).ok_or(ENOENT)?;
        self.check_view_access(&view, Access::Read)?;
        if view.attr.kind == FileType::Directory {
            return Err(EISDIR);
        }
        if let Some(stage) = self.stage(ino) {
            return self
                .read_stage_blocking(&stage, offset, len)
                .map_err(|e| crate::errno::code(&e));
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

    /// Writes the file at `snapshot` as the whole file at `rel`.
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
}
