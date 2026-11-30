scenario "quiet" {
    stage(device.lock_screen, staged_lock(staged_status(), .none, .none, false, [], true))
}
