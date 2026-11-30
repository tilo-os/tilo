/// Joining a workspace: what the sites this computer knows list as public.
scenario "joining a workspace" {
    stage(device.overlays, device.Overlays(here: "workspace-directory"))
    stage(
        device.workspace_directory,
        device.WorkspaceDirectory(
            open: true,
            status: "ready",
            listings: [
                device.DirectoryListing(
                    key: "lobby",
                    name: "Lobby",
                    about: "The community workspace for the site",
                    host: "tilo.so",
                    tag: .some("Official"),
                    activity: "42 messages this week",
                    members: .some("1,208 people"),
                    joins_as: "Joins as Viewer",
                    more: .some("and 3 people you know"),
                    button: "Join",
                    button_named: "Join Lobby",
                    enabled: true,
                    primary: true,
                ),
                device.DirectoryListing(
                    key: "design",
                    name: "Design",
                    about: "People making things and showing them",
                    host: "relay.example",
                    activity: "8 messages this week",
                    members: .some("231 people"),
                    joins_as: "Joins as Viewer",
                    button: "Join",
                    button_named: "Join Design",
                    enabled: true,
                ),
                device.DirectoryListing(
                    key: "fieldwork",
                    name: "Fieldwork",
                    about: "Trip notes from the field",
                    host: "relay.example",
                    activity: "Last active yesterday",
                    joins_as: "Already yours",
                    button: "Open",
                    button_named: "Open Fieldwork",
                    opens: true,
                    enabled: true,
                ),
            ],
            words: device.DirectoryWords(
                title: "Join a workspace",
                search: "Search workspaces and sites",
                link_or_code: "Use a link or code",
                loading: "Looking for workspaces",
                failed_title: "Couldn't reach the sites this computer knows",
                try_again: "Try again",
                empty_title: "None found",
                empty: "The sites this computer knows list nothing yet",
                no_match_title: "Nothing matches \{query\}",
                no_match: "Try another name, or a site's address",
            ),
        ),
    )
}
