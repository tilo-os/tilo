use super::*;
use tilo_test_env::SpawnUnderEnvLock;

/// The account every process of [`Procs`] runs as.
const ACCOUNT: u32 = 1000;

/// A process table under a temporary `/proc`.
struct Procs {
    dir: tempfile::TempDir,
}

impl Procs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("proc")).unwrap();
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("proc")
    }

    /// Process `pid`, child of `parent`, started `start` ticks after boot, with a terminal
    /// when `tty`, and the cgroup path `cgroup`.
    fn spawn(&self, pid: u32, parent: u32, start: u64, tty: bool, cgroup: &str) {
        let dir = self.root().join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let tty = if tty { 34816 } else { 0 };
        std::fs::write(
            dir.join("stat"),
            format!("{pid} (odd (name) x) S {parent} {pid} {pid} {tty} -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0"),
        )
        .unwrap();
        std::fs::write(dir.join("cgroup"), format!("0::{cgroup}\n")).unwrap();
        std::fs::write(
            dir.join("status"),
            format!("Tgid:\t{pid}\nUid:\t{ACCOUNT}\t{ACCOUNT}\t{ACCOUNT}\t{ACCOUNT}\n"),
        )
        .unwrap();
    }

    fn resolver(&self) -> WriterResolver {
        let applications = self.dir.path().join("applications");
        std::fs::create_dir_all(&applications).unwrap();
        std::fs::write(
            applications.join("org.gnome.TextEditor.desktop"),
            "[Desktop Entry]\nName=Text Editor\n[Desktop Action new]\nName=New\n",
        )
        .unwrap();
        WriterResolver::new(self.root(), vec![applications])
    }
}

tilo_test_env::scenario! {
    fn a_write_is_named_for_the_app_or_person_its_process_acts_for;

    phase apps_are_named_by_their_scope;
    {
        let procs = Procs::new();
        let slice = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        procs.spawn(600, 1, 1, false, &format!("{slice}/app-tilo-so.tilo.notes-4242.scope"));
        procs.spawn(601, 1, 1, false, &format!("{slice}/app-tilo-so.tilo.my\\x2dapp-17.scope"));
        procs.spawn(602, 1, 1, false, &format!("{slice}/app-gnome-org.gnome.TextEditor-9876.scope"));
        procs.spawn(603, 1, 1, false, &format!("{slice}/app-flatpak-org.mozilla.firefox-12345.scope"));
        procs.spawn(604, 1, 1, false, &format!("{slice}/app-org.kde.kate@abc123.service"));
        // A command in a terminal of a desktop app's scope is the person's.
        procs.spawn(605, 1, 1, true, &format!("{slice}/app-gnome-org.gnome.Ptyxis-1.scope"));
        procs.spawn(606, 1, 1, false, "/user.slice/user-1000.slice/session-2.scope");
        let resolver = procs.resolver();
        assert_eq!(resolver.resolve(600, None), Writer::App { id: "so.tilo.notes".into() });
        let notes = resolver.resolve(600, None).invoker(Some("ad")).unwrap();
        // The person writes through the app, with their own access.
        assert_eq!(notes.acting.person_id(), Some("ad"));
        assert!(notes.acting.app().is_some_and(|app| app.as_str() == "so.tilo.notes"));
        assert_eq!(resolver.resolve(601, None), Writer::App { id: "so.tilo.my-app".into() });
        assert_eq!(
            resolver.resolve(602, None),
            Writer::Program { id: "org.gnome.TextEditor".into(), name: "Text Editor".into() }
        );
        assert_eq!(
            resolver.resolve(603, None),
            Writer::Program { id: "org.mozilla.firefox".into(), name: "firefox".into() }
        );
        assert_eq!(resolver.resolve(604, None), Writer::Program { id: "org.kde.kate".into(), name: "kate".into() });
        assert_eq!(resolver.resolve(605, None), Writer::Person);
        assert_eq!(resolver.resolve(606, None), Writer::Person);
        assert_eq!(resolver.resolve(999, None), Writer::Unnamed, "a process that is gone");
        assert_eq!(resolver.resolve(606, Some(ACCOUNT)), Writer::Person);
        assert_eq!(
            resolver.resolve(606, Some(ACCOUNT + 1)),
            Writer::Unnamed,
            "a process of another account than the mount's"
        );
    }

    phase a_label_is_bounded_and_presentable;
    {
        let writer = Writer::Program {
            id: "org.example.Editor".into(),
            name: format!("a\u{7}{}", "é".repeat(200)),
        };
        let name = writer.invoker(None).unwrap().name.unwrap();
        assert!(name.len() <= MAX_TEXT_BYTES);
        assert!(!name.contains('\u{7}'));
    }
}

/// A process whose cgroup cannot be read (it waits for the mount, as a process faulting in a page
/// of a file mapped from it does) is answered for at once: as nobody the mount can name when it
/// was never named before, and as what it last was when it was. Once its cgroup reads, its next
/// request finds the app it acts for.
#[test]
fn a_process_that_does_not_read_never_holds_up_a_request() {
    let procs = Procs::new();
    let notes =
        "/user.slice/user-1000.slice/user@1000.service/app.slice/app-tilo-so.tilo.notes-7.scope";
    let line = format!("0::{notes}\n");
    procs.spawn(700, 1, 7, false, notes);
    let cgroup = procs.root().join("700/cgroup");
    let block = |file: &Path| {
        std::fs::remove_file(file).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(file)
            .status_locked()
            .unwrap();
        assert!(made.success());
    };
    let resolver = procs.resolver();
    // Writing the waiting read its answer ends it; the file then reads as `text` again.
    let unblock = |file: &Path, text: &str| {
        let mut fifo = std::fs::OpenOptions::new().write(true).open(file).unwrap();
        std::io::Write::write_all(&mut fifo, text.as_bytes()).unwrap();
        drop(fifo);
        tilo_test_env::wait_until("the waiting read to end", || {
            resolver.procs.reading.0.lock().unwrap().is_none()
        });
        std::fs::remove_file(file).unwrap();
        std::fs::write(file, text).unwrap();
    };
    block(&cgroup);

    let started = std::time::Instant::now();
    assert_eq!(
        resolver.resolve(700, None),
        Writer::Unnamed,
        "a process never named, whose cgroup does not read, is nobody the mount knows"
    );
    assert_eq!(
        resolver.resolve(700, None),
        Writer::Unnamed,
        "a read still waiting starts no other"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the requests waited {:?}",
        started.elapsed()
    );

    unblock(&cgroup, &line);
    assert_eq!(
        resolver.resolve(700, None),
        Writer::App {
            id: "so.tilo.notes".into()
        }
    );

    // Named once, it stays what it was while its process table entry does not read.
    let status = procs.root().join("700/status");
    let text = std::fs::read_to_string(&status).unwrap();
    block(&status);
    assert_eq!(
        resolver.resolve(700, None),
        Writer::App {
            id: "so.tilo.notes".into()
        }
    );
    unblock(&status, &text);
}
