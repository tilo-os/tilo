/// Three banners, newest first, two with actions and one offering a reply; and more waiting behind
/// them than fit.
scenario "the banners" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                build_failed(),
                mia_mention(),
                release_moved(),
                notebook_shared(),
                backup_done(),
            ],
            banners: [4, 1, 3, 5, 6],
        ),
    )
}
