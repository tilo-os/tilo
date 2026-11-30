/// The launcher with "mai" typed: the apps and the windows that match.
scenario "the launcher, mail typed" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "launcher", spotlight: "mai"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 1,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w10",
                    title: "From Ada",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w11",
                    title: "Mailbox rules",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 4,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.search, device.Search(groups: []))
    stage(
        device.launchpad,
        device.Launchpad(
            cards: [
                device.LaunchpadCard(slug: "notes", label: "Open Notes", icon: "notebook"),
                device.LaunchpadCard(slug: "invite", label: "Invite someone", icon: "user-plus"),
                device.LaunchpadCard(slug: "activity", label: "Catch up", icon: "history"),
            ],
        ),
    )
}
