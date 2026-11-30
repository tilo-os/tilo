/// The places a first run shows, with a folder measured before.
scenario "the places" {
    let a = root Analyzer
    a.recents.insert(Recent(path: "/home/you", label: "Home", seen: now))
    a.recents.insert(Recent(path: "/home/you/Projects/tilo", label: "tilo", seen: now))
}
