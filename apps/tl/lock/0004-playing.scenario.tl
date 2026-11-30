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
