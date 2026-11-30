scenario "refused" {
    stage(
        device.lock_screen,
        staged_lock(staged_status(), .none, .some(.wrong_password), false, [], false),
    )
}
