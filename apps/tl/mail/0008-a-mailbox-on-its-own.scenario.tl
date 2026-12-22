/// One mailbox on its own, as a place on someone's canvas shows it: an account, its inbox and
/// the conversations in it, and an archived one it leaves out.
scenario "a mailbox on its own" -> Mailbox {
    let m = root Mail
    stage(device.time, device.Time(year: 2026, month: 6, day: 30))
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    let inbox = a.mailboxes.insert(
        Mailbox(key: "inbox", name: "Inbox", role: "inbox", unread: 2, total: 3),
    )
    a.mailboxes.insert(Mailbox(key: "archive", name: "Archive", role: "archive", total: 1))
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
            attachments: [
                File.of_text("Renewal.txt", "Terms"),
                File.of_text("Mill Lane lease agreement for the coming year.txt", "Lease"),
            ],
            mailbox: "inbox",
        ),
    )
    let plans = a.threads.insert(
        Thread(
            key: "plans@studio.example",
            account: a.key,
            subject: "Updated floor plans for the studio",
            latest: 2026-06-30T10:39,
            snippet: "I moved the shelves away from the window. Can you check the new layout before we order the desks?",
            senders: "Mia Chen",
            count: 2,
        ),
    )
    plans.boxes.add("inbox")
    plans.messages.insert(
        Message(
            key: "plans@studio.example",
            account: a.key,
            subject: plans.subject,
            from: "mia@studio.example",
            from_name: plans.senders,
            to: a.address,
            received: 2026-06-29T17:42,
            snippet: "The shelves are blocking the light.",
            body: "The shelves are blocking the light. I'll try another arrangement in the morning.",
            message_id: "plans@studio.example",
            mailbox: "inbox",
        ),
    )
    plans.messages.insert(
        Message(
            key: "revision@studio.example",
            account: a.key,
            subject: plans.subject,
            from: "mia@studio.example",
            from_name: plans.senders,
            to: a.address,
            received: plans.latest,
            snippet: plans.snippet,
            body: plans.snippet,
            message_id: "revision@studio.example",
            mailbox: "inbox",
            attachments: [File.of_text("Measurements.txt", "Shelves 120 cm, desks 160 cm")],
        ),
    )
    let lunch = a.threads.insert(
        Thread(
            key: "lunch@rivera.example",
            account: a.key,
            subject: "Lunch tomorrow?",
            latest: 2026-06-29T16:10,
            snippet: "See you at twelve.",
            senders: "Bo Rivera",
            count: 1,
            unread: true,
        ),
    )
    lunch.boxes.add("inbox")
    lunch.messages.insert(
        Message(
            key: lunch.key,
            account: a.key,
            subject: lunch.subject,
            from: "bo@rivera.example",
            from_name: lunch.senders,
            to: a.address,
            received: lunch.latest,
            snippet: lunch.snippet,
            body: lunch.snippet,
            message_id: lunch.key,
            unread: true,
            mailbox: "inbox",
        ),
    )
    let invoice = a.threads.insert(
        Thread(
            key: "invoice@studio.example",
            account: a.key,
            subject: "Invoice for June",
            latest: 2026-06-27T08:00,
            snippet: "Thanks for the work this month. The invoice is attached, payable within thirty days.",
            senders: "North Studio",
            count: 1,
        ),
    )
    invoice.boxes.add("archive")
    invoice.messages.insert(
        Message(
            key: "invoice@studio.example",
            account: a.key,
            subject: "Invoice for June",
            from: "accounts@studio.example",
            from_name: "North Studio",
            to: "sam@rivera.example",
            received: 2026-06-27T08:00,
            snippet: "The invoice is attached.",
            body: "Thanks for the work this month. The invoice is attached, payable within thirty days.",
            message_id: "invoice@studio.example",
            mailbox: "archive",
        ),
    )
    inbox
}
