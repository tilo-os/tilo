scenario "long name" {
    stage(
        device.lock_screen,
        device.Lock(
            clock: "10:42",
            date: "Thursday, 26 November",
            person: "Maximiliana Alexandrina von Hohenberg-Wittgenstein",
            colour: .some("4f7cff"),
            error: .none,
            checking: false,
            status: staged_status(),
            media: .none,
            quiet: false,
            unlocking: false,
            screens: [],
        ),
    )
}
