//! What the mount answers: the FUSE requests a workspace folder serves, each one admitted for
//! the process that asked, carried out on this mount's tree and store, and replied to.

use super::*;
use std::os::unix::ffi::OsStrExt as _;

/// Answer `reply` with `EACCES` and return unless the process `req` names is of the one account
/// this mount answers ([`QuickFS::answers`]). Every request a person's process makes asks it;
/// the ones the kernel may send with no process behind them (`read`, `write`, `readdir`, `fsync`,
/// `release`, as libfuse and fuser exempt them from their own owner check) go through a handle
/// an asking request opened.
///
/// The apps the device's app host runs pass here too ([`QuickFS::answers_apps`]): each request
/// that reaches a file by name, or changes one, is then named for the app its launch is.
macro_rules! only_its_account {
    ($fs:expr, $req:expr, $reply:expr) => {
        if let Err(errno) = $fs.answers_apps($req.uid()) {
            $reply.error(to_errno(errno));
            return;
        }
    };
}

/// [`only_its_account`] for a request no app is named for: the person's account alone.
macro_rules! only_the_person {
    ($fs:expr, $req:expr, $reply:expr) => {
        if let Err(errno) = $fs.answers($req.uid()) {
            $reply.error(to_errno(errno));
            return;
        }
    };
}

impl Filesystem for QuickFS {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> Result<(), io::Error> {
        self.negotiate(config);
        Ok(())
    }

    /// Resolve one name in a directory. Namespace lookup and view evaluation run on every call in
    /// the same order, so a nonexistent name and a name hidden by the view cost the same work and
    /// return the same `ENOENT`.
    fn lookup(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        self.lookup_as(Asker::from(req), self.reader(), parent, name, reply);
    }

    fn getattr(&self, req: &Request, ino: INodeNo, fh: Option<FileHandle>, reply: ReplyAttr) {
        match self.getattr_request(Asker::from(req), ino.0, fh.map(|fh| fh.0)) {
            Ok(attr) => reply.attr(&self.attr_ttl(TTL), &attr),
            Err(e) => reply.error(to_errno(e)),
        }
    }

    fn opendir(&self, req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        self.opendir_as(Asker::from(req), self.reader(), ino, reply);
    }

    fn readdir(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let (entries, listed) = match self.readdir_request(Asker::from(req), ino.0, fh.0, offset) {
            Ok(listing) => listing,
            Err(errno) => {
                reply.error(to_errno(errno));
                return;
            }
        };
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        for (i, &(e_ino, kind, ref name)) in entries.iter().enumerate().skip(skip) {
            let e_ino = listed.map_or(e_ino, |dir| self.listing_ino(dir, e_ino, name));
            let next_offset = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
            if reply.add(
                INodeNo(e_ino),
                next_offset,
                kind,
                OsStr::from_bytes(name.as_bytes()),
            ) {
                break;
            }
        }
        reply.ok();
        if let Some(dir) = listed {
            self.noted_listed(dir);
        }
    }

    /// `readdir` plus each entry's attributes, exactly as `lookup` would
    /// report them, for the same filtered view.
    fn readdirplus(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectoryPlus,
    ) {
        let _answering = self.activity.begin();
        note_request("readdirplus");
        let ino = match self.layout.node(ino.0) {
            Node::Tree(dir) => INodeNo(dir),
            folder => {
                self.device_listing_plus(req, folder, offset, reply);
                return;
            }
        };
        let entries = match self.tree_listing(Asker::from(req), ino.0, fh.0, offset) {
            Ok(entries) => entries,
            Err(errno) => {
                reply.error(to_errno(errno));
                return;
            }
        };
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        // Each page's attributes are read in one namespace pass over the entries it answers,
        // so a folder of a thousand answers pays a handful of locks rather than a thousand.
        let remaining = entries.get(skip..).unwrap_or_default();
        let mut offsets = skip..;
        'pages: for page in remaining.chunks(ATTRIBUTES_PER_PASS) {
            let attrs: Vec<Option<FileAttr>> = {
                let ns = self.ns();
                page.iter()
                    .map(|(e_ino, _, _)| ns.getattr(*e_ino))
                    .collect()
            };
            for ((&(e_ino, _, ref name), i), attr) in page.iter().zip(offsets.by_ref()).zip(attrs) {
                let Some(attr) = attr else {
                    continue;
                };
                // The tree's root is the workspace's folder: what is above it is the device's.
                let above_tree = ino.0 == crate::namespace::ROOT_INO
                    && name == ".."
                    && self.layout.served().is_some();
                let (e_ino, attr) = if above_tree {
                    (
                        layout::TREES_INO,
                        self.device_folder_attr(req, layout::TREES_INO),
                    )
                } else {
                    let attr = self.live_attr(attr, self.staged_len(e_ino));
                    (self.layout.kernel_ino(e_ino), self.presented_to(req, attr))
                };
                let ttl = self.attr_ttl(TTL);
                let next_offset = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
                if reply.add(
                    INodeNo(e_ino),
                    next_offset,
                    OsStr::from_bytes(name.as_bytes()),
                    &ttl,
                    &attr,
                    Generation(0),
                ) {
                    break 'pages;
                }
            }
        }
        reply.ok();
        self.noted_listed(ino.0);
    }

    fn releasedir(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        reply: ReplyEmpty,
    ) {
        self.releasedir_request(fh.0);
        reply.ok();
    }

    fn open(&self, req: &Request, ino: INodeNo, flags: OpenFlags, reply: ReplyOpen) {
        self.open_as(Asker::from(req), self.reader(), ino, flags, reply);
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let _answering = self.activity.begin();
        note_request("read");
        let _timing = OpTimer::new("read");
        let Node::Tree(ino) = self.layout.node(ino.0) else {
            reply.error(to_errno(EISDIR));
            return;
        };
        let ino = INodeNo(ino);
        match self.plan_read(ino.0, fh.0, offset, size) {
            ReadPlan::Error(e) => reply.error(to_errno(e)),
            ReadPlan::Buffered(buffered) => self.reply_buffered(ino.0, buffered, reply),
            ReadPlan::Local(data) => reply.data(&data),
            ReadPlan::Remote(hash, workspace) => self.reply_remote(
                ino.0,
                hash,
                workspace,
                (offset, u64::from(size)),
                flags.0 & libc::O_NONBLOCK != 0,
                reply,
            ),
        }
    }

    fn create(
        &self,
        req: &Request,
        parent: INodeNo,
        name: &OsStr,
        mode: u32,
        umask: u32,
        flags: i32,
        reply: ReplyCreate,
    ) {
        self.create_as(Asker::from(req), parent, name, mode, umask, flags, reply);
    }

    fn write(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        match self.write_request(ino.0, fh.0, offset, data) {
            Ok(written) => reply.written(written),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    fn flush(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        self.flush_as(Asker::from(req), ino, fh, lock_owner, reply);
    }

    fn fsync(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        datasync: bool,
        reply: ReplyEmpty,
    ) {
        self.fsync_as(Asker::from(req), ino, fh, datasync, reply);
    }

    /// `fsync` of a directory: the names in it survive a crash. Left unimplemented, the kernel
    /// takes the `ENOSYS` as success for every later directory sync while a rename or create
    /// stays in memory until the persister's next write.
    fn fsyncdir(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        let _answering = self.activity.begin();
        let Node::Tree(ino) = self.layout.node(ino.0) else {
            reply.ok();
            return;
        };
        let ino = INodeNo(ino);
        if !self.ino_in_view(ino.0) {
            reply.error(to_errno(ENOENT));
            return;
        }
        match self.sync_namespace() {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    fn release(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        // The kernel ignores release errors (close already returned flush's
        // result); the error is still reported for tracing.
        match self.release_request(ino.0, fh.0) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    fn destroy(&mut self) {
        self.wind_down();
    }

    #[allow(
        clippy::similar_names,
        reason = "the kernel's own names for a file's times"
    )]
    fn setattr(
        &self,
        req: &Request,
        ino: INodeNo,
        mode: Option<u32>,
        uid: Option<u32>,
        gid: Option<u32>,
        size: Option<u64>,
        atime: Option<TimeOrNow>,
        mtime: Option<TimeOrNow>,
        ctime: Option<SystemTime>,
        fh: Option<FileHandle>,
        crtime: Option<SystemTime>,
        chgtime: Option<SystemTime>,
        bkuptime: Option<SystemTime>,
        flags: Option<BsdFileFlags>,
        reply: ReplyAttr,
    ) {
        self.setattr_as(
            Asker::from(req),
            ino,
            mode,
            uid,
            gid,
            size,
            atime,
            mtime,
            ctime,
            fh,
            crtime,
            chgtime,
            bkuptime,
            flags,
            reply,
        );
    }

    fn mkdir(
        &self,
        req: &Request,
        parent: INodeNo,
        name: &OsStr,
        mode: u32,
        umask: u32,
        reply: ReplyEntry,
    ) {
        self.mkdir_as(Asker::from(req), parent, name, mode, umask, reply);
    }

    fn unlink(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.unlink_as(Asker::from(req), parent, name, reply);
    }

    fn rmdir(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        self.rmdir_as(Asker::from(req), parent, name, reply);
    }

    fn rename(
        &self,
        req: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        reply: ReplyEmpty,
    ) {
        self.rename_as(
            Asker::from(req),
            parent,
            name,
            newparent,
            newname,
            flags,
            reply,
        );
    }

    fn setxattr(
        &self,
        req: &Request,
        ino: INodeNo,
        name: &OsStr,
        value: &[u8],
        _flags: i32,
        position: u32,
        reply: ReplyEmpty,
    ) {
        only_the_person!(self, req, reply);
        let _answering = self.activity.begin();
        if position != 0 {
            reply.error(to_errno(EINVAL));
            return;
        }
        // The daemon's own change signal: it changes nothing, and is only
        // ever raised by the daemon, which alone knows the token.
        if name.to_str() == Some(tilo_files::native::CHANGE_SIGNAL_XATTR) {
            match &self.change_signal {
                Some(signal) if signal.accepts(value) => reply.ok(),
                _ => reply.error(to_errno(libc::EPERM)),
            }
            return;
        }
        let Node::Tree(ino) = self.layout.node(ino.0) else {
            reply.error(to_errno(libc::ENOTSUP));
            return;
        };
        let ino = INodeNo(ino);
        if name.to_str() == Some(fs_protocol::AVAILABILITY_CONTROL_XATTR) {
            let result = match value {
                b"retry" => self.retry_transfer(ino.0),
                b"evict" => self.free_local_space(ino.0, EvictionMode::Safe),
                b"evict-destructive" => {
                    self.free_local_space(ino.0, EvictionMode::DestructiveOverride)
                }
                _ => {
                    reply.error(to_errno(EINVAL));
                    return;
                }
            };
            match result {
                Ok(()) => reply.ok(),
                Err(errno) => reply.error(to_errno(errno)),
            }
            return;
        }
        if name.to_str() != Some(fs_protocol::PIN_XATTR) {
            reply.error(to_errno(libc::ENOTSUP));
            return;
        }
        let policy = match value {
            b"pinned" => AvailabilityPolicy::Pinned,
            b"automatic" => AvailabilityPolicy::Automatic,
            _ => {
                reply.error(to_errno(EINVAL));
                return;
            }
        };
        match self.set_pin_policy(ino.0, policy) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    /// Serve the `user.tilo.sync` extended attribute: the entry's hydration state
    /// (`local`/`projected`/`downloading`). Every other attribute name reports absent (`ENODATA`).
    #[allow(
        clippy::too_many_lines,
        reason = "one dispatch point owns the bounded collaborative extended-attribute protocol"
    )]
    fn getxattr(&self, req: &Request, ino: INodeNo, name: &OsStr, size: u32, reply: ReplyXattr) {
        // An app the device hosts is told no attribute of anything: an app reads what a file
        // holds, never its sync state or the daemon's signal.
        if self.apps_uid() == Some(req.uid()) {
            reply.error(to_errno(libc::ENODATA));
            return;
        }
        only_the_person!(self, req, reply);
        let _answering = self.activity.begin();
        let ino = match self.layout.node(ino.0) {
            Node::Tree(ino) => INodeNo(ino),
            // The device's folders carry the change signal alone.
            _ if name.to_str() == Some(tilo_files::native::CHANGE_SIGNAL_XATTR) => {
                match self
                    .change_signal
                    .as_ref()
                    .and_then(|signal| signal.answer())
                {
                    Some(live) => reply_xattr_bytes(reply, live, size),
                    None => reply.error(to_errno(libc::ENODATA)),
                }
                return;
            }
            _ => {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
        };
        // Outside the view the inode doesn't exist — checked before the
        // attribute name, so the sync state never reports on a hidden file.
        if !self.ino_in_view(ino.0) {
            reply.error(to_errno(ENOENT));
            return;
        }
        if name.to_str() == Some(tilo_files::native::CHANGE_SIGNAL_XATTR) {
            match self
                .change_signal
                .as_ref()
                .and_then(|signal| signal.answer())
            {
                Some(live) => reply_xattr_bytes(reply, live, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::THUMB_XATTR) {
            match self.thumbnail_for(ino.0) {
                // The kernel caps an xattr value at 64 KiB: report an oversize preview as absent so
                // the client falls back.
                Some(png) if png.len() <= crate::thumbs::MAX_XATTR_THUMB => {
                    reply_xattr_bytes(reply, &png, size);
                }
                _ => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::CONTENT_HASH_XATTR) {
            let hash = self.ns().hash_for(ino.0);
            match hash {
                Some(hash) => reply_xattr_bytes(reply, hash.as_bytes(), size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(collab_types::document::DOCUMENT_ID_XATTR) {
            let document_id = self.ns().document_id_for(ino.0);
            match document_id {
                Some(document_id) => reply_xattr_bytes(reply, document_id.0.as_bytes(), size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::METADATA_XATTR) {
            match self.metadata_projection_for(ino.0) {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::projection::DOCUMENT_INDEX_V2_XATTR) {
            if ino.0 != crate::namespace::ROOT_INO {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            // Raw-offset v2 is safe only where all records are observable.
            // ACL-constrained mounts use v3's private opaque continuations.
            if self.enforcement.is_some() {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            match self.document_index_manifest_v2() {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::projection::DOCUMENT_INDEX_V3_XATTR) {
            if ino.0 != crate::namespace::ROOT_INO || self.enforcement.is_none() {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            match self.document_index_manifest_v3() {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if let Some((revision, cursor)) = name
            .to_str()
            .and_then(|name| name.strip_prefix("user.tilo.record-index.v3."))
            .and_then(|page| page.split_once('.'))
        {
            if ino.0 != crate::namespace::ROOT_INO || self.enforcement.is_none() {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            match self.document_index_page_v3(revision, cursor) {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if let Some(document_id) = name
            .to_str()
            .and_then(|name| {
                name.strip_prefix(fs_protocol::projection::DOCUMENT_INDEX_BY_ID_XATTR_PREFIX)
            })
            .and_then(|value| uuid::Uuid::parse_str(value).ok())
            .map(fs_protocol::FileDocumentId)
        {
            if ino.0 != crate::namespace::ROOT_INO {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            match self.document_index_by_id_v2(document_id) {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if let Some((revision, offset)) = name
            .to_str()
            .and_then(|name| name.strip_prefix("user.tilo.record-index.v2."))
            .and_then(|page| page.rsplit_once('.'))
            .and_then(|(revision, offset)| {
                offset
                    .parse::<usize>()
                    .ok()
                    .map(|offset| (revision, offset))
            })
        {
            if ino.0 != crate::namespace::ROOT_INO || self.enforcement.is_some() {
                reply.error(to_errno(libc::ENODATA));
                return;
            }
            match self.document_index_page_v2(revision, offset) {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::AVAILABILITY_XATTR) {
            match self.availability_for(ino.0) {
                Some(bytes) => reply_xattr_bytes(reply, &bytes, size),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() == Some(fs_protocol::PIN_XATTR) {
            let Some(registry) = &self.availability else {
                reply.error(to_errno(libc::ENODATA));
                return;
            };
            // The policy `user.tilo.availability` reports: the file's own, or a folder's above it. The
            // registry's row for the file alone would say nothing about a file created in a pinned
            // folder until a restart registered it.
            let ancestry = document_ancestry(&mut self.ns(), ino.0);
            let policy =
                ancestry.map(|ancestry| inherited_policy(&registry.lock_recover(), &ancestry));
            match policy {
                Some(policy) => reply_xattr_bytes(
                    reply,
                    match policy {
                        AvailabilityPolicy::Pinned => b"pinned",
                        AvailabilityPolicy::Automatic => b"automatic",
                    },
                    size,
                ),
                None => reply.error(to_errno(libc::ENODATA)),
            }
            return;
        }
        if name.to_str() != Some(fs_protocol::SYNC_XATTR) {
            reply.error(to_errno(libc::ENODATA));
            return;
        }
        let Some(state) = self.sync_state_for(ino.0) else {
            reply.error(to_errno(ENOENT));
            return;
        };
        reply_xattr_bytes(reply, state.as_str().as_bytes(), size);
    }

    /// List the extended attributes on `ino`: just `user.tilo.sync` (NUL terminated), so
    /// `getfattr` and `listxattr` discover it.
    fn listxattr(&self, req: &Request, ino: INodeNo, size: u32, reply: ReplyXattr) {
        let hosted = self.apps_uid() == Some(req.uid());
        if !hosted {
            only_the_person!(self, req, reply);
        }
        let _answering = self.activity.begin();
        let (Node::Tree(ino), false) = (self.layout.node(ino.0), hosted) else {
            // The device's folders list nothing: the change signal is the daemon's alone. An app
            // the device hosts is listed no attribute of anything, as `getxattr` tells it none.
            if size == 0 {
                reply.size(0);
            } else {
                reply.data(&[]);
            }
            return;
        };
        let ino = INodeNo(ino);
        if !self.ino_in_view(ino.0) {
            reply.error(to_errno(ENOENT));
            return;
        }
        let (exists, name) = {
            let ns = self.ns();
            let exists = ns.getattr(ino.0).is_some();
            let name = ns
                .path_for(ino.0)
                .and_then(|p| p.rsplit('/').next().map(std::string::ToString::to_string));
            drop(ns);
            (exists, name)
        };
        if !exists {
            reply.error(to_errno(ENOENT));
            return;
        }
        let mut buf = Vec::with_capacity(fs_protocol::SYNC_XATTR.len().saturating_add(1));
        buf.extend_from_slice(fs_protocol::SYNC_XATTR.as_bytes());
        buf.push(0);
        // Cheap extension check, no generation: a `getxattr` of it may still be `ENODATA` while the
        // content is not local yet.
        let previewable = self.thumbs.is_some()
            && name.as_deref().is_some_and(|n| {
                thumbnail::category_for_path(std::path::Path::new(n)).has_preview()
            });
        if previewable {
            buf.extend_from_slice(fs_protocol::THUMB_XATTR.as_bytes());
            buf.push(0);
        }
        if self.ns().hash_for(ino.0).is_some() {
            buf.extend_from_slice(fs_protocol::CONTENT_HASH_XATTR.as_bytes());
            buf.push(0);
        }
        if self.ns().document_id_for(ino.0).is_some() {
            buf.extend_from_slice(collab_types::document::DOCUMENT_ID_XATTR.as_bytes());
            buf.push(0);
        }
        if self.metadata_projection_for(ino.0).is_some() {
            buf.extend_from_slice(fs_protocol::METADATA_XATTR.as_bytes());
            buf.push(0);
        }
        if ino.0 == crate::namespace::ROOT_INO {
            buf.extend_from_slice(fs_protocol::projection::DOCUMENT_INDEX_V2_XATTR.as_bytes());
            buf.push(0);
        }
        if self.availability.is_some() {
            buf.extend_from_slice(fs_protocol::AVAILABILITY_XATTR.as_bytes());
            buf.push(0);
            buf.extend_from_slice(fs_protocol::PIN_XATTR.as_bytes());
            buf.push(0);
            buf.extend_from_slice(fs_protocol::AVAILABILITY_CONTROL_XATTR.as_bytes());
            buf.push(0);
        }

        if size == 0 {
            reply.size(u32::try_from(buf.len()).unwrap_or(u32::MAX));
        } else if (size as usize) < buf.len() {
            reply.error(to_errno(libc::ERANGE));
        } else {
            reply.data(&buf);
        }
    }
}

/// The requests that name who writes, answered for an [`Asker`] rather than the kernel's
/// request itself, so [`QuickFS::serve`] can answer them off the threads that read the kernel's.
impl QuickFS {
    /// What this mount asks of the kernel as it starts.
    pub(crate) fn negotiate(&self, config: &mut KernelConfig) {
        let _ = config.set_max_readahead(1024 * 1024);
        // Every directory operation takes the namespace lock, so the kernel
        // need not serialise lookups/creates per directory for us.
        let _ = config.add_capabilities(InitFlags::FUSE_PARALLEL_DIROPS);
        // `readdirplus` answers a listing and its attributes in one round
        // trip (`ls -l`, file managers); the kernel picks it adaptively.
        let _ = config
            .add_capabilities(InitFlags::FUSE_DO_READDIRPLUS | InitFlags::FUSE_READDIRPLUS_AUTO);
        // Writeback caching stays off: with it the kernel owns `i_size` and mtime and ignores the
        // sizes this daemon reports, so a remote edit that changes a file's length would not
        // become visible without explicit invalidation.
        if let Some(passthrough) = &self.passthrough {
            match (
                config.add_capabilities(InitFlags::FUSE_PASSTHROUGH),
                config.set_max_stack_depth(1),
            ) {
                (Ok(()), Ok(_)) => passthrough.kernel_ready.store(true, Ordering::Release),
                _ => eprintln!("FUSE passthrough is not offered by this kernel; serving reads"),
            }
        }
    }

    /// What this mount keeps as it goes.
    pub(crate) fn wind_down(&self) {
        self.persist_all_buffers();
        // What the window had not synced yet is on disk once the mount is gone.
        let _ = self.sync_namespace();
    }

    pub(crate) fn lookup_as(
        &self,
        req: Asker,
        reader: Reader,
        parent: INodeNo,
        name: &OsStr,
        reply: ReplyEntry,
    ) {
        match self.looked_up(req, reader, parent.0, name.as_bytes()) {
            Ok((attr, ttl)) => {
                reply.entry_with_ttls(&self.attr_ttl(ttl), &ttl, &attr, Generation(0));
            }
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    pub(crate) fn opendir_as(&self, req: Asker, reader: Reader, ino: INodeNo, reply: ReplyOpen) {
        match self.opened_dir(req, reader, ino.0) {
            Ok(handle) => reply.opened(FileHandle(handle), FopenFlags::empty()),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    pub(crate) fn open_as(
        &self,
        req: Asker,
        reader: Reader,
        ino: INodeNo,
        flags: OpenFlags,
        reply: ReplyOpen,
    ) {
        let _answering = self.activity.begin();
        let (ino, handle, _writer) = match self.opened(req, reader, ino.0, flags) {
            Ok(opened) => opened,
            Err(errno) => {
                reply.error(to_errno(errno));
                return;
            }
        };
        let ino = INodeNo(ino);
        let cache = self.open_cache_flags(ino.0);
        if flags.acc_mode() == OpenAccMode::O_RDONLY
            && let Some(backing) = self.passthrough_backing(ino.0)
        {
            match reply.open_backing(&backing) {
                Ok(id) => {
                    reply.opened_passthrough(FileHandle(handle), cache, &id);
                    if let Some(passthrough) = &self.passthrough {
                        passthrough.hold(handle, id, backing);
                    }
                    self.predict_after_open(ino.0);
                    return;
                }
                Err(error) => {
                    if let Some(passthrough) = &self.passthrough {
                        passthrough.disable(&error);
                    }
                }
            }
        }
        reply.opened(FileHandle(handle), cache);
        self.predict_after_open(ino.0);
    }
    pub(crate) fn create_as(
        &self,
        req: Asker,
        parent: INodeNo,
        name: &OsStr,
        mode: u32,
        umask: u32,
        flags: i32,
        reply: ReplyCreate,
    ) {
        only_its_account!(self, req, reply);
        match self.create_request(req, parent.0, name.as_bytes(), mode & !umask, flags) {
            Ok((attr, handle)) => reply.created(
                &self.attr_ttl(TTL),
                &self.presented_to(req, attr),
                Generation(0),
                FileHandle(handle),
                self.open_cache_flags(attr.ino.0),
            ),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }
    pub(crate) fn flush_as(
        &self,
        req: Asker,
        ino: INodeNo,
        _fh: FileHandle,
        _lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        only_its_account!(self, req, reply);
        match self.flush_request(req, ino.0) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }
    pub(crate) fn fsync_as(
        &self,
        req: Asker,
        ino: INodeNo,
        _fh: FileHandle,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        match self.fsync_request(req, ino.0) {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }

    pub(crate) fn fsync_request(&self, req: Asker, ino: u64) -> Result<(), i32> {
        let _answering = self.activity.begin();
        let Node::Tree(ino) = self.layout.node(ino) else {
            return Ok(());
        };
        // Preserve the account and request time across the worker queue, as
        // flush does. The thread id alone may already belong to another writer.
        let _writer = self.note_writer(req)?;
        self.fsync_inode(ino)
    }

    #[allow(
        clippy::similar_names,
        clippy::too_many_arguments,
        reason = "the kernel's own request, with its own names for a file's times"
    )]
    pub(crate) fn setattr_as(
        &self,
        req: Asker,
        ino: INodeNo,
        mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        _fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<BsdFileFlags>,
        reply: ReplyAttr,
    ) {
        only_its_account!(self, req, reply);
        let _answering = self.activity.begin();
        let Node::Tree(ino) = self.layout.node(ino.0) else {
            reply.error(to_errno(EROFS));
            return;
        };
        let ino = INodeNo(ino);
        let _writer = if size.is_some() || mode.is_some() {
            match self.admit_writer(req, Some(ino.0), fs_protocol::file_action::verbs::WRITE) {
                Ok(writer) => Some(writer),
                Err(errno) => {
                    reply.error(to_errno(errno));
                    return;
                }
            }
        } else {
            None
        };
        // Truncation is a write; everything else here is ignored anyway, but a `setattr` on
        // something outside the view must not describe it, so the visibility check runs regardless.
        if !self.ino_in_view(ino.0) {
            reply.error(to_errno(ENOENT));
            return;
        }
        if (size.is_some() || mode.is_some())
            && let Err(e) = self.check_access(ino.0, Access::Write)
        {
            reply.error(to_errno(e));
            return;
        }
        // A mode is the record's, as on any Linux file system: a checkout's scripts stay
        // executable. Setuid never replicates, and owner and times are ignored.
        if let Some(mode) = mode
            && let Err(errno) = self.set_mode(ino.0, mode)
        {
            reply.error(to_errno(errno));
            return;
        }
        // Truncation never reads the bytes it drops: a stage only changes its length, and an
        // unopened file commits the kept prefix.
        if let Some(new_size) = size
            && let Err(errno) = self.truncate_inode(ino.0, new_size)
        {
            reply.error(to_errno(errno));
            return;
        }

        match self.presented_attr(ino.0) {
            Some((attr, ttl)) => reply.attr(&self.attr_ttl(ttl), &self.presented_to(req, attr)),
            None => reply.error(to_errno(ENOENT)),
        }
    }
    pub(crate) fn mkdir_as(
        &self,
        req: Asker,
        parent: INodeNo,
        name: &OsStr,
        mode: u32,
        umask: u32,
        reply: ReplyEntry,
    ) {
        only_its_account!(self, req, reply);
        match self.mkdir_request(req, parent.0, name.as_bytes(), mode & !umask) {
            Ok(attr) => reply.entry_with_ttls(
                &self.attr_ttl(TTL),
                &TTL,
                &self.presented_to(req, attr),
                Generation(0),
            ),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }
    pub(crate) fn unlink_as(&self, req: Asker, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        only_its_account!(self, req, reply);
        let _answering = self.activity.begin();
        let Node::Tree(parent) = self.layout.node(parent.0) else {
            reply.error(to_errno(EROFS));
            return;
        };
        let parent = INodeNo(parent);
        let _writer = match self.admit_named(
            req,
            parent.0,
            name.as_bytes(),
            fs_protocol::file_action::verbs::TRASH,
        ) {
            Ok(writer) => writer,
            Err(errno) => {
                reply.error(to_errno(errno));
                return;
            }
        };
        self.remove_entry(parent, name, false, reply);
    }
    pub(crate) fn rmdir_as(&self, req: Asker, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        only_its_account!(self, req, reply);
        let _answering = self.activity.begin();
        let Node::Tree(parent) = self.layout.node(parent.0) else {
            reply.error(to_errno(EROFS));
            return;
        };
        let parent = INodeNo(parent);
        let _writer = match self.admit_named(
            req,
            parent.0,
            name.as_bytes(),
            fs_protocol::file_action::verbs::TRASH,
        ) {
            Ok(writer) => writer,
            Err(errno) => {
                reply.error(to_errno(errno));
                return;
            }
        };
        self.remove_entry(parent, name, true, reply);
    }
    pub(crate) fn rename_as(
        &self,
        req: Asker,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        reply: ReplyEmpty,
    ) {
        #[cfg(target_os = "linux")]
        let (unsupported_flags, noreplace) = (
            flags.difference(RenameFlags::RENAME_NOREPLACE),
            flags.contains(RenameFlags::RENAME_NOREPLACE),
        );
        #[cfg(not(target_os = "linux"))]
        let (unsupported_flags, noreplace) = (flags, false);
        let renamed = if unsupported_flags.is_empty() {
            self.rename_request(
                req,
                (parent.0, name.as_bytes()),
                (newparent.0, newname.as_bytes()),
                noreplace,
            )
        } else {
            self.answers_apps(req.uid()).and(Err(libc::ENOTSUP))
        };
        match renamed {
            Ok(()) => reply.ok(),
            Err(errno) => reply.error(to_errno(errno)),
        }
    }
}

/// The requests a program's writes into a mounted folder make, as the mount answers them: each
/// FUSE callback above is the kernel's way in to one of these, and anything that writes as `cp`
/// into the folder does (a measurement of the mount, say) goes through the same steps. Inodes are
/// the kernel's, and `pid` is the process that asked.
impl QuickFS {
    /// Whether this mount answers a request of a process of the account `uid`: only the account
    /// whose files these are ([`Self::account`]). Root and the system's service accounts are no
    /// such account, and a mount that names root as its owner answers nobody. A mount naming no
    /// owner answers the account serving it, root too when root serves it for itself.
    ///
    /// # Errors
    /// `EACCES` for any other account.
    pub fn answers(&self, uid: u32) -> Result<(), i32> {
        if self.account() == Some(uid) {
            Ok(())
        } else {
            Err(libc::EACCES)
        }
    }

    /// `rename` of `name` in the folder `parent` to `newname` in the folder `newparent`, refused
    /// where `newname` is taken there when `no_replace`.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn rename_request(
        &self,
        caller: impl Into<Caller>,
        (parent, name): (u64, &[u8]),
        (newparent, newname): (u64, &[u8]),
        no_replace: bool,
    ) -> Result<(), i32> {
        let caller = caller.into();
        if let Some(uid) = caller.uid {
            self.answers_apps(uid)?;
        }
        let _answering = self.activity.begin();
        let (Node::Tree(parent), Node::Tree(newparent)) =
            (self.layout.node(parent), self.layout.node(newparent))
        else {
            return Err(EROFS);
        };
        // The destination is decided as the source is: a Deny on writing the folder it goes
        // into, or on what it takes the place of, holds the move off. Its note is let go first,
        // so the source's is the one this request writes under.
        drop(self.admit_named(
            caller,
            newparent,
            newname,
            fs_protocol::file_action::verbs::MOVE,
        )?);
        // The move is the source's, and reaches the folder it goes into and the file it
        // replaces there, if any.
        let (moved, replaced) = {
            let mut ns = self.ns();
            (ns.lookup(parent, name), ns.lookup(newparent, newname))
        };
        let made = if moved.is_some_and(|attr| attr.kind == FileType::Directory) {
            fs_protocol::file_action::verbs::NEW_FOLDER
        } else {
            fs_protocol::file_action::verbs::NEW_FILE
        };
        let mut reaches = vec![(Some(newparent), made)];
        if let Some(replaced) = &replaced {
            reaches.push((Some(replaced.ino.0), fs_protocol::file_action::verbs::TRASH));
        }
        let _writer = self.admit_writer_within(
            caller,
            (moved.map(|attr| attr.ino.0), Some(parent)),
            fs_protocol::file_action::verbs::MOVE,
            &reaches,
        )?;
        if no_replace && self.ns().lookup(newparent, newname).is_some() {
            return Err(EEXIST);
        }
        // Both ends: the source a writable name in the view, the destination a writable new name
        // in a directory in the view.
        self.check_existing_name(parent, name)
            .and_then(|()| self.check_new_name(newparent, newname))?;
        self.rename_named(parent, name, newparent, newname)?;
        self.publish();
        Ok(())
    }

    /// [`Self::answers`], and the account the device's app host runs apps as
    /// ([`Self::with_hosted_apps`]): a request of it is then answered only for the app its
    /// launch is named as, decided by that app's grant ([`Self::reads`], [`Self::writing`]).
    ///
    /// # Errors
    /// `EACCES` for any other account.
    pub fn answers_apps(&self, uid: u32) -> Result<(), i32> {
        if self.apps_uid() == Some(uid) {
            Ok(())
        } else {
            self.answers(uid)
        }
    }

    /// `lookup` of `name` in the folder `parent`: the entry's attributes as the asker is shown
    /// them, and how long the kernel may keep them.
    ///
    /// # Errors
    /// The errno the request is answered with: `ENOENT` for a name the asker finds nothing at.
    pub fn lookup_request(
        &self,
        caller: Asker,
        parent: u64,
        name: &[u8],
    ) -> Result<(FileAttr, Duration), i32> {
        self.looked_up(caller, self.reader_for(caller.uid()), parent, name)
    }

    fn looked_up(
        &self,
        caller: Asker,
        reader: Reader,
        parent: u64,
        name: &[u8],
    ) -> Result<(FileAttr, Duration), i32> {
        self.answers_apps(caller.uid())?;
        let _answering = self.activity.begin();
        note_request("lookup");
        let (attr, ttl) = match self.layout.node(parent) {
            Node::Tree(parent) => self
                .lookup_entry(parent, name)
                .map(|(attr, ttl)| (self.presented_to(caller, attr), ttl)),
            folder => self.device_entry(caller, folder, name),
        }
        .ok_or(ENOENT)?;
        // An app refused what the name is finds nothing there.
        match self.layout.node(attr.ino.0) {
            Node::Tree(found) => {
                self.reads(caller, reader, found)?;
            }
            _ => self.named_if_hosted(caller)?,
        }
        Ok((attr, ttl))
    }

    /// `opendir` of the folder `ino`, before its listing is read through the handle it opens.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn opendir_request(&self, caller: Asker, ino: u64) -> Result<u64, i32> {
        self.opened_dir(caller, self.reader_for(caller.uid()), ino)
    }

    /// What `opendir` of `ino` opens: the handle its listing is read through.
    fn opened_dir(&self, caller: Asker, reader: Reader, ino: u64) -> Result<u64, i32> {
        self.answers_apps(caller.uid())?;
        let app = if let Node::Tree(ino) = self.layout.node(ino) {
            self.reads(caller, reader, ino)?
        } else {
            self.named_if_hosted(caller)?;
            None
        };
        // A listing an app opens lists what that app may read: its handle names the app.
        Ok(app.map_or(0, |app| {
            let handle = self.next_file_handle.fetch_add(1, Ordering::Relaxed);
            self.app_listings.lock_recover().insert(handle, app);
            handle
        }))
    }

    /// `releasedir` of the listing open by `fh`.
    pub fn releasedir_request(&self, fh: u64) {
        self.app_listings.lock_recover().remove(&fh);
    }

    /// `getattr` of `ino`, through the handle `fh` when the kernel names one: its attributes
    /// as the asker is shown them.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn getattr_request(
        &self,
        caller: Asker,
        ino: u64,
        fh: Option<u64>,
    ) -> Result<FileAttr, i32> {
        self.answers_apps(caller.uid())?;
        let _answering = self.activity.begin();
        note_request("getattr");
        // An app is told of what its grant lets it read, and a process of the apps' account no
        // launch names of nothing.
        if let Node::Tree(ino) = self.layout.node(ino) {
            let reader = self.reader_for(caller.uid());
            if reader != Reader::Person {
                self.reads(caller, reader, ino)?;
            }
            self.attr_for_request(ino, fh)
                .map(|attr| self.presented_to(caller, attr))
        } else {
            self.named_if_hosted(caller)?;
            Ok(self.device_folder_attr(caller, ino))
        }
    }

    /// `readdir` of the folder `ino` through the handle `fh` its `opendir` opened, from
    /// `offset`: the entries the kernel is answered, the folder's own and its parent's included,
    /// and the tree's folder that was listed, when one was.
    ///
    /// # Errors
    /// The errno the request is answered with.
    #[allow(
        clippy::type_complexity,
        reason = "the kernel's listing: each entry's inode, kind and name"
    )]
    pub fn readdir_request(
        &self,
        caller: Asker,
        ino: u64,
        fh: u64,
        offset: u64,
    ) -> Result<
        (
            Arc<Vec<(u64, FileType, fs_protocol::FileNameV1)>>,
            Option<u64>,
        ),
        i32,
    > {
        let _answering = self.activity.begin();
        note_request("readdir");
        match self.layout.node(ino) {
            Node::Tree(dir) => {
                let entries = self.tree_listing(caller, dir, fh, offset)?;
                Ok((entries, Some(dir)))
            }
            folder => Ok((Arc::new(self.device_listing(folder)), None)),
        }
    }

    /// The entries of the tree's folder `dir` a listing through the handle `fh` answers from
    /// `offset`. Entries outside the view simply aren't in the folder; offsets index what the
    /// asker can see, so paging never has a gap.
    fn tree_listing(
        &self,
        caller: Asker,
        dir: u64,
        fh: u64,
        offset: u64,
    ) -> Result<super::listing::Listing, i32> {
        self.answers_apps(caller.uid())?;
        if !self.ino_in_view(dir) {
            return Err(ENOENT);
        }
        let entries = self.listing_page(dir, offset).ok_or(ENOTDIR)?;
        Ok(self.listed_for(fh, entries))
    }

    /// Note that the tree's folder `dir` was listed: what watches it and what predicts reads.
    fn noted_listed(&self, dir: u64) {
        if let Some(signal) = &self.change_signal {
            signal.note_listed(dir);
        }
        self.heuristics.on_readdir(dir);
    }

    /// `open` of the file `ino` with `flags`: the handle it is open by.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn open_request(&self, caller: Asker, ino: u64, flags: i32) -> Result<u64, i32> {
        let _answering = self.activity.begin();
        self.opened(caller, self.reader_for(caller.uid()), ino, OpenFlags(flags))
            .map(|(_, handle, _)| handle)
    }

    /// What `open` of `ino` with `flags` makes before it is answered: the tree's inode, the handle
    /// and, for one that writes, who writes through it while the open is answered.
    fn opened(
        &self,
        req: Asker,
        reader: Reader,
        ino: u64,
        flags: OpenFlags,
    ) -> Result<(u64, u64, Option<WriterNote>), i32> {
        self.answers_apps(req.uid())?;
        note_request("open");
        let Node::Tree(ino) = self.layout.node(ino) else {
            return Err(EISDIR);
        };
        // Whatever the mode, an open reads what it opens, or may.
        self.reads(req, reader, ino)?;
        let writer = if matches!(flags.acc_mode(), OpenAccMode::O_RDONLY) {
            None
        } else {
            Some(self.admit_writer(req, Some(ino), fs_protocol::file_action::verbs::WRITE)?)
        };
        let opened_path = {
            let ns = self.ns();
            ns.getattr(ino).and_then(|_| ns.path_for(ino))
        };
        let opened_path = opened_path.ok_or(ENOENT)?;
        // Requires the identity to hold the access the open mode implies.
        // Outside the view ⇒ `ENOENT`; in the view but not writable ⇒
        // `EROFS`, so opening for writing falls back to read-only.
        for access in required_accesses(flags.acc_mode()) {
            self.check_path(&opened_path, *access)?;
        }
        let handle = self.next_file_handle.fetch_add(1, Ordering::Relaxed);
        self.open_file_handles.lock_recover().insert(
            handle,
            OpenFileHandleState {
                ino,
                opened_path,
                writable: matches!(
                    flags.acc_mode(),
                    OpenAccMode::O_WRONLY | OpenAccMode::O_RDWR
                ),
                append: flags.0 & libc::O_APPEND != 0,
            },
        );
        Ok((ino, handle, writer))
    }

    /// `mkdir` of `name` in the folder `parent`, with the permission bits `mode` (the umask
    /// already applied): the new folder's attributes.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn mkdir_request(
        &self,
        caller: impl Into<Caller>,
        parent: u64,
        name: &[u8],
        mode: u32,
    ) -> Result<FileAttr, i32> {
        let _answering = self.activity.begin();
        note_request("mkdir");
        let _timing = OpTimer::new("mkdir");
        let Node::Tree(parent) = self.layout.node(parent) else {
            return Err(EROFS);
        };
        let _writer =
            self.admit_new(caller, parent, fs_protocol::file_action::verbs::NEW_FOLDER)?;
        self.check_new_name(parent, name)?;
        let ino = self.create_empty_dir(parent, name)?;
        self.set_mode(ino, mode)?;
        let attr = self.ns().getattr(ino).ok_or(EIO)?;
        self.publish();
        Ok(attr)
    }

    /// `create` of the file `name` in the folder `parent`, with the permission bits `mode` (the
    /// umask already applied), opened with `flags`: the new file's attributes and the handle it
    /// is open by.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn create_request(
        &self,
        caller: impl Into<Caller>,
        parent: u64,
        name: &[u8],
        mode: u32,
        flags: i32,
    ) -> Result<(FileAttr, u64), i32> {
        let _answering = self.activity.begin();
        note_request("create");
        let _timing = OpTimer::new("create");
        let Node::Tree(parent) = self.layout.node(parent) else {
            return Err(EROFS);
        };
        let admits = tracing::trace_span!("folder.admit").entered();
        let writer = self.admit_new(caller, parent, fs_protocol::file_action::verbs::NEW_FILE)?;
        self.check_new_name(parent, name)?;
        drop(admits);
        let (_, attr, opened_path) = self.create_for_write(parent, name, mode)?;
        self.publish();
        drop(writer);
        let handle = self.next_file_handle.fetch_add(1, Ordering::Relaxed);
        if let Some(opened_path) = opened_path {
            self.open_file_handles.lock_recover().insert(
                handle,
                OpenFileHandleState {
                    ino: attr.ino.0,
                    opened_path,
                    writable: true,
                    append: flags & libc::O_APPEND != 0,
                },
            );
        }
        Ok((attr, handle))
    }

    /// `write` of `data` at `offset` through the handle `fh` of `ino`: how many bytes it took.
    ///
    /// # Errors
    /// The errno the request is answered with.
    pub fn write_request(&self, ino: u64, fh: u64, offset: u64, data: &[u8]) -> Result<u32, i32> {
        let _answering = self.activity.begin();
        note_request("write");
        let _timing = OpTimer::new("write");
        let Node::Tree(ino) = self.layout.node(ino) else {
            return Err(EISDIR);
        };
        self.check_open_handle_access(ino, FileHandle(fh), Access::Write)?;
        self.write_handle(ino, fh, offset, data)
    }

    /// `flush` of `ino`, as each `close` of a descriptor of it asks: its written bytes become its
    /// version.
    ///
    /// # Errors
    /// The errno the request is answered with: what `close` returns.
    pub fn flush_request(&self, caller: impl Into<Caller>, ino: u64) -> Result<(), i32> {
        let _answering = self.activity.begin();
        note_request("flush");
        let _timing = OpTimer::new("flush");
        let Node::Tree(ino) = self.layout.node(ino) else {
            return Ok(());
        };
        let _writer = self.note_writer(caller)?;
        let flushed = tracing::trace_span!("folder.flush").in_scope(|| self.flush_inode(ino));
        // A file created and closed with nothing written is kept as the close answers.
        self.keep_held();
        flushed
    }

    /// `release` of the handle `fh` of `ino`, once no descriptor holds it.
    ///
    /// # Errors
    /// The errno the request is answered with, which the kernel does not pass on.
    pub fn release_request(&self, ino: u64, fh: u64) -> Result<(), i32> {
        let _answering = self.activity.begin();
        note_request("release");
        let _timing = OpTimer::new("release");
        let Node::Tree(ino) = self.layout.node(ino) else {
            return Ok(());
        };
        if let Some(passthrough) = &self.passthrough {
            passthrough.release(fh);
        }
        let released =
            tracing::trace_span!("folder.release").in_scope(|| self.release_handle(ino, fh));
        self.keep_held();
        released
    }
}

impl QuickFS {
    /// `readdirplus` of the device's folder `folder`: its entries, each with the attributes
    /// `lookup` answers for it.
    fn device_listing_plus(
        &self,
        req: &Request,
        folder: Node,
        offset: u64,
        mut reply: ReplyDirectoryPlus,
    ) {
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        let ttl = self.attr_ttl(TTL);
        for (i, (kernel, _, name)) in self
            .device_listing(folder)
            .into_iter()
            .enumerate()
            .skip(skip)
        {
            let attr = match self.layout.node(kernel) {
                Node::Tree(tree) => self
                    .presented_attr(tree)
                    .map(|(attr, _)| self.presented_to(req, attr)),
                _ => Some(self.device_folder_attr(req, kernel)),
            };
            let Some(attr) = attr else {
                continue;
            };
            let next_offset = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
            if reply.add(
                INodeNo(kernel),
                next_offset,
                OsStr::from_bytes(name.as_bytes()),
                &ttl,
                &attr,
                Generation(0),
            ) {
                break;
            }
        }
        reply.ok();
    }

    /// What `lookup` answers for `name` in the device's folder `folder`.
    fn device_entry(&self, req: Asker, folder: Node, name: &[u8]) -> Option<(FileAttr, Duration)> {
        let child = self.device_child(folder, name)?;
        match self.layout.node(child) {
            Node::Tree(tree) => self
                .presented_attr(tree)
                .map(|(attr, ttl)| (self.presented_to(req, attr), ttl)),
            _ => Some((self.device_folder_attr(req, child), TTL)),
        }
    }
}
