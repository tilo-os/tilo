/// The shell's own cards over the windows: the emoji picker, what this computer is, and the keys
/// a held Super reaches. Each is the session's to say (`device.overlays`) and this package's to
/// draw, so a person sees the same picker, sheet and key card on a shell that draws the screen as
/// on one that does not.
///
/// The emoji picker: the toolkit's one card, with its search, groups, tones and recents, opened by
/// its chord. It is the shell's view while the shell draws the screen, so it takes the keys the
/// person types into it, and each pick it reports is written into the field they were typing in,
/// exactly as the picker's button in an app writes one.
view emoji_card() {
    ui.EmojiPane(open: true) {
        on pick(e: Text): device.pick_emoji(device.overlays, text: e)
        on dismiss: device.close_emoji(device.overlays)
    }
}

/// What this computer is: its name, the Tilo it runs, where to read about it, and the settings
/// pages with every other detail. A sheet over the windows, as the chrome's `about` verb opens it;
/// Escape or Close takes it away.
view about_sheet() {
    if let a = device.overlays.about_sheet {
        about_card(a)
    }
}

/// The person's own desktop is kept on their own devices, and none of them answered: a page that
/// shows it on another member's computer has nothing of theirs to show, and shows nothing of this
/// computer's in its place. The band says so where their windows would stand, and trying again
/// asks their devices once more.
view unreachable_sheet() {
    ui.EmptyState(
        "Your devices aren't reachable",
        message: "Your desktop is kept on your own devices, and none of them answered. This computer keeps no copy of it. Switch one of them on, or check that it is online.",
        icon: .cloud_off,
        action: "Try again",
    ) {
        on act: device.show_surface(device.overlays, surface: "unreachable")
    }
}

/// The About sheet's content, as the session reads what this computer is.
view about_card(a: device.AboutSheet) {
    ui.ModalDialog(
        title: a.title,
        description: if a.heading != "" { a.heading } else { a.version },
        open: true,
        primary: "Updates",
        secondary: "Close",
    ) {
        on act_primary: session
            .open_settings(link: "settings://updates")
            .then(session.about(open: false))
        on act_secondary: session.about(open: false)
        on dismiss: session.about(open: false)
        stack(gap: .tight) {
            if a.heading != "" {
                ui.Text(a.heading, role: .subheading)
            }
            ui.Text(a.version, role: .caption, secondary: true)
            if a.home != "" {
                ui.Link(a.home)
            }
            // Where to read the code and where its people talk: what a person looks for under
            // "About", beside where to read about it.
            for l in a.links {
                ui.Link(l.url, label: l.label)
            }
            ui.Button("All details", icon: .info) {
                on press: session
                    .open_settings(link: "settings://about")
                    .then(session.about(open: false))
            }
        }
    }
}

/// The keys a held Super reaches, at the foot of the display the person works on: one column per
/// group, the group's title over its chords and what each does. It is a picture: it takes no focus,
/// no key and no pointer, so every chord still runs while it shows, and letting Super go puts it
/// away.
view peek_card(p: device.Peek) {
    row(at: .bottom, fill, align: .center, distribute: .center, padding: .group) {
        ui.Card {
            row(gap: .section, align: .start, wrap: true) {
                for g in p.groups {
                    stack(gap: .tight) {
                        ui.Text(g.title, role: .caption, secondary: true)
                        ui.KeyHints {
                            for h in g.hints {
                                ui.KeyHint(h.keys, h.label)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The power menu: what this session may do to itself and this computer — locking, logging out,
/// switching user, sleeping, restarting or shutting down — as rows under the control that opened
/// it: the quick settings' Power button, else the bar's trailing end for one a key or an agent
/// opened. The session says what it offers and each row is its own action (`desktop:power-menu`),
/// so what a press does, the question a destructive one asks first and what an agent can ask for
/// are one thing.
view power_sheet() {
    let m = device.power_menu
    // A question one of its rows asked stands where the menu stood: the menu steps aside until
    // the person answers it, and comes back if they decline.
    if m.open and asked_elsewhere().is_empty() {
        // The menu stands where the session's surface stack holds it — the room the bar leaves,
        // under its trailing end — so a press on a row is the row's, never a press outside the
        // surface that takes the menu down.
        let room = device.room
        let width = 380.0.min(room.width)
        ui.FloatingPanel(label: "Power", width: width, x: room.x + room.width - width, y: room.y) {
            stack(gap: .tight) {
                ui.Text("Power", role: .caption, secondary: true)
                for e in m.offers {
                    if e == "lock" {
                        ui.Button("Lock", icon: .lock, role: .plain) {
                            on press: device.power_lock(m)
                        }
                    } else if e == "log-out" {
                        ui.Button("Log out", icon: .arrow_right, role: .plain) {
                            on press: device.power_log_out(m)
                        }
                    } else if e == "switch-user" {
                        ui.Button("Switch user", icon: .users, role: .plain) {
                            on press: device.power_switch_user(m)
                        }
                    } else if e == "suspend" {
                        ui.Button("Sleep", icon: .moon, role: .plain) {
                            on press: device.power_suspend(m)
                        }
                    } else if e == "restart" {
                        ui.Button("Restart", icon: .rotate_cw, role: .plain) {
                            on press: device.power_restart(m)
                        }
                    } else if e == "shut-down" {
                        ui.Button("Shut down", icon: .power, role: .plain) {
                            on press: device.power_shut_down(m)
                        }
                    }
                }
            }
        }
    }
}

/// The question a risky display change asks: keep it, put the previous layout back, or keep it
/// and stop asking about the tool that made it. It stands on every display at once, so it is seen
/// even when the change blanked one of them, and over everything the person had open. Keep has
/// the keyboard (Enter keeps), Escape reverts, and running out of time reverts. The words are the
/// session's, in the person's language, and so is the countdown; each answer is the question's
/// own action (`desktop:display-confirm`), and keeping is the person's to give.
view display_confirm_sheet() {
    let q = device.display_confirm
    if q.open {
        ui.ModalDialog(
            title: q.title,
            icon: .monitor,
            description: q.description,
            open: true,
            primary: q.keep,
            secondary: q.revert,
            tertiary: q.trust,
            primary_enabled: not q.answering,
        ) {
            on act_primary: device.keep(q)
            on act_secondary: device.revert(q)
            on act_tertiary: device.keep_and_trust(q)
            on dismiss: device.revert(q)
            ui.Text(q.status, role: .caption, secondary: true)
        }
    }
}

/// The question logging out or shutting down asks while an app holds work that is not saved: what
/// is about to happen, the apps that would lose work in their own words, and the two answers. It
/// stands over everything the person had open. Losing unsaved work is not something Enter
/// presses, so the way out is the safe answer; Escape stays. The words are the session's, and
/// each answer is the question's own action (`desktop:power-hold`).
view power_hold_sheet() {
    let q = device.power_hold
    if q.open {
        ui.ModalDialog(
            title: q.title,
            icon: .power,
            description: q.body,
            open: true,
            primary: q.carry,
            secondary: q.cancel,
            destructive: true,
        ) {
            on act_primary: device.carry(q)
            on act_secondary: device.cancel(q)
            on dismiss: device.cancel(q)
            ui.Text(q.body)
        }
    }
}
