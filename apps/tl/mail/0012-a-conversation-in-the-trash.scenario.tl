/// A conversation the person deleted: it stands in the trash, where the place offers to empty
/// it and the conversation can be deleted for good.
scenario "a conversation in the trash" -> Thread {
    let m = root Mail
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    a.mailboxes.insert(Mailbox(key: "inbox", name: "Inbox", role: "inbox", total: 1))
    a.mailboxes.insert(Mailbox(key: "trash", name: "Trash", role: "trash", total: 1))
    let dinner = a.threads.insert(
        Thread(
            key: "dinner@bo.example",
            account: a.key,
            subject: "Dinner on Friday?",
            latest: 2026-06-30T08:51,
            snippet: "Shall we try the new place on Mill Lane? I can book for eight.",
            senders: "Bo Chen",
            count: 1,
        ),
    )
    dinner.boxes.add("trash")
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
            mailbox: "trash",
        ),
    )
    dinner
}
