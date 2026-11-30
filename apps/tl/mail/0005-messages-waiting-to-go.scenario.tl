/// Messages waiting to go, and the window's Outbox place over them.
scenario "messages waiting to go" -> Draft {
    let m = root Mail
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    a.mailboxes.insert(Mailbox(key: "inbox", name: "Inbox", role: "inbox"))
    a.mailboxes.insert(Mailbox(key: "sent", name: "Sent", role: "sent"))
    m.drafts.insert(
        Draft(
            from: a.key,
            to: "grace@hopper.example",
            subject: "Launch plan",
            body: "Here is where it stands.",
            sent: true,
            send_at: 2026-06-30T18:00,
        ),
    )
    m.drafts.insert(
        Draft(
            from: a.key,
            to: "ada@analytical.example",
            subject: "Engine notes",
            body: "Look at the timing.",
            sent: true,
            send_at: 2026-06-30T18:00,
        ),
    )
    m.drafts.insert(
        Draft(
            from: a.key,
            to: "grace@hopper.example",
            subject: "Launch plan",
            body: "Here is where it stands.",
            leaves_at: 2026-06-30T18:00,
        ),
    )
}
