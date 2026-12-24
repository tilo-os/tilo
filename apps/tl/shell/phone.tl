/// The shell on a phone: the Tilo app on a device that arranges nothing, so the shell is one page
/// at a time. A person signs in to what their other devices already have, or starts as a new
/// person when this is their first device (`device.found`), chooses one of their
/// workspaces, and opens an app from it; Back returns to the workspaces.
///
/// It reads the phone's own device (`device.devices`, `device.apps`) and no layout: the workspace
/// the phone is in is the device's (`mine.workspace`, the person's last pick, else their own), never
/// a document, so nothing another device shows depends on it, and the window, which joins that
/// workspace, opens on it again. Picking one switches the session's workspace as any other surface
/// does (`session.switch_workspace`), so the apps the page lists are that workspace's; a press on
/// one is the session's `session.open_app`, which the phone's host carries out, so an app entered
/// here is entered the one way every surface enters one. Whether the list shows is presentation:
/// Back shows it, and leaves the phone in the workspace it was in.
view phone() {
    state listing: Bool = false
    state ticket: Text = ""
    let mine = device.devices
    page(full, fill) {
        // The page takes the phone's height, and what it lists scrolls inside it: a
        // workspace's apps are more than a screen holds.
        scroll(axis: .vertical, fill) {
            stack(gap: .section) {
                if not mine.signed_in {
                    let sign_in = if ticket.trim() == "" {
                        set(ticket, "")
                    } else {
                        device.log_in(device.devices, ticket: ticket.trim()).then(set(ticket, ""))
                    }
                    ui.Text("Sign in to Tilo", role: .title)
                    ui.Text(
                        "On your other device, open Settings. Under Devices and access, choose Add a device. Paste the code here within 10 minutes. Keep it private.",
                    )
                    if mine.refused != "" {
                        ui.Banner("Not signed in", message: mine.refused, kind: .error)
                    }
                    stack(gap: .related) {
                        ui.Labelled("One-time code") {
                            ui.TextInput(
                                bind: ticket,
                                placeholder: "tilo1…",
                                secret: true,
                                verbatim: true,
                            ) {
                                on submit: sign_in
                            }
                        }
                        ui.Button(
                            "Sign in",
                            icon: .log_in,
                            role: .primary,
                            enabled: ticket.trim() != "",
                            description: "Enter a one-time code first",
                        ) {
                            on press: sign_in
                        }
                    }
                    ui.Section("New to Tilo?") {
                        ui.Button("Create a new identity", icon: .plus) {
                            on press: device.found(device.devices)
                        }
                    }
                } else if listing or not mine.picked {
                    if mine.held_back != "" {
                        ui.Banner(mine.held_back_title, message: mine.held_back, kind: .error)
                    } else if mine.waiting {
                        ui.Banner("Waiting for your workspace…", kind: .info)
                    }
                    ui.Text("Workspaces", role: .title)
                    if mine.workspaces.is_empty() {
                        ui.EmptyState("No workspaces here yet", icon: .layers, inline: true)
                    }
                    for w in mine.workspaces.sort_by(w -> w.name) {
                        ui.ListRow(w.name, icon: .layers) {
                            on activate: session
                                .switch_workspace(workspace: w.key)
                                .then(set(listing, false))
                        }
                    }
                } else {
                    row(gap: .related, align: .center) {
                        ui.Button("Back", icon: .arrow_left, role: .plain, size: .small) {
                            on press: set(listing, true)
                        }
                        if let w = mine.workspaces.find(w -> w.key == mine.workspace) {
                            ui.Text(w.name, role: .title)
                        }
                        spacer
                    }
                    ui.Section("Apps") {
                        if device.apps.refused != "" {
                            ui.Banner(
                                "Apps can't run on this phone",
                                message: device.apps.refused,
                                kind: .error,
                            )
                        }
                        if device.apps.installed.is_empty() {
                            ui.EmptyState("No apps yet", icon: .app_window, inline: true)
                        }
                        for a in device.apps.installed.sort_by(a -> a.name) {
                            ui.ListRow(a.name, secondary: a.pending, icon: a.icon, tile: true) {
                                on activate: session.open_app(app: a.key)
                            }
                        }
                    }
                }
            }
        }
    }
}
