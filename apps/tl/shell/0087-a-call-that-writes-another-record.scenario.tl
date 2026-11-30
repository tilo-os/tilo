/// A call that writes more than the record it names: Scout adds a mail account, signing in with
/// a password the workspace's vault keeps, so the person is told before they allow it that it
/// also writes to Passwords. Another call beside it writes only its own record, and says nothing
/// of what it writes.
scenario "a call that writes another record" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/mail-1",
                "Add mail account from vault",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                2,
                "",
                .some("Work mail"),
                [invocations.Fact(label: "Incoming server", value: "imap.work.example:993")],
                [],
                false,
                "add",
                .some("accounts"),
                .none,
                .none,
                invoker,
                [],
                [
                    invocations.DeclaredEffect(
                        app: "Passwords",
                        what: "Record where an entry was used",
                        app_id: "so.tilo.passwords",
                        kind: "passwords.workspace-vault",
                        verb: "keep-uses",
                    ),
                ],
                .none,
                .none,
            ),
            waiting_record(
                "studio",
                "invocations/alarm-3",
                "Set alarm",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                1,
                "",
                .some("Stand-up"),
                [invocations.Fact(label: "At", value: "09:30 every weekday")],
                [],
                false,
                "set",
                .some("alarms"),
                .none,
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
        ],
    )
}
