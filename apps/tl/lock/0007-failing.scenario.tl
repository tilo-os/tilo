scenario "failing" {
    stage(
        device.lock_screen,
        staged_lock(
            device.Status(
                link: .some(device.LinkStatus(kind: .wifi, name: .some("Home"))),
                battery: .some(
                    device.BatteryStatus(percent: .some(4), charging: false, failing: true),
                ),
                layout: .some("US"),
                next_layout: .some("DE"),
                layouts: 2,
                power: true,
                notifications: 2,
            ),
            .none,
            .none,
            false,
            [],
            false,
        ),
    )
}
