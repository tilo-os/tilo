/// The setup sheet, on how long runs are kept.
scenario "how long runs are kept" {
    let b = root Backups
    b.setting_up = true
    b.step = "long"
    b.draft_hourly = 48
    b.draft_daily = 14
    b.draft_weekly = 8
    b.draft_monthly = 24
}
