app so.tilo.lock "Lock screen" (
    icon: .lock,
    category: .system,
    tagline: "Keeps the session until your password unlocks it",
    keywords: ["lock", "lock screen", "unlock", "password", "sperrbildschirm", "entsperren"],
)

use so.tilo.device as device

// The lock screen is a view of the session's `lock` reading: the time, whose session this is,
// what the device says about itself and what plays. The session draws this build's copy of it
// over every display while the session is locked, and nothing a person installed or bound draws
// it in its place. What is typed goes to the session as it is typed (`type_password`) and
// `unlock` asks the session to check it: only that check lifts the lock, whatever this view
// shows.
// ---------------------------------------------------------------- the screen
/// The lock screen: the artwork on every display, and the prompt on the one the person works on.
/// It goes quiet when no one touched it for a while, and leaves once a password unlocked it.
view lock(l: device.Lock) screen "Lock screen" {
    state typed: Text = ""
    state caps: Bool = false
    state keyboard: Bool = false
    state shifted: Bool = false
    state symbols: Bool = false
    // The arrangement every display makes, and the room this window has: a window smaller than
    // the arrangement stands on one display, and shows that display across itself rather than
    // the places of the others, which are their own windows.
    let union_w = l.screens.map(s -> s.x + s.width).sort_by(v -> 0 - v).first() ?? 0
    let union_h = l.screens.map(s -> s.y + s.height).sort_by(v -> 0 - v).first() ?? 0
    let fits = not l.screens.is_empty()
        and union_w.to_float() <= space.width * space.rem
        and union_h.to_float() <= space.height * space.rem
    layers(fill) {
        // A press on the artwork, on any display, brings up the screen's own keyboard by the prompt:
        // the screen is what the person touches, wherever they touch it.
        if l.screens.is_empty() or not fits {
            ui.Backdrop(ground: .sign_in, fill) {
                on press: set(keyboard, true)
            }
        } else {
            for s in l.screens {
                stack(
                    at: .top_leading,
                    x: s.x.to_float(),
                    y: s.y.to_float(),
                    min: s.width.to_float() * 1dp,
                    max: s.width.to_float() * 1dp,
                    height: s.height.to_float() * 1dp,
                ) {
                    ui.Backdrop(ground: .sign_in, fill) {
                        on press: set(keyboard, true)
                    }
                }
            }
        }
        if fits {
            if let s = l.screens.first() {
                stack(
                    at: .top_leading,
                    x: s.x.to_float(),
                    y: s.y.to_float(),
                    min: s.width.to_float() * 1dp,
                    max: s.width.to_float() * 1dp,
                    height: s.height.to_float() * 1dp,
                ) {
                    prompt(l, typed, caps, keyboard, shifted, symbols)
                }
            }
        } else {
            // One display is the whole window: the prompt takes it, so its column is read at
            // the window's width rather than at the widest it could be, and what the device says
            // stands at the window's own foot.
            stack(fill, height: space.height * space.rem) {
                prompt(l, typed, caps, keyboard, shifted, symbols)
            }
        }
    }
}

/// What stands on the display the person works on: the time, who is here and the field that
/// unlocks, with what the device says along the bottom edge. Quiet, the artwork fades in over it
/// and the field keeps the keyboard, so the keys that wake the screen land in it; leaving, it
/// shows the artwork alone.
template view prompt(
    l: device.Lock,
    typed: State<Text>,
    caps: State<Bool>,
    keyboard: State<Bool>,
    shifted: State<Bool>,
    symbols: State<Bool>,
) {
    // The display this prompt stands on, in the room the view is given: the column and the
    // facts under it take the window's own width, never the width their words ask for.
    let room_w = space.width * space.rem
    let room_h = space.height * space.rem
    layers(fill, transition: .cross_fade) {
        if not l.unlocking {
            // The prompt and what the device says stand in the window's column, the one above
            // the other: the facts wrap at the foot without covering the field.
            stack(align: .stretch, min: room_w * 1dp, max: room_w * 1dp, height: room_h * 1dp) {
                // The prompt scrolls in the room above the foot: a phone with large text has
                // more to say than it can show, and the field is never cut off by the foot.
                scroll(fill) {
                    row(fill, align: .center, distribute: .center, padding: .group) {
                        stack(gap: .group, align: .center, max: 26rem, fill) {
                            stack(gap: .tight, align: .center) {
                                ui.Text(l.clock, role: .display, numeric: true)
                                ui.Text(l.date, role: .subheading, secondary: true)
                            }
                            if l.person.trim() != "" {
                                stack(gap: .related, align: .center) {
                                    ui.Avatar(name: l.person, colour: l.colour)
                                    ui.Text(l.person, role: .large_title)
                                }
                            }
                            password(l, typed, caps, keyboard)
                            notice(l, caps)
                            if let m = l.media {
                                playing(l, m)
                            }
                        }
                    }
                }
                // A row takes the window's width and the column in it stretches what it holds:
                // a screen with many facts under it wraps them rather than running off its edge.
                row {
                    stack(fill, gap: .section, align: .stretch, padding: .group) {
                        if keyboard {
                            touch_keys(l, typed, shifted, symbols)
                        }
                        status_row(l, keyboard)
                    }
                }
            }
        }
        if l.quiet and not l.unlocking {
            ui.Backdrop(ground: .sign_in, fill) {
                on press: set(keyboard, true)
            }
        }
    }
}

/// The one password field. What is typed goes to the session as it is typed, and puts the
/// screen's own keyboard away: the person has one. Enter asks the session to unlock; a refused
/// password marks the field, and Escape empties it.
template view password(
    l: device.Lock,
    typed: State<Text>,
    caps: State<Bool>,
    keyboard: State<Bool>,
) {
    ui.TextInput(
        bind: typed,
        placeholder: "Password",
        secret: true,
        autofocus: true,
        read_only: l.checking,
        invalid: l.error != .none,
        fill,
    ) {
        on changed(t): device.type_password(l, password: t).then(set(keyboard, false))
        on submit: ask_unlock(l, typed).then(set(typed, ""))
        on cancel: set(typed, "")
        on caps_lock(held): set(caps, held)
    }
}

/// Ask the session to check what was typed: an empty field has nothing to hand over.
action ask_unlock(l: device.Lock, typed: Text) (label: "Unlock") {
    if typed != "" { device.unlock(l) }
}

/// The line under the field: why the last password did not unlock, the check in flight, a
/// battery about to give out, or Caps Lock. The room for it is kept, so the field never moves
/// when there is something to say.
template view notice(l: device.Lock, caps: State<Bool>) {
    stack(height: 1.5rem, align: .center) {
        if let error = l.error {
            row(gap: .related, align: .center) {
                ui.Icon(.circle_alert, size: .small, tone: .danger)
                ui.Text(error, role: .caption, live: .polite)
            }
        } else if l.checking {
            ui.Spinner(label: "Checking…", beside: .caption)
        } else if failing(l) {
            row(gap: .related, align: .center) {
                ui.Icon(.battery, size: .small, tone: .danger)
                ui.Text(
                    "Battery at {battery_percent(l)}%. Plug in to keep this machine running.",
                    role: .caption,
                    live: .polite,
                )
            }
        } else if caps {
            row(gap: .related, align: .center) {
                ui.Icon(.arrow_big_up, size: .small, tone: .warning)
                ui.Text("Caps Lock is on", role: .caption, live: .polite)
            }
        }
    }
}

/// Whether the battery is about to give out.
fn failing(l: device.Lock) -> Bool {
    if let b = l.status.battery { b.failing } else { false }
}

/// How full the battery is, in percent.
fn battery_percent(l: device.Lock) -> Int {
    if let b = l.status.battery { b.percent ?? 0 } else { 0 }
}

/// What plays, and the controls the player allows: nothing the song is behind, so a locked screen
/// leaks no more of the session than its name.
template view playing(l: device.Lock, m: device.Media) {
    ui.MediaTransport(
        title: m.title,
        subtitle: m.subtitle,
        art: m.artwork,
        playing: m.playing,
        idle: not m.can_toggle and not m.can_previous and not m.can_next,
        can_previous: m.can_previous,
        can_next: m.can_next,
    ) {
        on act_play_pause: device.play_pause(l)
        on act_previous: device.previous_track(l)
        on act_next: device.next_track(l)
    }
}

/// What the device says about itself, and what the session lets this screen do about it: the
/// person's news first, then the link, the battery, the keyboard layout and the power.
template view status_row(l: device.Lock, keyboard: State<Bool>) {
    row(gap: .sibling, align: .center, distribute: .center, wrap: true) {
        if l.status.notifications > 0 {
            row(gap: .tight, align: .center) {
                ui.Icon(.bell, size: .small)
                ui.Text(
                    if l.status.notifications == 1 {
                        "1 notification"
                    } else { "{l.status.notifications} notifications" },
                    role: .caption,
                    secondary: true,
                )
            }
        }
        if let link = l.status.link {
            row(gap: .tight, align: .center) {
                ui.Icon(
                    if link.kind == .wired {
                        .ethernet_port
                    } else if link.kind == .wifi { .wifi } else { .wifi_off },
                    size: .small,
                )
                if let name = link.name {
                    ui.Text(name, role: .caption, secondary: true)
                }
            }
        }
        if let b = l.status.battery {
            row(gap: .tight, align: .center) {
                ui.Icon(if b.charging { .battery_charging } else { .battery }, size: .small)
                if let p = b.percent {
                    ui.Text("{p}%", role: .caption, secondary: true)
                }
            }
        }
        if l.status.layouts > 1 {
            ui.Button(
                l.status.layout ?? "",
                size: .small,
                description: "Switch to {l.status.next_layout ?? ""}",
            ) {
                on press: device.next_layout(l)
            }
        }
        ui.Button(
            "On-screen keyboard",
            icon: .keyboard,
            icon_only: true,
            size: .small,
            toggled: .some(keyboard),
        ) {
            on press: set(keyboard, not keyboard)
        }
        if l.status.power {
            ui.Button("Suspend", icon: .moon, icon_only: true, size: .small) {
                on press: device.suspend(l)
            }
            ui.Button("Restart", icon: .rotate_ccw, icon_only: true, size: .small) {
                on press: device.restart(l)
            }
            ui.Button("Shut down", icon: .power, icon_only: true, size: .small) {
                on press: device.shut_down(l)
            }
        }
    }
}

// ---------------------------------------------------------------- the touch keyboard
/// The screen's own keyboard, for unlocking by touch: what a key types goes into the one field,
/// Unlock asks the session to check it, and Shift and the symbols key change the keys.
template view touch_keys(
    l: device.Lock,
    typed: State<Text>,
    shifted: State<Bool>,
    symbols: State<Bool>,
) {
    ui.KeyPad(
        pad_keys(shifted, symbols),
        caps: shifted,
        secret: true,
        label: .some("On-screen keyboard"),
        max: 40rem,
        fill,
    ) {
        on press(i): touch_asks(l, i, typed, shifted, symbols)
            .then(set(typed, field_after(typed, shifted, symbols, i)))
            .then(set(shifted, key_at(symbols, i) == "!shift" and not shifted))
            .then(
                set(symbols, if key_at(symbols, i) == "!symbols" { not symbols } else { symbols }),
            )
    }
}

/// What a key of the touch keyboard asks of the session: Unlock asks it to check what was typed,
/// and a key that changed the field hands it what the field holds now.
action touch_asks(l: device.Lock, i: Int, was: Text, shifted: Bool, symbols: Bool) (
    label: "Press a key",
) {
    let key = key_at(symbols, i)
    let next = typed_after(was, shifted, key)
    if key == "!return" {
        ask_unlock(l, was)
    } else if next != was { device.type_password(l, password: next) }
}

/// The key at `i` of the touch keyboard, its rows read in order.
fn key_at(symbols: Bool, i: Int) -> Text {
    keys_of(symbols).at(i) ?? ""
}

/// What the field holds after the key at `i`: Unlock empties it, as the session holds the
/// password then.
fn field_after(typed: Text, shifted: Bool, symbols: Bool, i: Int) -> Text {
    let key = key_at(symbols, i)
    if key == "!return" { "" } else { typed_after(typed, shifted, key) }
}

/// What the field holds after the key `key`, from `typed`.
fn typed_after(typed: Text, shifted: Bool, key: Text) -> Text {
    if key == "!backspace" {
        if typed.is_empty() { "" } else { typed.slice(0, typed.len() - 1) }
    } else if key == "!space" {
        typed + " "
    } else if key.starts_with("!") {
        typed
    } else if shifted { typed + key.upper() } else { typed + key }
}

/// The keys, row by row: the letters or the symbols, Shift and Backspace beside the last row, and
/// the symbols key, the space bar and Unlock under them.
fn key_rows(symbols: Bool) -> List<List<Text>> {
    if symbols {
        [
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            ["@", "#", "$", "_", "&", "-", "+", "(", ")", "/"],
            ["!shift", "%", "*", "\"", "'", ":", ";", "!", "?", "!backspace"],
            ["!symbols", ",", "!space", ".", "!return"],
        ]
    } else {
        [
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
            ["a", "s", "d", "f", "g", "h", "j", "k", "l"],
            ["!shift", "z", "x", "c", "v", "b", "n", "m", "!backspace"],
            ["!symbols", ",", "!space", ".", "!return"],
        ]
    }
}

/// Every key, in reading order: what the pad's indices count.
fn keys_of(symbols: Bool) -> List<Text> {
    key_rows(symbols).flat_map(r -> r)
}

/// The keys as the pad draws them.
fn pad_keys(shifted: Bool, symbols: Bool) -> List<ui.PadKey> {
    let rows = key_rows(symbols)
    rows.flat_map(
        row -> row.map(
            key -> pad_key(key, shifted, symbols, rows.index_of(row) ?? 0, row.index_of(key) ?? 0),
        ),
    )
}

/// One key as the pad draws it.
fn pad_key(key: Text, shifted: Bool, symbols: Bool, r: Int, c: Int) -> ui.PadKey {
    if key == "!shift" {
        ui.PadKey.key(
            label: std.say("Shift"),
            name: std.say("Shift"),
            icon: "arrow-big-up",
            tone: if shifted { .active } else { .modifier },
            width: 1.5,
            row: r,
            column: c,
            holds: [],
        )
    } else if key == "!backspace" {
        ui.PadKey.key(
            label: std.say("Backspace"),
            name: std.say("Backspace"),
            icon: "delete",
            tone: .modifier,
            width: 1.5,
            row: r,
            column: c,
            holds: [],
            repeat: true,
        )
    } else if key == "!symbols" {
        ui.PadKey.key(
            label: if symbols { "abc" } else { "?123" },
            name: if symbols { std.say("Letters") } else { std.say("Symbols") },
            icon: "",
            tone: .modifier,
            width: 1.5,
            row: r,
            column: c,
            holds: [],
        )
    } else if key == "!space" {
        ui.PadKey.key(
            label: "",
            name: std.say("Space"),
            icon: "",
            tone: .plain,
            width: 5.0,
            row: r,
            column: c,
            holds: [],
        )
    } else if key == "!return" {
        ui.PadKey.key(
            label: std.say("Unlock"),
            name: std.say("Unlock"),
            icon: "corner-down-left",
            tone: .primary,
            width: 1.5,
            row: r,
            column: c,
            holds: [],
        )
    } else {
        ui.PadKey.key(
            label: if shifted { key.upper() } else { key },
            name: if shifted { key.upper() } else { key },
            icon: "",
            tone: .plain,
            width: 1.0,
            row: r,
            column: c,
            holds: [],
        )
    }
}
