use super::*;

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

#[test]
fn a_hosted_thread_needs_a_live_assignment_and_the_same_process_after_lookup() {
    let procs = Procs::new();
    procs.spawn(600, 1, 1, false, "/");
    procs.spawn(601, 1, 2, false, "/");
    let status = procs.root().join("601/status");
    let thread = std::fs::read_to_string(&status).unwrap();
    std::fs::write(status, thread.replace("Tgid:\t601", "Tgid:\t600")).unwrap();
    let resolver = procs.resolver();
    let assigned = |pid| {
        assert_eq!(pid, 600);
        Some("so.tilo.contacts".to_owned())
    };
    assert_eq!(
        resolver.hosted(601, ACCOUNT, Some(3), |_| None),
        Writer::Unnamed
    );
    assert_eq!(
        resolver.hosted(601, ACCOUNT, Some(3), assigned),
        Writer::App {
            id: "so.tilo.contacts".to_owned()
        }
    );
    assert_eq!(
        resolver.hosted(601, ACCOUNT, Some(3), |_| None),
        Writer::Unnamed
    );
    assert_eq!(
        resolver.hosted(601, ACCOUNT + 1, Some(3), assigned),
        Writer::Unnamed
    );
    assert_eq!(
        resolver.hosted(601, ACCOUNT, Some(3), |pid| {
            procs.spawn(pid, 1, 4, false, "/");
            assigned(pid)
        }),
        Writer::Unnamed
    );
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
