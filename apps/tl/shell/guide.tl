/// The shortcut guide: how to move around the desktop with what is in the person's hands, and
/// where they change the keys. It follows the input they use: the keyboard's navigation pairs,
/// essentials and notes, or the controller's buttons in the legends of the controller in their
/// hands. On the keyboard each navigation key can be changed: pressing it
/// takes the next chord as its new keys, and a changed pair can go back to its defaults. The
/// session shapes the guide from the one shortcut table its keys answer (`desktop:shortcut-guide`),
/// in the person's words; each press here is one of its actions, so an agent and a script change
/// a key the same way.
view keyboard_shortcuts_sheet() {
    let g = device.shortcut_guide
    if g.open {
        ui.ModalDialog(title: g.words.title, open: true, primary: g.words.done, width: 960.0) {
            on act_primary: device.done(g)
            on dismiss: device.done(g)
            scroll(fill) {
                stack(gap: .related) {
                    ui.Text(g.words.reopen, role: .caption, secondary: true)
                    if let h = g.host {
                        // What hosts the session keeps some keys: the rows show the ones that
                        // reach the desktop, and this says why the others do nothing.
                        ui.Text(h.note, role: .caption)
                    }
                    if let f = g.feedback {
                        // While a key listens, what to do next is one line, and how to leave it a
                        // key beside it.
                        row(gap: .group, align: .center) {
                            ui.Text(f, role: .caption)
                            if g.listening != .none {
                                row(gap: .related, align: .center) {
                                    ui.InputHint(["Escape"])
                                    ui.Text(g.words.cancel, role: .caption, secondary: true)
                                }
                            }
                        }
                    }
                    if g.modality == "controller" {
                        guide_controller(g)
                    } else {
                        guide_keys(g)
                    }
                    if let t = g.touch {
                        guide_touch(t)
                    }
                }
            }
        }
    }
}

/// The keyboard's navigation pairs, each key pressed to change it, the essentials in their groups
/// and what else to know.
view guide_keys(g: device.ShortcutGuide) {
    ui.Text(g.words.navigation, role: .subheading)
    for p in g.pairs {
        row(gap: .related, align: .center) {
            stack(min: 14rem, max: 14rem) {
                ui.Text(p.label, role: .caption)
            }
            guide_key(g, p.previous)
            ui.Text("/", role: .caption, secondary: true)
            guide_key(g, p.next)
            if p.changed {
                ui.Button(g.words.reset, size: .small) {
                    on press: device.reset(g, first: p.previous.action, second: p.next.action)
                }
            }
        }
    }
    ui.Text(g.words.essentials, role: .subheading)
    row(gap: .section, align: .start, wrap: true) {
        for e in g.groups {
            stack(gap: .related) {
                ui.Text(e.title, role: .subheading)
                for r in e.rows {
                    ui.Text(r.label, role: .caption)
                    row(gap: .related, align: .center) {
                        if r.keys.is_empty() {
                            if let act = r.action {
                                ui.Button(g.words.unassigned, size: .small, role: .plain) {
                                    on press: device.listen(g, action: act)
                                }
                            } else {
                                ui.Text(g.words.unassigned, role: .caption, secondary: true)
                            }
                        }
                        for k in r.keys {
                            if k.alternative {
                                ui.Text("/", role: .caption, secondary: true)
                            }
                            if let act = r.action {
                                ui.InputHint(k.keys, label: r.label) {
                                    on press: device.listen(g, action: act)
                                }
                            } else {
                                ui.InputHint(k.keys)
                            }
                        }
                        if r.changed {
                            if let act = r.action {
                                ui.Button(g.words.reset, size: .small) {
                                    on press: device.reset(g, first: act, second: act)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    ui.Text(g.words.pointer, role: .caption, secondary: true)
    for n in g.notes {
        ui.Text(n, role: .caption, secondary: true)
    }
}

/// One navigation key: its chord, pressed to take the next chord as its new keys.
view guide_key(g: device.ShortcutGuide, s: device.GuideShortcut) {
    ui.InputHint(s.keys, label: s.label) {
        on press: device.listen(g, action: s.action)
    }
}

/// The controller's buttons, drawn in the legends of the controller in the person's hands.
view guide_controller(g: device.ShortcutGuide) {
    ui.Text(g.words.controller_intro, role: .caption, secondary: true)
    for r in g.buttons {
        row(gap: .related, align: .center) {
            stack(min: 14rem, max: 14rem) {
                ui.Text(r.label, role: .caption)
            }
            ui.InputHint(buttons: r.first)
            if let second = r.second {
                ui.Text("/", role: .caption, secondary: true)
                ui.InputHint(buttons: second)
            }
        }
    }
}

/// The touchscreen's gestures, each drawn as the hand makes it.
view guide_touch(t: device.GuideTouch) {
    ui.Text(t.intro, role: .caption, secondary: true)
    for r in t.rows {
        row(gap: .related, align: .center) {
            stack(min: 14rem, max: 14rem) {
                ui.Text(r.label, role: .caption)
            }
            ui.InputHint(gesture: r.gesture, fingers: r.fingers)
        }
    }
}
