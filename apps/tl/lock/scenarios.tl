// What the lock screen's shots and tests stage: a session of someone's, a time, a person and a
// device with something to say, with the state each scenario is about.
/// The device the scenarios lock: on Wi-Fi at home, the battery most of the way full, two keyboard
/// layouts, and two notifications waiting.
fn staged_status() -> device.Status {
    return device.Status(
        link: .some(device.LinkStatus(kind: .wifi, name: .some("Home"))),
        battery: .some(device.BatteryStatus(percent: .some(82), charging: false, failing: false)),
        layout: .some("US"),
        next_layout: .some("DE"),
        layouts: 2,
        power: true,
        notifications: 2,
    )
}

/// Ada's lock screen, with `status` and `media`, saying `error` and checking or not.
fn staged_lock(
    status: device.Status,
    media: Option<device.Media>,
    error: Option<Text>,
    checking: Bool,
    screens: List<device.LockDisplay>,
    quiet: Bool,
) -> device.Lock {
    return device.Lock(
        clock: "10:42",
        date: "Thursday, 26 November",
        person: "Ada Lovelace",
        colour: .some("4f7cff"),
        error: error,
        checking: checking,
        status: status,
        media: media,
        quiet: quiet,
        unlocking: false,
        screens: screens,
    )
}

scenario "plain" {
    stage(device.lock_screen, staged_lock(staged_status(), .none, .none, false, [], false))
}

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

scenario "checking" {
    stage(device.lock_screen, staged_lock(staged_status(), .none, .none, true, [], false))
}

scenario "playing" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .some(
                device.Media(
                    title: "Clair de lune",
                    subtitle: "Claude Debussy",
                    playing: true,
                    can_toggle: true,
                    can_previous: true,
                    can_next: true,
                    artwork: "",
                ),
            ),
            .none,
            false,
            [],
            false,
        ),
    )
}

scenario "cannot skip" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .some(
                device.Media(
                    title: "Morning radio",
                    subtitle: "Live",
                    playing: true,
                    can_toggle: true,
                    can_previous: false,
                    can_next: false,
                    artwork: "",
                ),
            ),
            .none,
            false,
            [],
            false,
        ),
    )
}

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

scenario "two displays" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .none,
            .none,
            false,
            [
                device.LockDisplay(x: 0, y: 0, width: 1280, height: 800),
                device.LockDisplay(x: 1280, y: 0, width: 1920, height: 1080),
            ],
            false,
        ),
    )
}

scenario "quiet" {
    stage(device.lock_screen, staged_lock(staged_status(), .none, .none, false, [], true))
}
