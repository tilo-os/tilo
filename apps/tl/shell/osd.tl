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
                o.label,
                value: o.value,
                value_widest: o.value_widest,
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
                spoken: o.spoken,
            )
        }
    }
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

view osd_readout() screen "Readout" {
    row(fill, align: .center, distribute: .center, padding: .group) {
        osd_pill()
    }
}
