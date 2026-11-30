/// An account whose server cannot be reached: the mail under it is what was last fetched. How
/// the server stands is the workspace's accounts to say, one row per device, and the layout
/// check stages this device's row as unreachable beside this scenario, so the window says why
/// over its mail.
scenario "an account that cannot be reached" -> Account {
    let m = root Mail
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    a.mailboxes.insert(Mailbox(key: "inbox", name: "Inbox", role: "inbox", unread: 2, total: 3))
    a.mailboxes.insert(Mailbox(key: "archive", name: "Archive", role: "archive", total: 1))
    a.mailboxes.insert(Mailbox(key: "sent", name: "Sent", role: "sent", total: 1))
    a.mailboxes.insert(Mailbox(key: "drafts", name: "Drafts", role: "drafts"))
    let lease = a.threads.insert(
        Thread(
            key: "lease@lettings.example",
            account: a.key,
            subject: "Your lease renewal",
            latest: 2026-06-30T10:25,
            snippet: "The new lease is attached. Please sign by Friday so we can register it before the month ends.",
            senders: "Mill Lane Lettings",
            count: 1,
            unread: true,
            flagged: true,
        ),
    )
    lease.boxes.add("inbox")
    lease.messages.insert(
        Message(
            key: "lease@lettings.example",
            account: a.key,
            subject: "Your lease renewal",
            from: "office@lettings.example",
            from_name: "Mill Lane Lettings",
            to: "sam@rivera.example",
            received: 2026-06-30T10:25,
            snippet: "The new lease is attached.",
            body: "Dear Sam,\n\nThe new lease is attached. Please sign by Friday so we can register it before the month ends.\n\nKind regards,\nMill Lane Lettings",
            message_id: "lease@lettings.example",
            unread: true,
            flagged: true,
            mailbox: "inbox",
        ),
    )
    let dinner = a.threads.insert(
        Thread(
            key: "dinner@bo.example",
            account: a.key,
            subject: "Dinner on Friday?",
            latest: 2026-06-30T08:51,
            snippet: "Shall we try the new place on Mill Lane? I can book for eight.",
            senders: "Bo Chen",
            count: 1,
            unread: true,
        ),
    )
    dinner.boxes.add("inbox")
    dinner.messages.insert(
        Message(
            key: "dinner@bo.example",
            account: a.key,
            subject: "Dinner on Friday?",
            from: "bo@chen.example",
            from_name: "Bo Chen",
            to: "sam@rivera.example",
            received: 2026-06-30T08:51,
            snippet: "Shall we try the new place?",
            body: "Shall we try the new place on Mill Lane? I can book for eight.\n\nBo",
            message_id: "dinner@bo.example",
            unread: true,
            mailbox: "inbox",
        ),
    )
    a
}
