/// An answer being written to a long conversation: its window, with whom it goes to and what it
/// says so far.
scenario "a reply being written" -> Draft {
    let m = root Mail
    let a = m.accounts.insert(
        Account(key: "sam@rivera.example", address: "sam@rivera.example", name: "Sam Rivera"),
    )
    a.mailboxes.insert(Mailbox(key: "inbox", name: "Inbox", role: "inbox", total: 1))
    a.mailboxes.insert(Mailbox(key: "drafts", name: "Drafts", role: "drafts"))
    // The conversation the reply answers stands in the inbox beside it.
    let launch = a.threads.insert(
        Thread(
            key: "launch@rivera.example",
            account: a.key,
            subject: "Launch plan for the autumn release",
            latest: 2026-06-30T08:20,
            snippet: "Here is the draft plan.",
            senders: "Grace Hopper",
            count: 1,
        ),
    )
    launch.boxes.add("inbox")
    launch.messages.insert(
        Message(
            key: "launch@rivera.example",
            account: a.key,
            subject: "Launch plan for the autumn release",
            from: "grace@hopper.example",
            from_name: "Grace Hopper",
            to: "sam@rivera.example, ada@analytical.example",
            received: 2026-06-30T08:20,
            snippet: "Here is the draft plan.",
            body: "Hi both,\n\nHere is the draft plan for the autumn release. The beta goes out on the fifth, the release on the twelfth if nothing turns up.\n\nCould you each look at your part by Wednesday?\n\nGrace",
            message_id: "launch@rivera.example",
            mailbox: "inbox",
        ),
    )
    m.drafts.insert(
        Draft(
            from: a.key,
            to: "grace@hopper.example, ada@analytical.example",
            cc: "support@rivera.example",
            subject: "Re: Launch plan for the autumn release",
            body: "The fifth works for the beta. I would move the release to the fourteenth so the docs can catch up.\n\nSam",
            in_reply_to: "launch@rivera.example",
            references: "launch@rivera.example",
            conversation: launch.key,
        ),
    )
}
