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
    if o.kind != "" {
        row(fill, align: .center, distribute: .center) {
            ui.Readout(
                o.label,
                value: o.value,
                value_widest: o.value_widest,
                level: o.filled,
                glyph: o.icon,
                glyph_ink: if o.tone == "warn" {
                    .warn
                } else if o.tone == "dim" { .dim } else { .lit },
                value_dim: o.dim,
                chord: o.chord,
                visible: o.visible,
                spoken: o.spoken,
            )
        }
    }
}

/// Whether this screen's shell answers the readout: the key's own display, or every display where
/// the session named none (a key with no display, or a reading a script raised).
fn osd_here() -> Bool {
    let o = device.osd
    if let d = o.display { d == device.screen.connector } else { true }
}

view osd_readout() screen "Readout" {
    row(fill, align: .center, distribute: .center, padding: .group) {
        osd_pill()
    }
}
