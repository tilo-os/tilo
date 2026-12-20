/// A banner over the shell: a build failure with its actions, above a shell at work.
scenario "a banner" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 4,
                    title: "Build failed",
                    body: "The link check found 4 broken links.",
                    preview: false,
                    from: "Forgejo",
                    kind: "error",
                    seen: false,
                    actions: [
                        device.NoticeAction(key: "open", label: "Open the run"),
                        device.NoticeAction(key: "retry", label: "Retry"),
                    ],
                ),
            ],
            banner: 4,
        ),
    )
}
