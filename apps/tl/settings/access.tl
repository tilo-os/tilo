/// Every app the workspace in front runs, who signed it, and what each app reaches outside the
/// workspace or of its files.
///
/// The apps come first: the workspace judges each one's publisher on this device when the page
/// asks, so a package nobody the workspace trusts vouches for reads as from an unverified
/// publisher, with the short fingerprint of its key, which a person compares with the one its
/// maker gave them.
///
/// The outside capabilities are each app's own package declares (`smtp.send`): a switch turns one
/// off, writing the workspace's denial through the access root's own action, and turning it back
/// on takes that denial back. What the app queues for a capability that is off settles as refused
/// and never leaves the workspace.
///
/// Below them is the same view Files draws for a file, grouped by app: a workspace's grant on a
/// file's node, or this device's record of a file chosen outside any workspace. Taking one back
/// writes the workspace's change or the device's record, as whoever gave it.
view apps_access_pane(s: Settings) {
    let access = workspace.access
    let entries = access.workspaces.flat_map(w -> w.grants)
    let installed = installed_apps(s)
    ui.Page {
        ui.Section("Installed") {
            if s.installed_apps_problem != "" {
                ui.Text(s.installed_apps_problem, role: .caption, secondary: true)
            } else if s.installed_apps == "" and workspace_apps() != "" {
                ui.Text("Reading the apps this workspace runs…", role: .caption, secondary: true)
            } else if installed.is_empty() {
                ui.Text("This workspace runs no apps yet.", role: .caption, secondary: true)
            }
            for each in installed {
                ui.ListRow(
                    each.name,
                    secondary: "Version {each.version}",
                    note: if not each.verified and each.key != "" {
                        "Key {each.key}"
                    } else { "" },
                    icon: .app_window,
                ) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            if each.dev {
                                ui.Chip("Development build", tone: .info)
                            }
                            if not each.verified {
                                ui.Chip("Unverified publisher", tone: .warning)
                            }
                        }
                    }
                }
            }
        }
        ui.Section("Beyond the workspace") {
            ui.Text(
                "Each app's code can queue these to go out of the workspace, such as sending a message or calling a service. Turning one off makes what it queues for that capability settle as refused, and nothing leaves; turning it back on lets it go.",
                role: .caption,
                secondary: true,
            )
            if not access.known {
                ui.Text(
                    "What the apps here can reach beyond the workspace can't be checked, so it is unknown rather than nothing.",
                    role: .caption,
                    secondary: true,
                )
            } else if access.outside.is_empty() {
                ui.Text(
                    "No app here reaches beyond the workspace.",
                    role: .caption,
                    secondary: true,
                )
            }
            for granted_in in access.outside {
                ui.Text(
                    if granted_in.workspace_name == "" {
                        "This workspace"
                    } else { granted_in.workspace_name },
                    role: .label,
                )
                for each in granted_in.apps {
                    ui.Text(each.name, role: .body)
                    for capability in each.capabilities {
                        ui.ListRow(
                            outside_words(capability.capability),
                            secondary: outside_standing(capability),
                            icon: .arrow_up_right,
                        ) {
                            trailing: {
                                if capability.can_change {
                                    ui.Toggle(
                                        shown: capability.allowed,
                                        label: if capability.allowed {
                                            "Allowed"
                                        } else { "Blocked" },
                                    ) {
                                        on check(on): workspace.access.set_outside(
                                            workspace: granted_in.workspace,
                                            app: each.app,
                                            capability: capability.capability,
                                            allowed: on,
                                        )
                                    }
                                } else if capability.allowed {
                                    ui.Chip("Allowed", tone: .neutral)
                                } else {
                                    ui.Chip("Blocked", tone: .warning)
                                }
                            }
                        }
                    }
                }
            }
        }
        ui.Section("Files and folders") {
            if entries.is_empty() {
                ui.Text("No app or person was given a file.", role: .caption, secondary: true)
            } else {
                files.access_list(
                    entries: entries.sort_by(e -> e.path).sort_by(e -> e.holder),
                    empty: "",
                    by_app: true,
                    in_column: false,
                )
            }
        }
    }
}

/// What one of an app's outside capabilities does, in plain words: what its code may send out.
fn outside_words(capability: Text) -> Text {
    if capability == "smtp.send" {
        "Send email"
    } else if capability == "imap.check" {
        "Check the mail account"
    } else if capability == "imap.search" {
        "Search the mail server"
    } else if capability == "imap.older" {
        "Fetch older mail"
    } else if capability == "imap.save_draft" {
        "Save a draft on the mail server"
    } else if capability == "imap.purge" {
        "Delete mail on the mail server"
    } else if capability == "caldav.check" {
        "Check the calendar account"
    } else if capability == "caldav.answer" {
        "Answer a calendar invitation"
    } else if capability == "caldav.import" {
        "Import a calendar"
    } else if capability == "music.spotify" {
        "Use the Spotify account"
    } else if capability == "music.stream" {
        "Stream a song"
    } else if capability == "music.search" {
        "Search music"
    } else if capability == "music.home" {
        "Load music's home"
    } else if capability == "music.artist" {
        "Load an artist"
    } else if capability == "music.album" {
        "Load an album"
    } else if capability == "music.playlist" {
        "Load a playlist"
    } else if capability == "music.lyrics" {
        "Fetch a song's lyrics"
    } else if capability == "music.pin" {
        "Keep a song on this device"
    } else if capability == "youtube.search" {
        "Search YouTube"
    } else if capability == "youtube.subscriptions" {
        "Load subscriptions"
    } else if capability == "youtube.trending" {
        "Load trending videos"
    } else if capability == "youtube.channel" {
        "Load a channel"
    } else if capability == "youtube.playlist" {
        "Load a video playlist"
    } else if capability == "youtube.stream" {
        "Stream a video"
    } else if capability == "youtube.comments" { "Load comments" } else { capability }
}

/// How one capability stands now, said with what it does or what turning it off stops.
fn outside_standing(capability: workspace.OutsideCapability) -> Text {
    if capability.allowed {
        "Sends beyond the workspace"
    } else {
        "Stopped: what it queues for this settles as refused"
    }
}

/// One app the workspace runs, as the Apps page lists it.
type InstalledApp {
    /// The app's package id.
    package: Text
    /// What the app calls itself.
    name: Text
    /// The version the workspace runs.
    version: Text
    /// The short fingerprint of the key that signed it; empty for an app no key signs.
    key: Text
    /// Whether someone the workspace trusts vouches for its publisher.
    verified: Bool = true
    /// Whether it is a developer's own build, run with `tilolang run`.
    dev: Bool = false
}

/// The apps the workspace last listed for the Apps page, in the order it listed them.
fn installed_apps(s: Settings) -> List<InstalledApp> {
    let listed: List<InstalledApp> = []
    if s.installed_apps != "" {
        match json.parse(s.installed_apps) {
            .ok(answer) => {
                for each in json_items(json_field(answer, "apps")) {
                    listed = [
                        listed,
                        [
                            InstalledApp(
                                package: json_text(each, "app"),
                                name: json_text(each, "name"),
                                version: json_text(each, "version"),
                                key: json_text(each, "key"),
                                verified: json_flag(each, "verified", true),
                                dev: json_flag(each, "dev", false),
                            ),
                        ],
                    ]
                        .flat_map(one -> one)
                }
            }
            .err(why) => {}
        }
    }
    listed
}

/// The flag `value` holds of a JSON object's `key`, and `otherwise` where it holds none.
fn json_flag(value: json.Value, key: Text, otherwise: Bool) -> Bool {
    match json_field(value, key) {
        .none => otherwise,
        .some(one) => match one {
            .bool(flag) => flag,
            .string(text) => otherwise,
            .object(fields) => otherwise,
            .array(items) => otherwise,
            .number(number) => otherwise,
            .null => otherwise,
        },
    }
}

/// Asks the workspace in front which apps it runs, and keeps the answer for the Apps page. The
/// page asks when the person opens it: the workspace judges each publisher then, on this device.
action read_installed_apps() (icon: .refresh, label: "Read the apps your workspace runs") {
    let s = root Settings
    if s.pane == "apps" and workspace_apps() != "" {
        if let empty = empty_ask() {
            let answer = actions.call(address: workspace_apps() + "#installed", arguments: empty)
            if concluded(answer) {
                let listed = if let out = answer.output { json.encode(out) } else { "" }
                if s.installed_apps != listed {
                    s.installed_apps = listed
                }
                if s.installed_apps_problem != "" {
                    s.installed_apps_problem = ""
                }
            } else if let why = answer.failure {
                if s.installed_apps_problem != why {
                    s.installed_apps_problem = why
                }
            }
        }
    }
}
