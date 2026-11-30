/// An inbox a working week in: conversations to read, some answered, one flagged, a few
/// archived, sent and junk, the launch conversation open.
///
/// The account, its mailboxes and its mail are what the account's server holds, which no action
/// of this app writes: a seeded workspace or a staged window takes them in from the sample mail
/// server through the mail service, as a real server's answer comes in, before this runs. What
/// is left is the person's: the conversation the window opens.
scenario "a busy inbox" -> Thread {
    let m = root Mail
    if let launch = thread_named(m, "launch@rivera.example") {
        launch
    } else {
        Thread(
            key: "launch@rivera.example",
            account: "",
            subject: "Launch plan for the autumn release",
            latest: 2026-06-30T08:20,
            snippet: "",
            senders: "Grace Hopper",
            count: 1,
            unread: true,
        )
    }
}
