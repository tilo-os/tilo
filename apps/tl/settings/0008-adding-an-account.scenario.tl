/// The Accounts page as a person adding an account sees it: the ways to connect one, mail,
/// calendars and cloud storage, stay above the form they opened, so they can switch to another.
scenario "adding an account" {
    let s = root Settings
    s.pane = "accounts"
}
