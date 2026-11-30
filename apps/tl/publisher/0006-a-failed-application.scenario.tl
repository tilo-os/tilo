/// An application the registry refused.
scenario "a failed application" {
    let p = root Publisher
    p.key = "present"
    p.public_key = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
    p.domain = "lovelace.dev"
    p.notice_kind = "error"
    p.notice_title = "That didn’t work"
    p.notice_detail = "missing proof at DNS TXT _tilo-publisher.lovelace.dev"
}
