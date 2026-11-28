/// The hardware keys' readout, as the session publishes it (`device.osd`): the level a volume,
/// brightness or backlight key just set, or the state an airplane, night-light or transport key
/// just switched, named on the display whose key changed it and gone a moment after the last
/// press.
///
/// It stands at the foot of the screen, centred, over whatever the shell shows there, and moves to
/// the top edge while the person types where it would stand, so it covers no caret. It takes
/// neither the pointer nor the keyboard: a person reads it and goes on.
///
/// `ui.Readout` draws it, so it comes in and goes on one spring, its bar follows each reading from
/// where it is drawn, and a person who cannot see it is told the line from the live region it
/// keeps while it stands. A readout once raised keeps its place in the tree while it fades out, so
/// the words it leaves with are the words it came in with; nothing stands before the first key
/// answers.
view osd_pill() {
    let o = device.osd
    // The glyph the session names for a level, where it names one; a mode picks its own below.
    let named = o.glyph ?? ""
    if o.kind != "" {
        row(fill, align: .center, distribute: .center) {
            ui.Readout(
                osd_name(o),
                value: osd_value_field(o),
                value_widest: osd_widest(o),
                level: osd_fill(o),
                glyph: if named == "headphones" {
                    .headphones
                } else if named == "display" {
                    .monitor
                } else if named == "keyboard" {
                    .keyboard
                } else if o.kind == "brightness" {
                    .sun
                } else if o.kind == "keyboard-backlight"
                    or o.kind == "captured-keys"
                    or o.kind == "input-source" {
                    .keyboard
                } else if o.kind == "microphone" {
                    if o.on { .mic } else { .mic_off }
                } else if o.kind == "airplane-mode" {
                    if o.on { .wifi_off } else { .wifi }
                } else if o.kind == "touchpad" {
                    .mouse
                } else if o.kind == "night-light" {
                    .moon
                } else if o.kind == "do-not-disturb" {
                    if o.on { .bell_off } else { .bell }
                } else if o.kind == "magnifier" {
                    .zoom_in
                } else if o.kind == "pointer-released" {
                    .hand
                } else if o.kind == "play" {
                    .play
                } else if o.kind == "pause" {
                    .pause
                } else if o.kind == "next-track" {
                    .skip_forward
                } else if o.kind == "previous-track" {
                    .skip_back
                } else if o.kind == "stop" {
                    .square
                } else if o.kind == "no-backlight" {
                    .monitor
                } else if o.kind == "daemon" {
                    .refresh
                } else if o.kind == "volume" {
                    if o.on { .volume_2 } else { .volume_x }
                } else { .info },
                glyph_ink: if osd_warns(o) { .warn } else if osd_off(o) { .dim } else { .lit },
                value_dim: o.kind == "volume" and not o.on,
                chord: o.chord,
                visible: o.visible,
                spoken: osd_spoken(o),
            )
        }
    }
}

/// What the readout is about: the device a level names, else the kind's own word.
fn osd_name(o: device.Osd) -> Text {
    if let named = o.name {
        return named
    }
    if o.kind == "volume" {
        "Volume"
    } else if o.kind == "brightness" {
        "Brightness"
    } else if o.kind == "keyboard-backlight" { "Keyboard" } else { osd_words(o) }
}

/// The level as the person reads it: a percentage, "Muted" when the sound is, and "Off" when a
/// backlight is.
fn osd_value(o: device.Osd, level: Float) -> Text {
    if not o.on {
        if o.kind == "volume" { "Muted" } else { "Off" }
    } else if level <= 0.0 and o.kind == "keyboard-backlight" {
        "Off"
    } else {
        let percent = (level * 100.0 + 0.5).to_int()
        "{percent}%"
    }
}

/// The value where the readout reads one, in the column that keeps the pill one shape.
fn osd_value_field(o: device.Osd) -> Option<Text> {
    if let level = o.level { .some(osd_value(o, level)) } else { .none }
}

/// The widest the value column ever reads, so the pill does not change width between 9% and 100%,
/// nor between a level and the sound going mute: a volume can say "Muted", which is the longest
/// word the column ever holds, and the rest can say "100%".
fn osd_widest(o: device.Osd) -> Option<Text> {
    if o.level == .none {
        .none
    } else if o.kind == "volume" { .some("Muted") } else { .some("100%") }
}

/// How full the bar is: a muted volume keeps the bar it had and empties its fill, so the pill's
/// shape still agrees with the crossed-out glyph beside it.
fn osd_fill(o: device.Osd) -> Option<Float> {
    if let level = o.level {
        if o.kind == "volume" and not o.on { .some(0.0) } else { .some(level) }
    } else { .none }
}

/// Whether the glyph warns: a muted microphone may still be listening on someone who went on
/// talking.
fn osd_warns(o: device.Osd) -> Bool {
    o.kind == "microphone" and not o.on
}

/// Whether the thing the readout is about stands off, so its glyph is drawn dimmed: a night light
/// turned off, a touchpad off, a backlight at nothing, a display that cannot dim.
fn osd_off(o: device.Osd) -> Bool {
    if let level = o.level {
        o.kind == "keyboard-backlight" and level <= 0.0
    } else {
        o.kind == "no-backlight"
            or not o.on
                and (o.kind == "night-light"
                    or o.kind == "do-not-disturb"
                    or o.kind == "magnifier"
                    or o.kind == "touchpad")
    }
}

/// The whole reading as one line for a person who cannot see the pill.
fn osd_spoken(o: device.Osd) -> Text {
    if let level = o.level { "{osd_name(o)}, {osd_value(o, level)}" } else { osd_words(o) }
}

/// A readout said in words: the state the key switched, or what it did.
fn osd_words(o: device.Osd) -> Text {
    if o.kind == "volume" {
        "Volume"
    } else if o.kind == "brightness" {
        "Brightness"
    } else if o.kind == "keyboard-backlight" {
        "Keyboard backlight"
    } else if o.kind == "microphone" {
        if o.on { "Microphone on" } else { "Microphone muted" }
    } else if o.kind == "airplane-mode" {
        if o.on { "Airplane mode on" } else { "Airplane mode off" }
    } else if o.kind == "touchpad" {
        if o.on { "Touchpad on" } else { "Touchpad off" }
    } else if o.kind == "play" {
        if let named = o.name { "Playing {named}" } else { "Play" }
    } else if o.kind == "pause" {
        if let named = o.name { "Paused {named}" } else { "Pause" }
    } else if o.kind == "next-track" {
        "Next track"
    } else if o.kind == "previous-track" {
        "Previous track"
    } else if o.kind == "stop" {
        "Stop"
    } else if o.kind == "no-backlight" {
        "No adjustable display"
    } else if o.kind == "night-light" {
        if o.on { "Night light on" } else { "Night light off" }
    } else if o.kind == "do-not-disturb" {
        if o.on { "Do not disturb on" } else { "Do not disturb off" }
    } else if o.kind == "magnifier" {
        if o.on { "Magnifier on" } else { "Magnifier off" }
    } else if o.kind == "input-source" {
        if let named = o.name { named } else { "Input source" }
    } else if o.kind == "captured-keys" {
        "Keys captured"
    } else if o.kind == "daemon" {
        // The session names the wait; a readout without a name says only that it changed.
        if let named = o.name { named } else { "Changed" }
    } else if o.kind == "pointer-released" { "Pointer released" } else { "Changed" }
}

view osd_readout() screen "Readout" {
    row(fill, align: .center, distribute: .center, padding: .group) {
        osd_pill()
    }
}
