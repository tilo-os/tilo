scenario "minimal" {
    stage(
        device.lock_screen,
        staged_lock(
            device.Status(
                link: .none,
                battery: .none,
                layout: .none,
                next_layout: .none,
                layouts: 0,
                power: false,
                notifications: 0,
            ),
            .none,
            .none,
            false,
            [],
            false,
        ),
    )
}
