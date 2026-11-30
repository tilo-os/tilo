/// Mail the workspace read from the last account before it went: no account stands now, and
/// what was recovered is the window's own list.
scenario "mail recovered from the last account" {
    let m = root Mail
    let t = m.recovered_mail.insert(
        Thread(
            key: "delivery@parcels.example",
            account: "sam@rivera.example",
            subject: "Your parcel was delivered",
            latest: 2026-06-29T16:10,
            snippet: "It was left with the neighbour at number twelve.",
            senders: "Parcels",
            count: 1,
            unread: false,
        ),
    )
    t.messages.insert(
        Message(
            key: "delivery@parcels.example",
            account: "sam@rivera.example",
            subject: "Your parcel was delivered",
            from: "desk@parcels.example",
            from_name: "Parcels",
            to: "sam@rivera.example",
            received: 2026-06-29T16:10,
            snippet: "It was left with the neighbour at number twelve.",
            body: "Your parcel was delivered this afternoon and left with the neighbour at number twelve.\n\nParcels",
            message_id: "delivery@parcels.example",
            mailbox: "inbox",
        ),
    )
}
