/// What this computer is, over the person's work.
scenario "the About sheet" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.overlays,
        device.Overlays(
            here: "about",
            about: true,
            about_sheet: .some(
                device.AboutSheet(
                    title: "About Tilo",
                    heading: "studio-laptop",
                    version: "Tilo 0.1.0 (6f2c1ab)",
                    home: "https://tilo.so",
                ),
            ),
        ),
    )
}
