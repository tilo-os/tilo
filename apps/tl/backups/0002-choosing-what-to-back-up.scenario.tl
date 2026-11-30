/// The setup sheet, on what is backed up.
scenario "choosing what to back up" {
    let b = root Backups
    b.setting_up = true
    b.step = "what"
}
