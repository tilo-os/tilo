/// The setup sheet, on where the backup is kept.
scenario "setting up a backup" {
    let b = root Backups
    b.setting_up = true
    b.step = "where"
    b.draft_name = "Studio"
    b.draft_folder = "Tilo backups/Studio"
}
