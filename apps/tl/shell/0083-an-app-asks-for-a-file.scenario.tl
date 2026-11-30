/// An app asks the person for a file: Notes' Import waits for Ada, and the question shows the
/// folder the session reads for it (`device.browse`), which the card lists and she goes down
/// through. What she chooses is the record's resolve, as any other answer is.
scenario "an app asks for a file" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    elsewhere: false,
                    device: "laptop",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/files-1",
                "Import Markdown",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.notes",
                            title: "Notes",
                            author: .some(invocations.Named(id: "tilo", name: "Tilo")),
                        ),
                    ),
                ),
                2,
                "",
                .some("Release planning"),
                [],
                [],
                false,
                "",
                .none,
                .some(
                    invocations.Pressed(
                        device: "laptop",
                        app: "so.tilo.notes",
                        instance: "p1",
                        resource: "",
                        at: .some(invocations.PressPoint(x: 640, y: 212)),
                        control: .some(invocations.PressRect(x: 592, y: 196, w: 96, h: 32)),
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .none,
                .some(
                    invocations.FilesAsked(
                        mode: .open,
                        many: false,
                        types: [invocations.FileType(label: "Markdown", patterns: ["*.md"])],
                        name: .none,
                        folder: .some("/home/ada/Notes"),
                    ),
                ),
            ),
        ],
    )
}
