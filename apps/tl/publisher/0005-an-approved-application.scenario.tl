/// An application the registry approved.
scenario "an approved application" {
    let p = root Publisher
    p.key = "present"
    p.public_key = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
    p.domain = "lovelace.dev"
    p.contact = "ada@lovelace.dev"
    p.notice_kind = "info"
    p.notice_title = "Application status"
    p.notice_detail = "approved (dev.lovelace)"
    p.readings.insert(Reading(at: now, summary: "approved (dev.lovelace)"))
}
