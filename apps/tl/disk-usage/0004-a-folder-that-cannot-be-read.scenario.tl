/// A folder that cannot be read, and the way to another one.
scenario "a folder that cannot be read" {
    let a = root Analyzer
    a.folder = "/secret"
    a.label = "secret"
    a.root = "/secret"
    a.trouble = "It was moved or removed, or you don’t have permission to open it."
}
