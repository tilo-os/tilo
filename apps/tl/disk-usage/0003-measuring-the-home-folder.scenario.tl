/// A folder being measured, how far it has got, and the way to stop it.
scenario "measuring the home folder" {
    let a = root Analyzer
    a.folder = "/home/you"
    a.label = "you"
    a.root = "/home/you"
    a.job = "scan-1"
    a.seen_bytes = 42000000000
    a.seen_files = 1430
}
