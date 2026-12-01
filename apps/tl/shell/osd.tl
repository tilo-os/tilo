/// The hardware keys' readout, as the session publishes it (`device.osd`): the level a volume,
/// brightness or backlight key just set, or the state an airplane, night-light or transport key
/// just switched, shown on the displays it is about and on the one the person works on, and gone a
/// moment after the last press.
///
/// It stands at the foot of the screen, centred and clear of a dock there, over whatever the shell
/// shows, and moves to the top edge while the person types where it would stand, so it covers no
/// caret. It takes neither the pointer nor the keyboard: a person reads it and goes on.
///
/// `ui.Readout` draws it, so it comes in and goes on one spring, its bar follows each reading from
/// where it is drawn, and a person who cannot see it is told the line from the live region it
/// keeps while it stands. A readout once raised keeps its place in the tree while it fades out, so
/// the words it leaves with are the words it came in with; nothing stands before the first key
/// answers.
view osd_readout() screen "Readout" {
    let o = device.osd
    // The pill stands its own inset clear of the edge it rests at (`ui.Readout` keeps it), so the
    // row lays it against that edge: the foot, or the top while the person types along the foot
    // of this display.
    row(fill, align: if osd_at_top() { .start } else { .end }, distribute: .center) {
        if o.kind != "" {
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

/// Whether this screen's shell answers the readout: one of the displays the session names (those
/// a key changed, and the one the person works on), or every display where it names none (a
/// session that knows no display of its own).
fn osd_here() -> Bool {
    let o = device.osd
    o.displays.is_empty() or o.displays.contains(device.screen.connector)
}

/// Whether the pill stands at the top of this screen: the person types along its foot, where the
/// pill would cover the line. Another display's caret leaves it at the foot here.
fn osd_at_top() -> Bool {
    device.osd.at_top.contains(device.screen.connector)
}
