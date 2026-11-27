/// "Join a workspace…": the public workspaces a person can join, the way chat apps let people
/// browse and join servers. The session reads what the sites this computer knows list in their
/// directories, the site's own community workspace first, and publishes them in the person's
/// words (`desktop:workspace-directory`): each with its name, what it is, who is in it now and how
/// lively it is, and Join (Open once this computer holds it). What the person types narrows the
/// list; Enter hands it to the session, which looks a site up or takes the one workspace the
/// search leaves.
view directory_sheet() {
    let d = device.workspace_directory
    state typed: Text = ""
    if d.open {
        ui.ModalDialog(
            title: d.words.title,
            icon: .users,
            open: true,
            secondary: d.words.link_or_code,
            width: 560.0,
        ) {
            on act_secondary: device.link_or_code(d, text: typed)
            on dismiss: device.done(d)
            stack(gap: .section) {
                ui.TextInput(bind: typed, placeholder: d.words.search, autofocus: true) {
                    on submit: device.look(d, text: typed)
                    // Escape clears what was typed first, and closes the sheet next.
                    on cancel(held: Text): directory_escape(held).then(set(typed, ""))
                }
                if let note = d.note {
                    ui.Banner(note, kind: .error) {
                        on dismiss: device.clear_note(d)
                    }
                }
                if d.status == "loading" {
                    ui.EmptyState(d.words.loading, inline: true)
                } else if d.status == "failed" {
                    ui.EmptyState(
                        d.words.failed_title,
                        message: d.failed,
                        error: true,
                        inline: true,
                        action: d.words.try_again,
                    ) {
                        on act: device.refresh(d)
                    }
                } else {
                    let query = typed.trim().lower()
                    let shown = d.listings.filter(
                        l -> query == ""
                            or l.name.lower().contains(query)
                            or l.about.lower().contains(query)
                            or l.host.lower().contains(query),
                    )
                    if shown.is_empty() {
                        if d.listings.is_empty() {
                            ui.EmptyState(d.words.empty_title, message: d.words.empty, inline: true)
                        } else {
                            ui.EmptyState(
                                d.words.no_match_title.replace("\{query\}", typed.trim()),
                                message: d.words.no_match,
                                inline: true,
                            )
                        }
                    } else {
                        ui.Section {
                            for l in shown {
                                directory_row(d, l)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One workspace: its mark, name and what it is, who is here now, and Join (Open once this
/// computer holds it).
view directory_row(d: device.WorkspaceDirectory, l: device.DirectoryListing) {
    ui.ListRow(
        l.name,
        secondary: if l.about != "" { l.about },
        note: if l.activity != "" { l.activity },
        meta: l.members,
        prefix: l.tag,
    ) {
        avatar: {
            ui.Avatar(name: l.name, identity: l.key, square: true, glyph: .users)
        }
        trailing: {
            row(gap: .tight, align: .center) {
                for h in l.here {
                    ui.Avatar(name: h.name, identity: h.identity)
                }
                if let more = l.more {
                    ui.Text(more, role: .caption)
                }
                ui.Button(
                    l.button,
                    accessible_name: l.button_named,
                    description: l.joins_as,
                    role: if l.primary { .primary } else { .secondary },
                    size: .small,
                    enabled: l.enabled,
                ) {
                    on press: if l.opens {
                        device.open(d, key: l.key)
                    } else { device.join(d, key: l.key) }
                }
            }
        }
    }
}

/// Escape in the search: what was typed goes first, and the sheet closes when nothing was.
action directory_escape(held: Text) {
    if held == "" { device.done(device.workspace_directory) }
}
