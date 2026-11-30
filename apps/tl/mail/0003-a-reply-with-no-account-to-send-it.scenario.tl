/// A reply to mail kept from an account that went, with no account left to send it from.
scenario "a reply with no account to send it" -> Draft {
    let m = root Mail
    m.drafts.insert(
        Draft(
            to: "desk@parcels.example",
            subject: "Re: Your parcel was delivered",
            body: "Thank you, I collected it from number twelve.",
            in_reply_to: "delivery@parcels.example",
            references: "delivery@parcels.example",
        ),
    )
}
