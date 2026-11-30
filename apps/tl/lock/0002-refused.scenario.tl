scenario "refused" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .none,
            .some("That password did not unlock. Try again."),
            false,
            [],
            false,
        ),
    )
}
