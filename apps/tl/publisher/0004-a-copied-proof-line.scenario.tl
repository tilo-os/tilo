/// The proof line copied, as the window says once it is.
scenario "a copied proof line" {
    let p = root Publisher
    p.key = "present"
    p.public_key = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
    p.notice_kind = "info"
    p.notice_title = "Copied the proof line."
    p.notice_detail = proof_of(p.public_key)
}
