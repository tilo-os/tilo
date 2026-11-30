scenario "a small screen beside a large one" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .none,
            .none,
            false,
            [
                device.LockDisplay(x: 0, y: 0, width: 390, height: 844),
                device.LockDisplay(x: 390, y: 0, width: 1920, height: 1080),
            ],
            false,
        ),
    )
}
