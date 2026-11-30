/// Whether the files in a workspace's folder reached its server, on the bar: files not on the server yet.
scenario "the folders, files not on the server yet" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Studio",
                    server: "ada-laptop-server",
                    state: "content-going-out",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}
