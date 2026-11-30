/// The centre with nothing new: every notice read, so its header says so and no row carries a
/// mark, and one group's choices with it.
scenario "the notification centre, all read" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 1,
                    title: "Mia mentioned you in Release planning",
                    body: "Can you check the launch date?",
                    from: "Notes",
                    kind: "info",
                    seen: true,
                    actions: [
                        device.NoticeAction(key: "open", label: "Reply"),
                        device.NoticeAction(key: "later", label: "Later"),
                    ],
                ),
                device.Notice(
                    number: 2,
                    title: "Three threads filed",
                    body: "Fieldwork filed 3 threads into Receipts.",
                    from: "Fieldwork",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 3,
                    title: "Release 4.2 moved to Review",
                    body: "Jo moved the board on.",
                    from: "Tasks",
                    kind: "info",
                    seen: true,
                ),
            ],
        ),
    )
}
