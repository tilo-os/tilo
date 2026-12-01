/// The apps a workspace runs, as the Apps page lists them: the system's own, a developer's build
/// and a package someone handed over, signed by a key nobody the workspace trusts vouches for, so
/// a capture of the page shows how each publisher reads.
scenario "apps from several publishers" {
    let s = root Settings
    s.pane = "apps"
    s.installed_apps = "\{\"apps\":[\{\"app\":\"so.tilo.lang.counter\",\"name\":\"Counter\",\"version\":\"0.1.0\",\"key\":\"075f c388 2fc3 d068\",\"verified\":false,\"dev\":false\},\{\"app\":\"so.tilo.files\",\"name\":\"Files\",\"version\":\"2.4.0\",\"key\":\"\",\"verified\":true,\"dev\":false\},\{\"app\":\"so.example.sketchbook\",\"name\":\"Sketchbook\",\"version\":\"0.3.0-dev\",\"key\":\"9a41 77c0 e2d5 4b18\",\"verified\":false,\"dev\":true\},\{\"app\":\"so.tilo.notes\",\"name\":\"Notes\",\"version\":\"1.4.0\",\"key\":\"\",\"verified\":true,\"dev\":false\}]\}"
}
