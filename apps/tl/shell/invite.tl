/// "Invite people": the link into the workspace in front. The person picks the part a link brings
/// someone in at and, for a person the workspace knows, whose device alone may redeem it; under
/// those choices stands the link made at them, as a code to scan and as the site's short link with
/// the button that puts it on the clipboard, and below it the invitations that still work, each
/// with the button that takes it back. The session makes, lists and takes back the invitations,
/// keeps what the person picked, and says it all in the person's words (`desktop:invite-sheet`).
view invite_sheet() {
    let i = device.invite_sheet
    if i.open {
        ui.ModalDialog(
            title: i.words.title,
            icon: .user_plus,
            description: i.words.description,
            open: true,
            secondary: i.words.close,
            width: 560.0,
        ) {
            on act_secondary: device.done(i)
            on dismiss: device.done(i)
            stack(gap: .section) {
                if not i.may_invite {
                    ui.Text(i.words.refusal, role: .caption, secondary: true)
                } else {
                    invite_choices(i)
                    invite_handover(i)
                    // The link shown above with its own buttons is not listed again.
                    let listed = i.pending.filter(p -> not p.shown)
                    if not listed.is_empty() {
                        ui.Section(title: i.words.pending_title) {
                            for p in listed {
                                ui.ListRow(p.title, secondary: p.whose, note: p.lasts) {
                                    trailing: {
                                        ui.Button(p.revoke, size: .small) {
                                            on press: device.revoke(i, invite: p.key)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The choices a link is made at: the part it brings someone in at, with what that part may do,
/// and who it is for.
view invite_choices(i: device.InviteSheet) {
    stack(gap: .related) {
        if not i.roles.is_empty() {
            ui.ToggleGroup(selected: i.role_at, caption: i.words.role_label) {
                for r in i.roles {
                    ui.Segment(r.label, hint: r.brings) {
                        on press: device.pick_role(i, role: r.key)
                    }
                }
            }
            if let brings = i.brings {
                ui.Text(brings, role: .caption, secondary: true)
            }
        }
        if i.asks_whose {
            ui.ToggleGroup(selected: i.whose_at, caption: i.words.for_label) {
                ui.Segment(i.words.anyone) {
                    on press: device.pick_for(i, recipient: "")
                }
                for p in i.people {
                    ui.Segment(p.name) {
                        on press: device.pick_for(i, recipient: p.key)
                    }
                }
            }
        }
        if let joined = i.joined {
            ui.Text(joined, role: .caption, secondary: true)
        }
    }
}

/// The link made at the choices: the code to scan, how long it works, and the link as text with
/// the buttons that copy it, take it back and make another; or the button that makes it. What a
/// press did is said under the press.
view invite_handover(i: device.InviteSheet) {
    stack(gap: .related) {
        if let s = i.shown {
            row(distribute: .center) {
                ui.QrCode(s.link, alt: s.alt, secret: true)
            }
            ui.Text(s.lasts, role: .caption, secondary: true)
            ui.TextInput(text: s.link, placeholder: s.link_label)
            row(gap: .tight) {
                ui.Button(s.copy, icon: .copy, role: .primary) {
                    on press: device.copy(i, link: s.link)
                }
                ui.Button(s.revoke) {
                    on press: device.revoke(i, invite: s.invite)
                }
                ui.Button(i.words.create_another) {
                    on press: device.create(i, role: i.role, recipient: i.recipient)
                }
            }
        } else {
            row {
                ui.Button(i.words.create, role: .primary) {
                    on press: device.create(i, role: i.role, recipient: i.recipient)
                }
            }
        }
        if let n = i.note {
            ui.Banner(n.text, kind: if n.bad { .error } else { .success }) {
                on dismiss: device.clear_note(i)
            }
        }
    }
}
