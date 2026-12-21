//! Who wrote to the workspace folder, from the process FUSE names on each
//! request.
//!
//! The kernel tells the filesystem which process asked for every operation.
//! That process is mapped once per (pid, start time) to the writer it acts
//! for, most specific first:
//!
//! 1. a Tilo app, by the cgroup scope its launcher started it in
//!    (`app-tilo-<app id>-<pid>.scope`);
//! 2. a command in a terminal: the person;
//! 3. a desktop app, by the desktop id of its scope (`app-<launcher>-<desktop
//!    id>-<n>.scope`, the convention desktop environments and Flatpak share);
//! 4. otherwise the person at this device.
//!
//! Only a process of the account the mount is for acts for the person at all: a process of
//! another account, one that is gone, or one whose process table entry cannot be read is
//! [`Writer::Unnamed`], whom the mount refuses.
//!
//! A writer's writes are changes of the tree that name it as their invoker
//! ([`Writer::invoker`]), for the person at this device: a Tilo app or another
//! program. It grants nothing: the device vouches for the name. A program
//! writes with the person's own access, through it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How many resolved processes are remembered.
const REMEMBERED: usize = 4096;

/// Who a process writes for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Writer {
    /// A Tilo app, by its id.
    App { id: String },
    /// Another program: a desktop app by its desktop id, named as its
    /// desktop entry names it.
    Program { id: String, name: String },
    /// The person at this device, in a terminal or otherwise.
    Person,
    /// Nobody the mount can name as acting for the person: a process of another account, or
    /// one that is gone.
    Unnamed,
}

impl Writer {
    /// Who the file actions it writes are done by, for `person`: a Tilo app or another program
    /// acting for them, or the person themselves. `None` where the mount knows no person.
    #[must_use]
    pub fn invoker(&self, person: Option<&str>) -> Option<tilo_actions::ActionInvoker> {
        // A program writes as the person through it; a Tilo app by its catalogue name; the
        // person themselves by their key, which a change to a shared workspace must carry.
        match self {
            Self::App { id } => Some(tilo_actions::ActionInvoker::admitted(&through(person, id))),
            Self::Program { id, name } => Some(
                tilo_actions::ActionInvoker::admitted(&through(person, id))
                    .named(Some(bounded(name))),
            ),
            Self::Person => person.map(|person| {
                tilo_actions::ActionInvoker::admitted(&tilo_actions::Acting::person(person))
            }),
            Self::Unnamed => None,
        }
    }
}

/// The person at this device acting through the program `id`; the program by itself while
/// the mount knows no person, which holds no grants.
fn through(person: Option<&str>, id: &str) -> tilo_actions::Acting {
    match person {
        Some(person) => tilo_actions::Acting::person(person).in_app(bounded(id)),
        None => tilo_actions::Acting::by_app(bounded(id)),
    }
}

/// Most bytes a name or session id of a writer carries.
const MAX_TEXT_BYTES: usize = 128;

/// `text` cut to [`MAX_TEXT_BYTES`], on a character boundary, with no control characters.
fn bounded(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars().filter(|c| !c.is_control()) {
        if out.len().saturating_add(character.len_utf8()) > MAX_TEXT_BYTES {
            break;
        }
        out.push(character);
    }
    out
}

/// Maps the processes FUSE names to writers, remembering each.
#[derive(Debug)]
pub struct WriterResolver {
    proc_root: PathBuf,
    /// Where desktop entries are looked up, most specific first.
    applications: Vec<PathBuf>,
    remembered: Mutex<HashMap<(u32, u64), Writer>>,
}

impl Default for WriterResolver {
    fn default() -> Self {
        Self::new(PathBuf::from("/proc"), default_application_dirs())
    }
}

impl WriterResolver {
    /// A resolver reading processes under `proc_root` and desktop entries in
    /// `applications`.
    #[must_use]
    pub fn new(proc_root: PathBuf, applications: Vec<PathBuf>) -> Self {
        Self {
            proc_root,
            applications,
            remembered: Mutex::new(HashMap::new()),
        }
    }

    /// Who the thread or process `pid` writes for (FUSE names the calling thread). With
    /// `account`, only a process of that account writes for anyone: its own account is read
    /// from its process table, for a request whose header names none. A process that is gone,
    /// or of another account, is [`Writer::Unnamed`].
    ///
    /// Reads the process table with no deadline, however long it takes: the mount resolves
    /// writers off the threads that serve the kernel ([`crate::QuickFS::serve`]), so a process
    /// slow to read (one faulting in a page from the mount) holds up only its own request.
    pub fn resolve(&self, pid: u32, account: Option<u32>) -> Writer {
        self.resolve_asked(pid, account, None)
    }

    /// [`Self::resolve`] for a request taken at `asked` (clock ticks after boot): a thread
    /// started after it is not the one that asked, but one its id was given to again, and is
    /// [`Writer::Unnamed`].
    pub fn resolve_asked(&self, pid: u32, account: Option<u32>, asked: Option<u64>) -> Writer {
        let Some((pid, stat)) = self.process(pid, account, asked) else {
            return Writer::Unnamed;
        };
        let key = (pid, stat.start);
        if let Some(known) = self
            .remembered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return known.clone();
        }
        let writer = self.find(pid, &stat);
        let mut remembered = self
            .remembered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if remembered.len() >= REMEMBERED {
            remembered.clear();
        }
        remembered.insert(key, writer.clone());
        writer
    }

    /// An app on the device's apps account has either a launch scope or a
    /// process the daemon assigned to it. Never cache an assignment: a spare
    /// starts with no app, and a launch can end while its process still runs.
    pub(crate) fn hosted(
        &self,
        thread: u32,
        uid: u32,
        asked: Option<u64>,
        assignment: impl FnOnce(u32) -> Option<String>,
    ) -> Writer {
        let Some((pid, stat)) = self.process(thread, Some(uid), asked) else {
            return Writer::Unnamed;
        };
        let Some(id) = self.app_of(pid).or_else(|| assignment(pid)) else {
            return Writer::Unnamed;
        };
        // Resolving a launch can cross a socket. Check the thread and its
        // process again before accepting the answer.
        match self.process(thread, Some(uid), asked) {
            Some((group, now)) if group == pid && now.start == stat.start => Writer::App { id },
            _ => Writer::Unnamed,
        }
    }

    fn process(&self, pid: u32, account: Option<u32>, asked: Option<u64>) -> Option<(u32, Stat)> {
        let status = self.read_proc(pid, "status")?;
        // The thread's own start: a thread started in an old process may hold a given-out id.
        let thread = asked.map(|_| self.read_proc(pid, "stat").as_deref().and_then(parse_stat));
        if let (Some(asked), Some(thread)) = (asked, &thread)
            && thread.as_ref().is_none_or(|stat| stat.start > asked)
        {
            return None;
        }
        let thread_id = pid;
        let field = |name: &str| status.lines().find_map(|line| line.strip_prefix(name));
        if let Some(account) = account {
            // The filesystem uid, last of the four: the one the kernel checks file access by.
            let uid: Option<u32> =
                field("Uid:").and_then(|uids| uids.split_whitespace().nth(3)?.parse().ok());
            if uid != Some(account) {
                return None;
            }
        }
        let pid = field("Tgid:")
            .and_then(|tgid| tgid.trim().parse().ok())
            .unwrap_or(pid);
        let stat = match thread {
            Some(Some(stat)) if pid == thread_id => Some(stat),
            _ => self.read_proc(pid, "stat").as_deref().and_then(parse_stat),
        };
        Some((pid, stat?))
    }

    /// The Tilo app the thread or process `pid` was launched as, by its scope alone: `None` for
    /// any other process, or one that is gone. Reads only its cgroup, which waits on nothing the
    /// process holds, so it is read on the threads that serve the kernel.
    #[must_use]
    pub fn app_of(&self, pid: u32) -> Option<String> {
        match scope_of(&self.read_proc(pid, "cgroup")?)? {
            Scope::Tilo(id) => Some(id),
            Scope::Desktop(_) => None,
        }
    }

    fn find(&self, pid: u32, stat: &Stat) -> Writer {
        let cgroup = self.read_proc(pid, "cgroup").unwrap_or_default();
        let scope = scope_of(&cgroup);
        if let Some(Scope::Tilo(id)) = &scope {
            return Writer::App { id: id.clone() };
        }
        if stat.tty != 0 {
            return Writer::Person;
        }
        if let Some(Scope::Desktop(id)) = scope {
            let name = self.desktop_name(&id).unwrap_or_else(|| short_name(&id));
            return Writer::Program { id, name };
        }
        Writer::Person
    }

    /// The file `name` of process `pid`, as text: `None` when there is none.
    fn read_proc(&self, pid: u32, name: &str) -> Option<String> {
        let bytes = std::fs::read(self.proc_root.join(pid.to_string()).join(name)).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The name a desktop entry gives `id`.
    fn desktop_name(&self, id: &str) -> Option<String> {
        self.applications.iter().find_map(|dir| {
            let text = std::fs::read_to_string(dir.join(format!("{id}.desktop"))).ok()?;
            let mut in_entry = false;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_entry = line == "[Desktop Entry]";
                } else if in_entry && let Some(name) = line.strip_prefix("Name=") {
                    return Some(name.trim().to_owned()).filter(|name| !name.is_empty());
                }
            }
            None
        })
    }
}

/// Clock ticks after boot now, as a process's start time in its `stat` counts them.
#[cfg(target_os = "linux")]
#[must_use]
pub fn ticks_since_boot() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a timespec for the call to fill.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &raw mut now) } != 0 {
        return u64::MAX;
    }
    let per_second = rustix::param::clock_ticks_per_second();
    let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    seconds
        .saturating_mul(per_second)
        .saturating_add(nanos.saturating_mul(per_second) / 1_000_000_000)
}

/// Only Linux supplies the /proc start ticks used to identify a FUSE caller.
/// A different clock must never make a later process appear older than the request.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub const fn ticks_since_boot() -> u64 {
    0
}

#[derive(Clone, Debug)]
struct Stat {
    tty: i64,
    /// Clock ticks after boot.
    start: u64,
}

/// `/proc/<pid>/stat`: the fields after the command's closing parenthesis
/// (a command may hold spaces and parentheses itself).
fn parse_stat(text: &str) -> Option<Stat> {
    let rest = text.get(text.rfind(')')?.checked_add(2)?..)?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the command: state(3) ppid(4) pgrp(5) session(6) tty_nr(7) … starttime(22).
    Some(Stat {
        tty: fields.get(4)?.parse().ok()?,
        start: fields.get(19)?.parse().ok()?,
    })
}

/// The app scope a process's cgroup names.
#[derive(Debug, PartialEq, Eq)]
enum Scope {
    /// A Tilo app launch: `app-tilo-<escaped id>-<pid>.scope`.
    Tilo(String),
    /// A desktop app: its desktop id.
    Desktop(String),
}

/// Launchers that put their own name before the desktop id
/// (<https://systemd.io/DESKTOP_ENVIRONMENTS>).
const LAUNCHERS: &[&str] = &[
    "gnome",
    "flatpak",
    "kde",
    "dbus",
    "xdg\\x2dautostart",
    "niri",
    "sway",
    "Hyprland",
    "cosmic",
];

fn scope_of(cgroup: &str) -> Option<Scope> {
    // The unified hierarchy's line: `0::/user.slice/…/app.slice/<unit>`.
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    path.rsplit('/').find_map(unit_scope)
}

fn unit_scope(unit: &str) -> Option<Scope> {
    let name = unit
        .strip_suffix(".scope")
        .or_else(|| unit.strip_suffix(".service"))?;
    let name = name.strip_prefix("app-")?;
    if let Some(tilo) = name.strip_prefix("tilo-") {
        let (escaped, _pid) = tilo.rsplit_once('-')?;
        return Some(Scope::Tilo(unescape(escaped)));
    }
    // `@<instance>` of a templated service, then the trailing random part.
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    let mut fields: Vec<&str> = name.split('-').collect();
    if fields.len() > 1
        && fields
            .first()
            .is_some_and(|first| LAUNCHERS.contains(first))
    {
        fields.remove(0);
    }
    if fields.len() > 1
        && fields
            .last()
            .is_some_and(|last| last.chars().all(|c| c.is_ascii_hexdigit()))
    {
        fields.pop();
    }
    let id = unescape(&fields.join("-"));
    (!id.is_empty()).then_some(Scope::Desktop(id))
}

/// A unit name's field with its `\xNN` escapes decoded.
fn unescape(escaped: &str) -> String {
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let decoded = bytes
            .get(at..at.saturating_add(4))
            .filter(|run| run.starts_with(b"\\x"))
            .and_then(|run| std::str::from_utf8(run.get(2..)?).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(decoded) = decoded {
            out.push(decoded);
            at = at.saturating_add(4);
        } else {
            out.push(byte);
            at = at.saturating_add(1);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `org.gnome.TextEditor` → `TextEditor`, when no desktop entry names it.
fn short_name(id: &str) -> String {
    id.rsplit('.').next().unwrap_or(id).to_owned()
}

/// Where desktop entries live: the user's, then the system's, Flatpak's
/// exports included.
fn default_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
    if let Some(data_home) = &data_home {
        dirs.push(data_home.join("applications"));
        dirs.push(data_home.join("flatpak/exports/share/applications"));
    }
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        dirs.push(Path::new(dir).join("applications"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
