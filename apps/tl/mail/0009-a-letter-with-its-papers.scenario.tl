/// Open a file from a letter or save it separately. A long name wraps
/// without displacing either download button on a phone.
scenario "a letter with its papers" -> Thread {
    let m = root Mail
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    a.mailboxes.insert(Mailbox(key: "inbox", name: "Inbox", role: "inbox", unread: 1, total: 1))
    let lease = a.threads.insert(
        Thread(
            key: "lease@lettings.example",
            account: a.key,
            subject: "Your lease renewal",
            latest: 2026-06-30T10:25,
            snippet: "The new lease is attached. Please sign by Friday.",
            senders: "Mill Lane Lettings",
            count: 1,
            unread: true,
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
            mailbox: "inbox",
            attachments: [
                File.of_text(
                    "Lease.md",
                    "# Tenancy agreement\n\nThe rent is due on the first of every month, and the term runs for a year.",
                ),
                File.of_text("Mill Lane lease agreement for the coming year.txt", "Lease"),
            ],
        ),
    )
    lease
}
