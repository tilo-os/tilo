//! The mount as the kernel is served it: [`Served`] answers every request as [`QuickFS`] does,
//! and answers the ones that name who writes (a create, an open for writing, a flush and the
//! rest) on threads of its own, off the threads that read the kernel's requests. Naming the
//! writer reads its process's table, which may wait on the very mount: a process faulting in a
//! page it maps from the folder holds its memory map while another of its threads writes. That
//! read takes as long as it takes, and only its own request waits for it; the kernel's threads
//! go on serving every other request, the fault included. A lookup, a listing's open and a
//! file's open of an app the device hosts name the process asking as well ([`Reader::Named`]),
//! and are answered there too; the person's own are answered here.

use super::*;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::sync::Condvar;

/// How long a thread answering writes waits for another before it ends.
const IDLE: Duration = Duration::from_secs(60);
/// The most threads answering at once. Past them, a request waits for the first of them free:
/// that many processes slow to read at once is a machine already stalled.
const MOST_THREADS: usize = 256;

/// A [`QuickFS`] served to the kernel ([`QuickFS::serve`]).
pub struct Served {
    fs: Arc<QuickFS>,
    answering: Arc<Answering>,
}

impl QuickFS {
    /// This mount, served to the kernel: what [`fuser::spawn_mount`] takes.
    #[must_use]
    pub fn serve(self) -> Served {
        let fs = Arc::new(self);
        Served {
            answering: Arc::new(Answering {
                fs: Arc::clone(&fs),
                jobs: Mutex::new(Jobs::default()),
                more: Condvar::new(),
                settled: Condvar::new(),
            }),
            fs,
        }
    }
}

type Job = Box<dyn FnOnce(&QuickFS) + Send>;

#[derive(Default)]
struct Jobs {
    waiting: VecDeque<Job>,
    /// Threads waiting for a request to answer.
    idle: usize,
    /// Threads answering, idle or not.
    threads: usize,
    /// Requests being answered.
    running: usize,
}

/// The threads answering requests that name who writes: one for each request waiting, up to
/// [`MOST_THREADS`], so no request waits for another's process.
struct Answering {
    fs: Arc<QuickFS>,
    jobs: Mutex<Jobs>,
    more: Condvar,
    /// Signalled when nothing is waiting or being answered.
    settled: Condvar,
}

impl Answering {
    fn answer(self: &Arc<Self>, job: impl FnOnce(&QuickFS) + Send + 'static) {
        let mut jobs = self.jobs.lock_recover();
        jobs.waiting.push_back(Box::new(job));
        if jobs.waiting.len() <= jobs.idle || jobs.threads >= MOST_THREADS {
            self.more.notify_one();
            return;
        }
        jobs.threads = jobs.threads.saturating_add(1);
        drop(jobs);
        let answering = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("fs-answer".into())
            .spawn(move || answering.run());
        if let Err(error) = started {
            // No thread to spare: this one answers, as the kernel's thread would have.
            tracing::warn!(%error, "a request that names its writer is answered on the kernel's thread");
            let job = {
                let mut jobs = self.jobs.lock_recover();
                jobs.threads = jobs.threads.saturating_sub(1);
                let job = jobs.waiting.pop_front();
                if job.is_some() {
                    jobs.running = jobs.running.saturating_add(1);
                }
                job
            };
            if let Some(job) = job {
                self.answered(job);
            }
        }
    }

    /// Answer `job`, counted as running, and say when nothing is left.
    fn answered(&self, job: Job) {
        job(&self.fs);
        let mut jobs = self.jobs.lock_recover();
        jobs.running = jobs.running.saturating_sub(1);
        if jobs.running == 0 && jobs.waiting.is_empty() {
            self.settled.notify_all();
        }
    }

    fn run(&self) {
        let mut jobs = self.jobs.lock_recover();
        loop {
            if let Some(job) = jobs.waiting.pop_front() {
                jobs.running = jobs.running.saturating_add(1);
                drop(jobs);
                self.answered(job);
                jobs = self.jobs.lock_recover();
                continue;
            }
            jobs.idle = jobs.idle.saturating_add(1);
            let (held, waited) = self
                .more
                .wait_timeout(jobs, IDLE)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            jobs = held;
            jobs.idle = jobs.idle.saturating_sub(1);
            if waited.timed_out() && jobs.waiting.is_empty() {
                jobs.threads = jobs.threads.saturating_sub(1);
                drop(jobs);
                return;
            }
        }
    }

    /// Wait until every request handed over is answered: what they wrote is then the mount's
    /// to keep as it goes.
    fn settle(&self) {
        let mut jobs = self.jobs.lock_recover();
        while jobs.running > 0 || !jobs.waiting.is_empty() {
            jobs = self
                .settled
                .wait(jobs)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        drop(jobs);
    }
}

impl Filesystem for Served {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> Result<(), io::Error> {
        self.fs.negotiate(config);
        Ok(())
    }

    fn lookup(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let req = Asker::from(req);
        let reader = self.fs.reader_for(req.uid());
        if reader != Reader::Named {
            self.fs.lookup_as(req, reader, parent, name, reply);
            return;
        }
        only_its_account!(self.fs, req, reply);
        let name = name.to_os_string();
        self.answering
            .answer(move |fs| fs.lookup_as(req, reader, parent, &name, reply));
    }

    fn getattr(&self, req: &Request, ino: INodeNo, fh: Option<FileHandle>, reply: ReplyAttr) {
        // An app the device hosts is named before it is told anything, which reads its
        // process: that is answered off the kernel's threads, as its other requests are.
        if self.fs.apps_uid() != Some(req.uid()) {
            self.fs.getattr(req, ino, fh, reply);
            return;
        }
        let req = Asker::from(req);
        self.answering.answer(
            move |fs| match fs.getattr_request(req, ino.0, fh.map(|fh| fh.0)) {
                Ok(attr) => reply.attr(&fs.attr_ttl(TTL), &attr),
                Err(errno) => reply.error(to_errno(errno)),
            },
        );
    }

    fn releasedir(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        flags: OpenFlags,
        reply: ReplyEmpty,
    ) {
        self.fs.releasedir(req, ino, fh, flags, reply);
    }

    fn opendir(&self, req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let req = Asker::from(req);
        let reader = self.fs.reader_for(req.uid());
        if reader != Reader::Named {
            self.fs.opendir_as(req, reader, ino, reply);
            return;
        }
        only_its_account!(self.fs, req, reply);
        self.answering
            .answer(move |fs| fs.opendir_as(req, reader, ino, reply));
    }

    fn readdir(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        reply: ReplyDirectory,
    ) {
        self.fs.readdir(req, ino, fh, offset, reply);
    }

    fn readdirplus(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        reply: ReplyDirectoryPlus,
    ) {
        self.fs.readdirplus(req, ino, fh, offset, reply);
    }

    fn open(&self, req: &Request, ino: INodeNo, flags: OpenFlags, reply: ReplyOpen) {
        // A read the person's own access decides names no one: it is answered here, without
        // waiting for anyone's process.
        let req = Asker::from(req);
        let reader = self.fs.reader_for(req.uid());
        if reader != Reader::Named && matches!(flags.acc_mode(), OpenAccMode::O_RDONLY) {
            self.fs.open_as(req, reader, ino, flags, reply);
            return;
        }
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        self.answering
            .answer(move |fs| fs.open_as(req, reader, ino, flags, reply));
    }

    fn read(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        flags: OpenFlags,
        lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        self.fs
            .read(req, ino, fh, offset, size, flags, lock_owner, reply);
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
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        let name = name.to_os_string();
        self.answering
            .answer(move |fs| fs.create_as(req, parent, &name, mode, umask, flags, reply));
    }

    fn write(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        write_flags: WriteFlags,
        flags: OpenFlags,
        lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        self.fs.write(
            req,
            ino,
            fh,
            offset,
            data,
            write_flags,
            flags,
            lock_owner,
            reply,
        );
    }

    fn flush(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        self.answering
            .answer(move |fs| fs.flush_as(req, ino, fh, lock_owner, reply));
    }

    fn fsync(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        datasync: bool,
        reply: ReplyEmpty,
    ) {
        let req = Asker::from(req);
        self.answering
            .answer(move |fs| fs.fsync_as(req, ino, fh, datasync, reply));
    }

    fn fsyncdir(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        datasync: bool,
        reply: ReplyEmpty,
    ) {
        self.fs.fsyncdir(req, ino, fh, datasync, reply);
    }

    fn release(
        &self,
        req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        flags: OpenFlags,
        lock_owner: Option<LockOwner>,
        flush: bool,
        reply: ReplyEmpty,
    ) {
        self.fs
            .release(req, ino, fh, flags, lock_owner, flush, reply);
    }

    fn destroy(&mut self) {
        self.answering.settle();
        self.fs.wind_down();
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
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        self.answering.answer(move |fs| {
            fs.setattr_as(
                req, ino, mode, uid, gid, size, atime, mtime, ctime, fh, crtime, chgtime, bkuptime,
                flags, reply,
            );
        });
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
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        let name = name.to_os_string();
        self.answering
            .answer(move |fs| fs.mkdir_as(req, parent, &name, mode, umask, reply));
    }

    fn unlink(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        let name = name.to_os_string();
        self.answering
            .answer(move |fs| fs.unlink_as(req, parent, &name, reply));
    }

    fn rmdir(&self, req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        let name = name.to_os_string();
        self.answering
            .answer(move |fs| fs.rmdir_as(req, parent, &name, reply));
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
        // Another account is refused here, before anything is queued for it.
        only_its_account!(self.fs, req, reply);
        let req = Asker::from(req);
        let name = name.to_os_string();
        let newname = newname.to_os_string();
        self.answering
            .answer(move |fs| fs.rename_as(req, parent, &name, newparent, &newname, flags, reply));
    }

    fn setxattr(
        &self,
        req: &Request,
        ino: INodeNo,
        name: &OsStr,
        value: &[u8],
        flags: i32,
        position: u32,
        reply: ReplyEmpty,
    ) {
        self.fs
            .setxattr(req, ino, name, value, flags, position, reply);
    }

    fn getxattr(&self, req: &Request, ino: INodeNo, name: &OsStr, size: u32, reply: ReplyXattr) {
        self.fs.getxattr(req, ino, name, size, reply);
    }

    fn listxattr(&self, req: &Request, ino: INodeNo, size: u32, reply: ReplyXattr) {
        self.fs.listxattr(req, ino, size, reply);
    }
}
