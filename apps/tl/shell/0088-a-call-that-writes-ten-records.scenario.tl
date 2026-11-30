/// The same call with ten records written besides its own, each in a long name: what the card
/// reads as when an action declares a great deal.
scenario "a call that writes ten records" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/sweep-1",
                "Archive the quarter",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                2,
                "",
                .some("Studio"),
                [],
                [],
                false,
                "archive",
                .some("quarters"),
                .none,
                .none,
                invoker,
                [],
                [
                    invocations.DeclaredEffect(
                        app: "Passwords for the Clayton–Lovelace household",
                        what: "Record where an entry was used",
                        app_id: "so.tilo.passwords",
                        kind: "passwords.workspace-vault",
                        verb: "keep-uses",
                    ),
                    invocations.DeclaredEffect(
                        app: "The household's shared photo library",
                        what: "File the quarter's photographs under the year",
                        app_id: "so.tilo.photos",
                        kind: "photos.library",
                        verb: "file",
                    ),
                    invocations.DeclaredEffect(
                        app: "Notes shared with everyone in the studio",
                        what: "Record that the quarter was archived",
                        app_id: "so.tilo.notes",
                        kind: "notes.notebook",
                        verb: "record",
                    ),
                    invocations.DeclaredEffect(
                        app: "Calendar for the studio and the household",
                        what: "Close the quarter's past events",
                        app_id: "so.tilo.calendar",
                        kind: "calendar.calendar",
                        verb: "close",
                    ),
                    invocations.DeclaredEffect(
                        app: "Tasks of the studio's release programme",
                        what: "Mark every finished task of the quarter done",
                        app_id: "so.tilo.tasks",
                        kind: "tasks.tracker",
                        verb: "finish",
                    ),
                    invocations.DeclaredEffect(
                        app: "Mail of the household's two accounts",
                        what: "Move the quarter's read mail into the archive",
                        app_id: "so.tilo.mail",
                        kind: "mail.mailbox",
                        verb: "archive",
                    ),
                    invocations.DeclaredEffect(
                        app: "Chat, with every channel of the studio",
                        what: "Say in the release channel that the quarter is archived",
                        app_id: "so.tilo.chat",
                        kind: "chat.channels",
                        verb: "say",
                    ),
                    invocations.DeclaredEffect(
                        app: "Files of the shared workspace folder",
                        what: "Move the quarter's reports into the archive folder",
                        app_id: "so.tilo.file-explorer",
                        kind: "files.folder",
                        verb: "move",
                    ),
                    invocations.DeclaredEffect(
                        app: "The workspace's activity record",
                        what: "Write down what the archive moved",
                        app_id: "so.tilo.history",
                        kind: "history.activity",
                        verb: "record",
                    ),
                    invocations.DeclaredEffect(
                        app: "Contacts of the studio and the household",
                        what: "Note the addresses the archive wrote to",
                        app_id: "so.tilo.contacts",
                        kind: "contacts.book",
                        verb: "note",
                    ),
                ],
                .none,
                .none,
            ),
        ],
    )
}
