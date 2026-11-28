//! ush's shell on the Tilo side: a [`Host`] that reaches nothing but the
//! environment it runs for.
//!
//! The interpreter ([`ush_shell`]) touches nothing itself; this host decides
//! what its calls mean, and every one of them goes through Tilo:
//!
//! - **Reads** (`ls`, `cat`, `grep`, a `<` redirect) are asked of the
//!   environment's grants first, with the same check every grant of an
//!   environment is asked with ([`tilo_environment::files::permits`], which
//!   is `decide_capability`). A path no grant covers is refused before
//!   anything is read, and so is one a symbolic link leads out of a grant:
//!   the question is asked of the path as written and of the file it reaches.
//! - **Writes** are the environment's actions, all of them: the file
//!   commands (`cp`, `mv`, `rm`, …) and a redirect alike. `> file` is the
//!   record's `write`, `>> file` its `append`, each checked against the
//!   grants by the verb, recorded in History and undone from there. The
//!   writes of one command line carry its [`Run`], so History groups them as
//!   one. A redirect of any size is one action: past
//!   [`MAX_TEXT_BYTES`](tilo_environment::files::MAX_TEXT_BYTES), what the
//!   command writes is streamed into the environment's content store
//!   ([`Environment::keep`]) and the action names it by reference.
//! - **A WebAssembly tool** of the environment's ([`Tools`], tier 2) runs here,
//!   in this host, with no Linux underneath ([`ush_wasi`]): its reads are this
//!   host's reads under the grants, and the files it writes, makes, removes or
//!   renames are the environment's actions, of the command line's run.
//! - **A program** that is none of the shell's own goes to [`Programs`]: the
//!   place that can run it (a Linux guest for the session, tier 3). This host
//!   never starts a process itself. As part of one of the shell's jobs, the
//!   place stops, continues and ends it with the job; Tab completes the
//!   names of the programs the place has.
//! - **At the prompt**, the line editor's terminal (raw keys, its width) and
//!   Ctrl+Z are the place's ([`Place`]); the person's history is the
//!   place's when it holds the record, else the line editor asks the app
//!   showing the session.
//!
//! Nothing here assumes Linux. Where the granted files are ([`Files`]), how
//! actions reach the record ([`Environment`]), where programs run
//! ([`Programs`]) and what the place offers besides (a clock, Ctrl-C:
//! [`Place`]) are the caller's, so the same host runs on a device, on a
//! workspace's host, or in a browser. [`NativeFiles`] reads files through
//! the standard library, for a place that has them on disk.

mod native;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tilo_environment::files::{
    AppendFileOp, FileAction, MAX_TEXT_BYTES, WriteOp, anchored, cli, normalize, permits,
    permits_in, ungranted,
};
use tilo_permissions::caps::Access;
pub use tilo_permissions::caps::CapOverride;
use ush_shell::jobs::Job;
use ush_shell::{
    DirEntry, FileCall, HistoryQuery, Host, Metadata, Output, Program, Run, Stdio, WriteMode,
};

pub use native::NativeFiles;

pub trait Environment: Send + Sync {
    fn grants(&self) -> Vec<CapOverride>;

    /// Invoke `action` on the record as part of `run`: checked against its
    /// grants, recorded in its History, and carried out.
    fn act(&self, action: FileAction, run: Option<&Run>) -> Result<Acted, String>;

    /// Start keeping content in the environment's content store, for an
    /// action to name by reference: what is written to the answer is
    /// streamed there, whatever its size, and [`Keeping::finish`] says what
    /// it was kept as.
    ///
    /// # Errors
    ///
    /// The store could not be written to.
    fn keep(&self) -> io::Result<Box<dyn Keeping>>;
}

pub trait Keeping: Write + Send {
    /// Everything was written: the content as kept.
    ///
    /// # Errors
    ///
    /// The store could not keep it.
    fn finish(self: Box<Self>) -> io::Result<Kept>;
}

pub struct Kept {
    /// Its hash (BLAKE3, lower-case hex): what an action names it by.
    pub hash: String,
    /// What keeps the content from being collected until the action that
    /// names it is recorded: dropped after that.
    pub hold: Option<Box<dyn Send>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acted {
    /// The record entry History undoes.
    pub entry: Option<String>,
    pub operations: usize,
}

/// Where the granted files are read from. Asked only about paths the grants
/// already allow.
pub trait Files: Send + Sync {
    fn metadata(&self, path: &Path) -> io::Result<Metadata>;
    fn symlink_metadata(&self, path: &Path) -> io::Result<Metadata>;
    fn read_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>>;
    fn open_read(&self, path: &Path) -> io::Result<Box<dyn Read + Send>>;
    fn read_link(&self, path: &Path) -> io::Result<PathBuf>;
    /// `path` with every symbolic link in it followed: the file a read
    /// would reach.
    fn resolve(&self, path: &Path) -> io::Result<PathBuf>;
}

/// Where programs that are not the shell's own run.
pub trait Programs: Send + Sync {
    /// Run `argv` with `env` as its whole environment, in `cwd`, on `io`,
    /// until it ends, or until `stop` says to stop it.
    fn run(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: &Path,
        io: &Stdio,
        stop: Option<&dyn Fn() -> bool>,
    ) -> Program;

    /// [`Self::run`] as part of the shell's `job`: the place attaches to
    /// the job what stops, continues and ends the program
    /// ([`Job::attach`]), and tells the job when the program stopped. A
    /// place that cannot signal its programs can only end them.
    fn run_in_job(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: &Path,
        io: &Stdio,
        job: &Arc<Job>,
    ) -> Program {
        self.run(argv, env, cwd, io, Some(&|| job.killed()))
    }

    /// The programs there are to run, by name, looked for along `path`:
    /// what Tab completes in a command's place.
    fn names(&self, path: &str) -> Vec<String> {
        let _ = path;
        Vec::new()
    }
}

/// The environment's WebAssembly tools (tier 2): WASI programs this host runs itself.
pub trait Tools: Send + Sync {
    /// The module of the tool called `name`, if the environment has one.
    fn module(&self, name: &str) -> Option<Arc<[u8]>>;

    /// The tools there are, by name: what Tab completes in a command's place.
    fn names(&self) -> Vec<String>;
}

/// Tools kept as files: `<name>.wasm` in any of the directories (a materialised tool package's
/// `bin`), the first that has it.
#[derive(Debug, Clone, Default)]
pub struct ToolDirs(pub Vec<PathBuf>);

/// What a tool module's file is called.
const WASM: &str = "wasm";

impl Tools for ToolDirs {
    fn module(&self, name: &str) -> Option<Arc<[u8]>> {
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return None;
        }
        self.0
            .iter()
            .find_map(|dir| std::fs::read(dir.join(name).with_extension(WASM)).ok())
            .map(Arc::from)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .0
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == WASM))
            .filter_map(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NoPrograms;

/// No place to run programs: each says which tier it would need.
impl Programs for NoPrograms {
    fn run(
        &self,
        _: &[String],
        _: &[(String, String)],
        _: &Path,
        _: &Stdio,
        _: Option<&dyn Fn() -> bool>,
    ) -> Program {
        Program::NeedsTier
    }
}

/// What the place running the shell offers besides files and programs. Each
/// has the answer of a place that offers nothing.
pub trait Place: Send + Sync {
    /// Whether the person pressed Ctrl-C.
    fn interrupted(&self) -> bool {
        false
    }

    fn clear_interrupt(&self) {}

    /// As [`ush_shell::host::Host::acts_for`].
    fn acts_for(&self, _job: Option<&str>) {}

    /// Seconds since the Unix epoch.
    fn now(&self) -> i64 {
        0
    }

    fn now_ms(&self) -> i64 {
        self.now().saturating_mul(1000)
    }

    fn utc_offset(&self, _at: i64) -> i32 {
        0
    }

    fn sleep(&self, _millis: u64) {}

    fn user_name(&self, _uid: u32) -> Option<String> {
        None
    }

    fn group_name(&self, _gid: u32) -> Option<String> {
        None
    }

    fn pid(&self) -> u32 {
        1
    }

    fn hostname(&self) -> String {
        String::from("localhost")
    }

    /// Whether the person pressed Ctrl+Z since the last call.
    fn take_suspend(&self) -> bool {
        false
    }

    /// Put the terminal in the line editor's key-at-a-time mode, or back.
    /// Answers whether there is a terminal to edit on.
    fn edit_mode(&self, on: bool) -> bool {
        let _ = on;
        false
    }

    /// The terminal's width in columns.
    fn columns(&self) -> usize {
        80
    }

    /// `terminal.history`, when this place holds the record; `None` where
    /// the app showing the session holds it.
    fn history(&self, query: &HistoryQuery) -> Option<Vec<String>> {
        let _ = query;
        None
    }

    /// The app showing the session, editing the line at the prompt as a
    /// field ([`Host::field`]).
    fn field(&self) -> Option<Arc<dyn ush_shell::field::Field>> {
        None
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Nowhere;

impl Place for Nowhere {}

struct Inner {
    environment: Arc<dyn Environment>,
    files: Arc<dyn Files>,
    programs: Arc<dyn Programs>,
    place: Arc<dyn Place>,
    /// Where a redirect that could not be written says so: the session's
    /// standard error.
    notices: Output,
    tools: std::sync::OnceLock<Arc<dyn Tools>>,
}

#[derive(Clone)]
pub struct TiloHost(Arc<Inner>);

impl TiloHost {
    /// A host for the shell of `environment`, reading its granted files from
    /// `files`, running programs in `programs`, and saying on `notices` what
    /// a redirect could not write.
    pub fn new(
        environment: Arc<dyn Environment>,
        files: Arc<dyn Files>,
        programs: Arc<dyn Programs>,
        place: Arc<dyn Place>,
        notices: Output,
    ) -> Self {
        Self(Arc::new(Inner {
            environment,
            files,
            programs,
            place,
            notices,
            tools: std::sync::OnceLock::new(),
        }))
    }

    /// The same host, running the environment's WebAssembly `tools` itself (tier 2), before any
    /// program goes to its [`Programs`]. Set once.
    #[must_use]
    pub fn with_tools(self, tools: Arc<dyn Tools>) -> Self {
        let _ = self.0.tools.set(tools);
        self
    }

    fn now(&self) -> Option<u64> {
        u64::try_from(self.0.place.now())
            .ok()
            .filter(|now| *now > 0)
    }

    /// The path a read of `path` reaches, once the grants allow both it and
    /// the path as written. With `follow`, a symbolic link at the end is
    /// followed too; without, only the directories leading to it are.
    fn readable(&self, path: &Path, follow: bool) -> io::Result<PathBuf> {
        let grants = self.0.environment.grants();
        let now = self.now();
        let written = normalize(path);
        let allowed = |path: &Path| permits(&grants, path, Access::Read, now);
        if !allowed(&written) {
            return Err(refused(path));
        }
        let reached = if follow {
            self.0.files.resolve(&written)?
        } else {
            match (written.parent(), written.file_name()) {
                (Some(parent), Some(name)) => self.0.files.resolve(parent)?.join(name),
                _ => self.0.files.resolve(&written)?,
            }
        };
        if !allowed(&reached) {
            return Err(refused(path));
        }
        Ok(reached)
    }
}

fn refused(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, ungranted(path))
}

impl Host for TiloHost {
    fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        let path = self.readable(path, true)?;
        self.0.files.metadata(&path)
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<Metadata> {
        let path = self.readable(path, false)?;
        self.0.files.symlink_metadata(&path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        let path = self.readable(path, true)?;
        self.0.files.read_dir(&path)
    }

    fn open_read(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        let path = self.readable(path, true)?;
        self.0.files.open_read(&path)
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        let path = self.readable(path, false)?;
        self.0.files.read_link(&path)
    }

    fn open_write(
        &self,
        path: &Path,
        mode: WriteMode,
        run: Option<&Run>,
    ) -> io::Result<Box<dyn Write + Send>> {
        let path = normalize(path);
        // Asked now, so a redirect outside the grants fails before its
        // command runs; the action is asked again, as a whole, when it is
        // invoked.
        if !permits_in(
            &self.0.environment.grants(),
            &path,
            Access::Write,
            self.now(),
        ) {
            return Err(refused(&path));
        }
        if mode == WriteMode::CreateNew && self.0.files.symlink_metadata(&path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "cannot overwrite existing file",
            ));
        }
        Ok(Box::new(Redirect {
            host: self.clone(),
            path,
            mode,
            run: run.cloned(),
            bytes: Vec::new(),
            keeping: None,
        }))
    }

    fn file_action(&self, call: &FileCall<'_>) -> i32 {
        let mut out = OutputWriter(call.io.stdout.clone());
        let mut err = OutputWriter(call.io.stderr.clone());
        let Some(tool) = cli::Tool::of(call.name) else {
            let _ = writeln!(err, "{}: not one of the environment's actions", call.name);
            return 1;
        };
        let (json, args) = cli::take_json(call.args);
        let action = match cli::parse(tool, &args) {
            Ok(action) => anchored(action, call.cwd),
            Err(error) => {
                return cli::answer_refused(
                    &mut out,
                    &mut err,
                    json,
                    call.name,
                    &error.to_string(),
                );
            }
        };
        let verb = action.verb();
        match self.0.environment.act(action, call.command) {
            Ok(acted) => cli::answer_done(
                &mut out,
                json,
                verb,
                acted.entry.as_deref(),
                acted.operations,
            ),
            Err(reason) => cli::answer_refused(&mut out, &mut err, json, call.name, &reason),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn tool(&self, call: &ush_shell::ToolCall<'_>) -> Option<Program> {
        let name = call.argv.first()?;
        let module = self.0.tools.get()?.module(name)?;
        let place = Arc::clone(&self.0.place);
        let stop = || (call.stop)() || place.interrupted();
        Some(ush_wasi::run(
            &module,
            Arc::new(self.clone()),
            &ush_wasi::Invocation {
                argv: call.argv,
                env: call.env,
                cwd: call.cwd,
                io: call.io,
                run: call.command,
                stop: &stop,
            },
        ))
    }

    fn program(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: &Path,
        io: &Stdio,
    ) -> Program {
        // A program in the workspace's VM is stopped the way the shell's own
        // loops are: the person's Ctrl+C, or the caller's cancel of the run.
        let place = Arc::clone(&self.0.place);
        self.0
            .programs
            .run(argv, env, cwd, io, Some(&|| place.interrupted()))
    }

    fn program_until(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: &Path,
        io: &Stdio,
        stop: &dyn Fn() -> bool,
    ) -> Program {
        self.0.programs.run(argv, env, cwd, io, Some(stop))
    }

    fn program_in_job(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: &Path,
        io: &Stdio,
        job: &Arc<Job>,
    ) -> Program {
        self.0.programs.run_in_job(argv, env, cwd, io, job)
    }

    fn take_suspend(&self) -> bool {
        self.0.place.take_suspend()
    }

    fn interrupted(&self) -> bool {
        self.0.place.interrupted()
    }

    fn clear_interrupt(&self) {
        self.0.place.clear_interrupt();
    }

    fn acts_for(&self, job: Option<&str>) {
        self.0.place.acts_for(job);
    }

    fn now(&self) -> i64 {
        self.0.place.now()
    }

    fn now_ms(&self) -> i64 {
        self.0.place.now_ms()
    }

    fn utc_offset(&self, at: i64) -> i32 {
        self.0.place.utc_offset(at)
    }

    fn sleep(&self, millis: u64) {
        self.0.place.sleep(millis);
    }

    fn user_name(&self, uid: u32) -> Option<String> {
        self.0.place.user_name(uid)
    }

    fn group_name(&self, gid: u32) -> Option<String> {
        self.0.place.group_name(gid)
    }

    fn pid(&self) -> u32 {
        self.0.place.pid()
    }

    fn hostname(&self) -> String {
        self.0.place.hostname()
    }

    fn edit_mode(&self, on: bool) -> bool {
        self.0.place.edit_mode(on)
    }

    fn columns(&self) -> usize {
        self.0.place.columns()
    }

    fn history(&self, query: &HistoryQuery) -> Option<Vec<String>> {
        self.0.place.history(query)
    }

    fn programs(&self, path: &str) -> Vec<String> {
        let mut names = self.0.programs.names(path);
        if let Some(tools) = self.0.tools.get() {
            names.extend(tools.names());
            names.sort();
            names.dedup();
        }
        names
    }

    fn field(&self) -> Option<Arc<dyn ush_shell::field::Field>> {
        self.0.place.field()
    }
}

/// A redirect's file: what the command writes becomes one action when the
/// redirect closes. Past [`MAX_TEXT_BYTES`] it streams into the content
/// store as it is written and the action names it by reference, so a
/// redirect of any size is one action.
struct Redirect {
    host: TiloHost,
    path: PathBuf,
    mode: WriteMode,
    run: Option<Run>,
    bytes: Vec<u8>,
    keeping: Option<Box<dyn Keeping>>,
}

impl Redirect {
    /// Keep what was written so far, and everything after it, in the
    /// content store.
    fn spill(&mut self) -> io::Result<&mut Box<dyn Keeping>> {
        if self.keeping.is_none() {
            let mut keeping = self.host.0.environment.keep()?;
            keeping.write_all(&self.bytes)?;
            self.bytes = Vec::new();
            self.keeping = Some(keeping);
        }
        self.keeping
            .as_mut()
            .ok_or_else(|| io::Error::other("the content store went away"))
    }

    /// The action the redirect is, for what was written, and what holds
    /// its content until the action is recorded.
    fn action(&mut self) -> Result<(FileAction, Option<Kept>), String> {
        let files = vec![self.path.clone()];
        let append = self.mode == WriteMode::Append;
        // `append` carries text: bytes that are not text go by reference.
        if append && !self.bytes.is_empty() && std::str::from_utf8(&self.bytes).is_err() {
            self.spill()
                .map_err(|e| ush_shell::commands::describe(&e))?;
        }
        if let Some(keeping) = self.keeping.take() {
            let kept = keeping
                .finish()
                .map_err(|e| ush_shell::commands::describe(&e))?;
            let hash = kept.hash.clone();
            let action = match self.mode {
                WriteMode::Truncate => FileAction::Write(WriteOp::of_content(files, hash, false)),
                WriteMode::CreateNew => FileAction::Write(WriteOp::of_content(files, hash, true)),
                WriteMode::Append => FileAction::Append(AppendFileOp {
                    files,
                    text: String::new(),
                    content: Some(hash),
                }),
            };
            return Ok((action, Some(kept)));
        }
        let bytes = std::mem::take(&mut self.bytes);
        Ok((
            match self.mode {
                WriteMode::Truncate => FileAction::Write(WriteOp::of(files, bytes, false)),
                WriteMode::CreateNew => FileAction::Write(WriteOp::of(files, bytes, true)),
                WriteMode::Append if bytes.is_empty() => FileAction::Touch(AppendFileOp {
                    files,
                    ..AppendFileOp::default()
                }),
                WriteMode::Append => FileAction::Append(AppendFileOp {
                    files,
                    text: String::from_utf8(bytes).map_err(|e| e.to_string())?,
                    content: None,
                }),
            },
            None,
        ))
    }
}

impl Write for Redirect {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.keeping.is_none() && self.bytes.len().saturating_add(buf.len()) <= MAX_TEXT_BYTES {
            self.bytes.extend_from_slice(buf);
            return Ok(buf.len());
        }
        self.spill()?.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Redirect {
    fn drop(&mut self) {
        let done = self.action().and_then(|(action, kept)| {
            let acted = self
                .host
                .0
                .environment
                .act(action, self.run.as_ref())
                .map(drop);
            // Held until the action that names the content is recorded.
            drop(kept);
            acted
        });
        if let Err(reason) = done {
            let _ = self.host.0.notices.write_str(&format!(
                "ush: {}: not written: {reason}\n",
                self.path.display()
            ));
        }
    }
}

struct OutputWriter(Output);

impl Write for OutputWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
