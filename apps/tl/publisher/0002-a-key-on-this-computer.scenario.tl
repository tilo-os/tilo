/// A key on this computer, with its public half and proof line.
scenario "a key on this computer" {
    let p = root Publisher
    p.key = "present"
    p.public_key = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
    p.domain = "lovelace.dev"
    p.forge_account = "codeberg:ada"
    p.contact = "ada@lovelace.dev"
}
