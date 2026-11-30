/// The notification centre with fifteen notices from apps and from agent tasks.
scenario "the notification centre" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                mia_mention(),
                threads_filed(),
                release_moved(),
                build_failed(),
                notebook_shared(),
                backup_done(),
                device.Notice(
                    number: 7,
                    title: "Screenshot ready",
                    body: "The capture is in Pictures.",
                    from: "Capture Studio",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 8,
                    title: "Ada replied in Chat",
                    body: "Let's ship Friday.",
                    from: "Chat",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 9,
                    title: "Your laptop is at 12%",
                    body: "Plug it in to finish the backup.",
                    from: "Power",
                    kind: "warning",
                    seen: true,
                ),
                device.Notice(
                    number: 10,
                    title: "Fieldwork filed 40 threads",
                    body: "The mailbox is tidy.",
                    from: "Fieldwork",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 11,
                    title: "New member in Studio",
                    body: "Sam Okafor joined.",
                    from: "Studio",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 12,
                    title: "The release board moved to Review",
                    body: "Jo moved 6 tasks.",
                    from: "Release 4.2",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 13,
                    title: "Backup finished",
                    body: "12 GB of changes are safe.",
                    from: "Settings",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 14,
                    title: "Calendar: Standup in 10 minutes",
                    body: "Studio room.",
                    from: "Calendar",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 15,
                    title: "Fieldwork is waiting for you",
                    body: "It asks which folder to archive.",
                    from: "Fieldwork",
                    kind: "warning",
                    seen: false,
                    actions: [device.NoticeAction(key: "open", label: "Answer")],
                ),
            ],
        ),
    )
}
