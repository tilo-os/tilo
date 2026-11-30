/// A key on this computer that cannot be read.
scenario "an unreadable key" {
    let p = root Publisher
    p.key = "unreadable"
}
