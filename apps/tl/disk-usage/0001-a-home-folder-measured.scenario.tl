/// The analyzer with a home folder measured and its folders, as a first run finds it.
scenario "a home folder measured" {
    let a = root Analyzer
    a.folder = "/home/you"
    a.label = "you"
    a.root = "/home/you"
    let total = 0
    let files = 0
    a.unreadable = 3
    for m in [
        Scanned(name: "Projects", path: "/home/you/Projects", bytes: 84200000000, files: 48310),
        Scanned(name: "Videos", path: "/home/you/Videos", bytes: 48600000000, files: 1204),
        Scanned(name: "Photos", path: "/home/you/Photos", bytes: 31800000000, files: 9870),
        Scanned(name: "Downloads", path: "/home/you/Downloads", bytes: 19400000000, files: 2615),
        Scanned(name: "Documents", path: "/home/you/Documents", bytes: 8700000000, files: 4132),
        Scanned(name: "Music", path: "/home/you/Music", bytes: 5100000000, files: 1086),
        Scanned(name: ".cache", path: "/home/you/.cache", bytes: 3900000000, files: 12408),
        Scanned(name: ".local", path: "/home/you/.local", bytes: 3400000000, files: 6121),
        Scanned(name: "Desktop", path: "/home/you/Desktop", bytes: 2600000000, files: 214),
        Scanned(name: "Files in this folder", path: "/home/you/.", bytes: 1200000000, files: 156),
    ] {
        total += m.bytes
        files += m.files
        a.entries.insert(Measure(name: m.name, path: m.path, bytes: m.bytes, files: m.files))
    }
    a.total = total
    a.files = files
    a.recents.insert(Recent(path: "/home/you", label: "Home", seen: now))
    a.recents.insert(Recent(path: "/home/you/Projects/tilo", label: "tilo", seen: now))
}
