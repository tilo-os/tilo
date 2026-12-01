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
    // The window the session draws the screen in, in logical pixels: a display larger than it is
    // drawn clipped to it, so the lock never reaches past the window it was given.
    let window_width = space.width * space.rem
    let window_height = space.height * space.rem
    // The displays this window shows: a window smaller than the arrangement the reading names
    // shows the ones it overlaps, so a screen drawn in a phone's window stands on the display in
    // use rather than on the places of the others, which are their own windows. The working
    // display, which takes the prompt, is the first of those.
    let visible = l.screens.filter(
        s -> (s.x + s.width).to_float().min(window_width) - s.x.to_float().max(0.0) >= 1.0
            and (s.y + s.height).to_float().min(window_height) - s.y.to_float().max(0.0) >= 1.0,
    )
    let working = visible.first()
    // The height every display's clock stands against, so a smaller screen beside a larger one
    // reads its time on the same line: the working display's own, or the window's when none of
    // them stands in it.
    let clock_height = if let s = working {
        let top = s.y.to_float().max(0.0)
        let bottom = (s.y + s.height).to_float().min(window_height)
        if bottom > top { bottom - top } else { window_height }
    } else { window_height }
    layers(fill) {
        // A press on the artwork brings up the screen's own keyboard by the prompt: the screen is
        // what the person touches, wherever they touch it. The artwork fills the window the screen
        // is drawn in, whichever display that is, so a window smaller than the one the reading
        // names keeps its lock whole.
        ui.Backdrop(ground: .sign_in, fill) {
            on press: set(keyboard, true)
        }
        if l.quiet and not l.unlocking {
            // Quiet: the artwork dims, so the screen reads as resting, and the clock and the prompt
            // stay at the contrast a person reads them at. A touch anywhere wakes it.
            ui.Backdrop(ground: .scrim, fill) {
                on press: set(keyboard, true)
            }
        }
        // Every display shows the time over the artwork; the prompt stands on the one the person
        // works on, the first display this window shows. The others keep the clock and the
        // wallpaper, with no field and no caret, so only the display that takes typing shows where
        // to type. Each display is drawn as much of it as the window holds, and lays itself out by
        // its own width, so a small screen beside a large one keeps its own compact layout.
        for s in l.screens {
            // The working display is the one the prompt stands on.
            if s.x != (working?.x ?? -1) or s.y != (working?.y ?? -1) {
                let x = s.x.to_float().max(0.0)
                let y = s.y.to_float().max(0.0)
                let right = (s.x + s.width).to_float().min(window_width)
                let bottom = (s.y + s.height).to_float().min(window_height)
                if right - x >= 1.0 and bottom - y >= 1.0 {
                    stack(
                        at: .top_leading,
                        x: x,
                        y: y,
                        min: (right - x) * 1dp,
                        max: (right - x) * 1dp,
                        height: (bottom - y) * 1dp,
                    ) {
                        // A wide display's clock stands on one line with the working display's:
                        // the same share of the height down, whatever the prompt beside it holds.
                        // A phone-sized one centres it in its own room, as its prompt is.
                        if (right - x) / space.rem < 30.0 {
                            row(fill, align: .center, distribute: .center) {
                                stack(gap: .tight, align: .center) {
                                    ui.Text(l.clock, role: .display, numeric: true)
                                    ui.Text(l.date, role: .subheading, secondary: true)
                                }
                            }
                        } else {
                            stack(height: clock_height * 0.32 * 1dp) {
                            }
                            row(align: .center, distribute: .center) {
                                stack(gap: .tight, align: .center) {
                                    ui.Text(l.clock, role: .display, numeric: true)
                                    ui.Text(l.date, role: .subheading, secondary: true)
                                }
                            }
                        }
                    }
                }
            }
        }
        // The prompt stands on the working display, at that display's own size; a window that
        // holds none of the reading's displays stands the prompt on the window itself.
        if let s = working {
            let x = s.x.to_float().max(0.0)
            let y = s.y.to_float().max(0.0)
            let right = (s.x + s.width).to_float().min(window_width)
            let bottom = (s.y + s.height).to_float().min(window_height)
            stack(
                at: .top_leading,
                x: x,
                y: y,
                min: (right - x) * 1dp,
                max: (right - x) * 1dp,
                height: (bottom - y) * 1dp,
            ) {
                prompt(
                    l,
                    typed,
                    caps,
                    keyboard,
                    shifted,
                    symbols,
                    (right - x) / space.rem < 30.0,
                    (right - x) / space.rem,
                    clock_height,
                )
            }
        } else {
            prompt(
                l,
                typed,
                caps,
                keyboard,
                shifted,
                symbols,
                space.compact,
                space.width,
                window_height,
            )
        }
    }
}

/// What stands on the display the person works on: the time, who is here and the field that
/// unlocks, with what the device says along the bottom edge. Quiet, the artwork dims under it and
/// the field keeps the keyboard, so the keys that wake the screen land in it; leaving, it shows
/// the artwork alone.
template view prompt(
    l: device.Lock,
    typed: State<Text>,
    caps: State<Bool>,
    keyboard: State<Bool>,
    shifted: State<Bool>,
    symbols: State<Bool>,
    compact: Bool,
    width: Float,
    height: Float,
) {
    // The clock stands the same share of the display's height down on every display, so two
    // screens side by side read at one line. The group gutter the prompt keeps is taken off it
    // here, since the content starts inside that gutter.
    let lead = (height * 0.32 - 24.0).max(0.0)
    layers(fill, transition: .cross_fade) {
        if not l.unlocking {
            // The content takes the room above the status line, and the status keeps its own row
            // under it: at a small window or a large text the prompt never draws over what the
            // device says. The clock's lead keeps the content where it was as what stands under
            // it grows: a checking line, a refusal or the battery warning never moves the clock.
            // The device's line stands with the keys up too — the power and a battery about to
            // give out stay reachable while the pad takes the room — and the pad itself docks
            // full-bleed below the gutter, at the window's own edge, flush under the prompt: no
            // gap between them takes room the window does not have.
            stack(fill, gap: .none) {
                stack(
                    fill,
                    gap: if compact { .tight } else { .section },
                    padding: if compact { .section } else { .group },
                ) {
                    if compact {
                        // A phone's prompt takes what the status line leaves and scrolls when the
                        // words and what plays outgrow it, never drawing over the device's line,
                        // with its group centred in the room it has.
                        scroll(fill, centre: true) {
                            row(align: .center, distribute: .center) {
                                prompt_content(l, typed, caps, keyboard, compact, width)
                            }
                        }
                    } else {
                        // A monitor's prompt starts at the clock's own line and scrolls when what
                        // plays under it outgrows the room above the device's line. While the keys
                        // are up it centres in what they leave, as a phone's does: the clock's lead
                        // would push the field under the device's line, out of sight of what the
                        // keys type. It stays this one prompt either way, so the field keeps what
                        // it holds and the keyboard's focus as the keys come and go.
                        scroll(fill, centre: keyboard) {
                            stack {
                                stack(height: (if keyboard { 0.0 } else { lead }) * 1dp) {
                                }
                                row(align: .center, distribute: .center) {
                                    prompt_content(l, typed, caps, keyboard, compact, width)
                                }
                            }
                        }
                    }
                    status_row(l, keyboard, compact, width)
                }
                if keyboard {
                    // The pad stands as tall as its own rows, directly under the prompt, and
                    // takes no share of the room: what the window has to spare is the prompt's,
                    // which stays centred in it. It stands outside the prompt's gutter, so a
                    // phone's ten columns reach the width a finger presses; a wider screen holds
                    // it at a hand's span, centred under the prompt it types into.
                    row(distribute: .center) {
                        touch_keys(l, typed, keyboard, shifted, symbols)
                    }
                }
            }
        }
    }
}

/// The prompt's parts, at a readable width on a wide screen and all the room a narrow one gives
/// them: a fixed width wider than the window would scroll the prompt sideways.
template view prompt_content(
    l: device.Lock,
    typed: State<Text>,
    caps: State<Bool>,
    keyboard: State<Bool>,
    compact: Bool,
    width: Float,
) {
    let budget = if width < 26.0 { width * space.rem * 1dp } else { 26.0 * space.rem * 1dp }
    // Every part takes the prompt's width, so the field is a field and not a column of a letter's
    // width; the words stand in the middle of it. The clock, the person and the field read as
    // groups, so the same rhythm separates them on a phone as on a monitor, and the parts of one
    // group stand closer than the groups do.
    stack(gap: if compact { .section } else { .group }, align: .stretch, max: budget) {
        row(align: .center, distribute: .center) {
            stack(gap: .tight, align: .center) {
                ui.Text(l.clock, role: .display, numeric: true)
                ui.Text(l.date, role: .subheading, secondary: true)
            }
        }
        // Who is here and the field that unlocks read as one group, closer to each other than to
        // the clock over them or what plays under them.
        stack(gap: if compact { .tight } else { .related }, align: .stretch) {
            if l.person.trim() != "" {
                // The face stands over the name on a wide screen: a name longer than the line
                // takes two centred lines of the room the prompt has, and the rest ends in an
                // ellipsis, so no word is ever broken and both widths behave alike. A phone keeps
                // the face beside the name, where it takes a line rather than two, and the name
                // takes what the face leaves, so the pair stands centred on the column and a long
                // name never pushes the face off the screen's edge.
                if compact {
                    // The pair stands on the column: the face and the gap leave the name the
                    // rest, which wraps inside it rather than pushing the pair off the screen's
                    // edge. A long name takes a third line before it is elided.
                    row(
                        gap: .related,
                        align: .center,
                        distribute: .center,
                        max: (width * space.rem - 32.0) * 1dp,
                    ) {
                        ui.Avatar(name: l.person, colour: l.colour, size: .regular)
                        ui.Text(l.person, role: .title, lines: 3, align: .center)
                    }
                } else {
                    row(align: .center, distribute: .center) {
                        stack(gap: .related, align: .center) {
                            ui.Avatar(name: l.person, colour: l.colour, size: .large)
                            ui.Text(l.person, role: .large_title, lines: 2, align: .center)
                        }
                    }
                }
            }
            row(align: .center) {
                password(l, typed, caps, keyboard)
            }
            notice(l, caps)
        }
        if let m = l.media {
            row(align: .center) {
                playing(l, m)
            }
        }
    }
}

/// The one password field. What is typed goes to the session as it is typed, and puts the
/// screen's own keyboard away: the person has one. Enter asks the session to unlock; a refused
/// password marks the field and says why under it, and Escape empties it.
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
        invalid: l.error != .none,
        fill,
    ) {
        on changed(t): device.type_password(l, password: t).then(set(keyboard, false))
        // The attempt leaves with the session when it is handed over: a refusal says why under an
        // empty field, so the next try is a new word rather than one appended to the last, and the
        // eye never reveals an attempt that already went.
        on submit: ask_unlock(l, typed).then(set(typed, ""))
        on cancel: set(typed, "")
        on caps_lock(held): set(caps, held)
    }
}

/// What the field says under itself: why the last password did not unlock, the check in flight,
/// or Caps Lock. The line is always held, so a word appearing never moves what stands on the
/// screen, and each word is announced as it takes the line.
template view notice(l: device.Lock, caps: State<Bool>) {
    stack(height: 1.5rem, align: .center) {
        if let why = l.error {
            let said = match why {
                .no_password => std.say("Type your password to unlock."),
                .wrong_password => std.say("Wrong password."),
                .unavailable => std.say(
                    "The password could not be checked. The screen stays locked.",
                ),
            }
            row(gap: .related, align: .center) {
                ui.Icon(.circle_alert, size: .small, tone: .danger)
                ui.Text(said, role: .caption, live: .polite)
            }
        } else if l.checking {
            ui.Spinner(label: "Checking…", beside: .caption)
        } else if caps {
            row(gap: .related, align: .center) {
                ui.Icon(.arrow_big_up, size: .small, tone: .warning)
                ui.Text("Caps Lock is on", role: .caption, live: .polite)
            }
        } else {
            ui.Text(" ", role: .caption)
        }
    }
}

/// Ask the session to check what was typed: an empty field has nothing to hand over.
action ask_unlock(l: device.Lock, typed: Text) (label: "Unlock") {
    if typed != "" { device.unlock(l) }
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
        position: m.position.to_float(),
        duration: m.length.to_float(),
        panel: true,
        fill,
    ) {
        // The band floats on the sign-in artwork: its own plate gives the inset a reason and
        // keeps the song's words on the surface they were measured against.
        on act_play_pause: device.play_pause(l)
        on act_previous: device.previous_track(l)
        on act_next: device.next_track(l)
    }
}

/// What the device says about itself, and what the session lets this screen do about it: the
/// person's news first, then the link, the charge, the keyboard layout and the power. A narrow
/// screen keeps the news and what switches things on one centred line, and the keys and the power
/// on another, the power's words under its glyphs as a phone's are.
template view status_row(l: device.Lock, keyboard: State<Bool>, compact: Bool, width: Float) {
    if compact {
        // A phone's cells take the same share of the column, so the glyphs and the words under
        // them stand at one pitch whatever each says. At a large text two stand on a line and
        // the row takes two, so a word as long as "Keyboard" still reads whole.
        let per_row = if space.rem > 18.0 { 2.0 } else { 4.0 }
        let column = width * space.rem - 32.0
        let cell = ((column - (per_row - 1.0) * 8.0) / per_row - 1.0).max(44.0)
        let cell_width = cell * 1dp
        stack(gap: .tight, align: .stretch) {
            // A battery about to give out is the device speaking, not the password field's
            // verdict: it stands where the news stands, so its words appearing never move the
            // prompt over it. With the keys up the news keeps its room for the power's row: what
            // unlocks and what turns the machine off stay in reach of a finger.
            if failing(l) {
                row(gap: .tight, align: .center, distribute: .center, wrap: true) {
                    ui.Text(
                        "Battery at {battery_percent(l)}%. Plug in to keep this machine running.",
                        role: .caption,
                        align: .center,
                        live: .polite,
                    )
                }
            } else if not keyboard {
                row(gap: .related, align: .center, distribute: .center, wrap: true) {
                    if l.status.notifications > 0 {
                        // The news reads as one cell the size of the row's other cells: a glyph and
                        // its count never make a smaller target beside them.
                        row(gap: .tight, align: .center, min: 44dp, height: 44dp) {
                            ui.Icon(
                                .bell,
                                size: .small,
                                description: if l.status.notifications == 1 {
                                    "1 notification"
                                } else { "{l.status.notifications} notifications" },
                            )
                            ui.Badge(count: l.status.notifications)
                        }
                    }
                    if let link = l.status.link {
                        ui.Icon(
                            if link.kind == .wired {
                                .ethernet_port
                            } else if link.kind == .wifi { .wifi } else { .wifi_off },
                            size: .small,
                            description: link.name ?? "",
                        )
                    }
                    if let b = l.status.battery {
                        row(gap: .tight, align: .center) {
                            ui.Charge(
                                b.percent ?? 0,
                                charging: b.charging,
                                size: .small,
                                description: if let p = b.percent { "{p}%" } else { "" },
                            )
                            if let p = b.percent {
                                ui.Text("{p}%", role: .caption, secondary: true)
                            }
                        }
                    }
                    if l.status.layouts > 1 {
                        // The layout the person types in, quiet beside the device's other words; a
                        // press switches to the next one.
                        ui.Chip(
                            l.status.layout ?? "",
                            description: "Switch to {l.status.next_layout ?? ""}",
                            min: 48dp,
                        ) {
                            on press: device.next_layout(l)
                        }
                    }
                }
            }
            row(gap: .related, align: .start, distribute: .center, wrap: true) {
                // The keys stand on the power's own glyph line, words under them as the rest, and
                // every cell keeps the same width so the row's pitch is even whatever its words:
                // a word that wraps under one cell never drops that cell's glyph below the rest.
                stack(gap: .tight, align: .center, min: cell_width, max: cell_width) {
                    ui.Button(
                        "On-screen keyboard",
                        icon: .keyboard,
                        icon_only: true,
                        size: .small,
                        toggled: .some(keyboard),
                    ) {
                        on press: set(keyboard, not keyboard)
                    }
                    ui.Text("Keyboard", role: .caption, secondary: true)
                }
                if l.status.power {
                    stack(gap: .tight, align: .center, min: cell_width, max: cell_width) {
                        ui.Button("Suspend", icon: .moon, icon_only: true, size: .small) {
                            on press: device.suspend(l)
                        }
                        ui.Text("Sleep", role: .caption, secondary: true)
                    }
                    stack(gap: .tight, align: .center, min: cell_width, max: cell_width) {
                        ui.Button("Restart", icon: .rotate_ccw, icon_only: true, size: .small) {
                            on press: device.restart(l)
                        }
                        ui.Text("Restart", role: .caption, secondary: true)
                    }
                    stack(gap: .tight, align: .center, min: cell_width, max: cell_width) {
                        ui.Button("Shut down", icon: .power, icon_only: true, size: .small) {
                            on press: device.shut_down(l)
                        }
                        ui.Text("Off", role: .caption, secondary: true)
                    }
                }
            }
        }
    } else {
        // The words stand together in the middle, as one line: a wide window spreads nothing
        // across itself that a person reads as one sentence about the device. A battery about to
        // give out stands above them, where it takes the room it needs.
        stack(gap: .tight, align: .center) {
            if failing(l) {
                row(gap: .tight, align: .center, distribute: .center, wrap: true) {
                    ui.Text(
                        "Battery at {battery_percent(l)}%. Plug in to keep this machine running.",
                        role: .caption,
                        align: .center,
                        live: .polite,
                    )
                }
            }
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
                    // Which network the machine is on is the machine's own business on a locked
                    // screen: the glyph says there is a link, and only a screen reader is told its
                    // name.
                    ui.Icon(
                        if link.kind == .wired {
                            .ethernet_port
                        } else if link.kind == .wifi { .wifi } else { .wifi_off },
                        size: .small,
                        description: link.name ?? "",
                    )
                }
                if let b = l.status.battery {
                    row(gap: .tight, align: .center) {
                        ui.Charge(
                            b.percent ?? 0,
                            charging: b.charging,
                            size: .small,
                            description: if let p = b.percent { "{p}%" } else { "" },
                        )
                        if let p = b.percent {
                            ui.Text("{p}%", role: .caption, secondary: true)
                        }
                    }
                }
                if l.status.layouts > 1 {
                    ui.Chip(
                        l.status.layout ?? "",
                        description: "Switch to {l.status.next_layout ?? ""}",
                        min: 48dp,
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
    }
}

// ---------------------------------------------------------------- the touch keyboard
/// The screen's own keyboard, for unlocking by touch: what a key types goes into the one field,
/// Unlock asks the session to check it, and Shift and the symbols key change the keys.
template view touch_keys(
    l: device.Lock,
    typed: State<Text>,
    keyboard: State<Bool>,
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
            .then(set(keyboard, key_at(symbols, i) != "!hide"))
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
            ["!symbols", ",", "!space", ".", "!hide", "!return"],
        ]
    } else {
        [
            ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
            ["a", "s", "d", "f", "g", "h", "j", "k", "l"],
            ["!shift", "z", "x", "c", "v", "b", "n", "m", "!backspace"],
            ["!symbols", ",", "!space", ".", "!hide", "!return"],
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
            width: 4.0,
            row: r,
            column: c,
            holds: [],
        )
    } else if key == "!hide" {
        // A touch-only person puts the keys away with a key of their own: the pad covers the
        // ground, so nothing else they can reach hides it.
        ui.PadKey.key(
            label: std.say("Hide keyboard"),
            name: std.say("Hide keyboard"),
            icon: "keyboard",
            tone: .modifier,
            width: 1.0,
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
