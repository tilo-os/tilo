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
    error: Option<device.UnlockRefusal>,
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
