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
