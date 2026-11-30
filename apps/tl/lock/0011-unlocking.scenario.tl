scenario "unlocking" {
    stage(
        device.lock_screen,
        device.Lock(
            clock: "10:42",
            date: Date("2026-11-26"),
            person: "Ada Lovelace",
            colour: .some("4f7cff"),
            error: .none,
            checking: false,
            status: staged_status(),
            media: .none,
            quiet: false,
            unlocking: true,
            screens: [],
        ),
    )
}
