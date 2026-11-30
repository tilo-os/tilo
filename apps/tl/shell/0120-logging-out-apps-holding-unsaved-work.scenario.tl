/// Logging out while two apps hold work that is not saved.
scenario "logging out, apps holding unsaved work" {
    stage(device.overlays, device.Overlays(here: "power-hold"))
    stage(
        device.power_hold,
        device.PowerHold(
            open: true,
            title: "Log out?",
            body: "Notes: 2 notes are not saved, Writer: an article is not saved. Logging out closes them.",
            carry: "Log out anyway",
            cancel: "Stay",
        ),
    )
}
