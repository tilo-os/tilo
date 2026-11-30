/// Whether the files in a workspace's folder reached its server, on the bar: a long server name.
scenario "the folders, a long server name" {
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
                    name: "Release planning for the autumn launch",
                    server: "the shared storage server in the Hamburg office basement",
                    state: "content-going-out",
                    stuck: "",
                    files: 1240,
                ),
                device.Folder(
                    workspace: "home",
                    name: "Home",
                    server: "the shared storage server in the Hamburg office basement",
                    state: "in-sync",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}
