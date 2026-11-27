/// The dictation card: the question that starts a dictation, and what it shows while one runs.
/// The microphone listens once, for the field the person was in, and nothing is heard before they
/// allow it; while it listens the card shows what is being heard, so the person can stop and keep
/// the words, or throw them away, and a transcript the field would not take stays here to copy.
/// The card asks about the field the person types in and leaves it the keyboard: Enter gives the
/// answer the card leads with and Escape the way out, every other key is the field's. The session
/// runs the dictation and says where it stands in the person's words (`desktop:dictation`).
view dictation_card() {
    let d = device.dictation_card
    if d.open {
        ui.ModalDialog(
            title: d.title,
            icon: .mic,
            description: d.body,
            open: true,
            primary: d.primary?.label,
            secondary: d.secondary?.label,
        ) {
            on act_primary: dictation_answer(d.primary?.answer ?? "")
            on act_secondary: dictation_answer(d.secondary?.answer ?? "")
            on dismiss: dictation_answer(d.escape)
            stack(gap: .tight) {
                if let state = d.state {
                    ui.Text(state, role: .caption, secondary: true)
                }
                if let caption = d.caption {
                    ui.Text(caption, role: .caption, secondary: true)
                }
            }
        }
    }
}

/// Give the card's answer `answer` for the dictation it shows.
action dictation_answer(answer: Text) {
    let d = device.dictation_card
    if answer == "allow" {
        device.allow(d, session: d.session)
    } else if answer == "deny" {
        device.deny(d, session: d.session)
    } else if answer == "finish" {
        device.finish(d, session: d.session)
    } else if answer == "copy" {
        device.copy(d, session: d.session)
    } else if answer == "discard" {
        device.discard(d, session: d.session)
    } else if answer == "set-up" {
        device.set_up(d, session: d.session)
    } else if answer == "cancel" { device.cancel(d, session: d.session) }
}
