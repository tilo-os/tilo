scenario "second display" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .none,
            .none,
            false,
            [
                device.LockDisplay(x: 1920, y: 0, width: 1920, height: 1080),
                device.LockDisplay(x: 0, y: 0, width: 1920, height: 1080),
            ],
            false,
        ),
    )
}
