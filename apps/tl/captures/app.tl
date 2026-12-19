app so.tilo.captures "Captures" (
    icon: .scan_line,
    category: .system,
    tagline: "Screenshots, recordings and the last half minute, from what is on screen",
    keywords: ["capture", "captures", "screenshot", "screenshots", "screen recording", "record", "recording", "replay", "clip", "annotation", "markup", "snipping", "print screen", "aufnahme", "aufnahmen", "bildschirmfoto", "bildschirmfotos", "bildschirmaufnahme", "aufnehmen", "markieren"],
)

use so.tilo.session as session

// ---------------------------------------------------------------- the marks
/// One mark on the picture: a pen or highlighter line, an arrow, a box, or a redaction.
type Stroke (title: tool) {
    /// `pen`, `highlighter`, `arrow`, `rectangle` or `redact`.
    tool: Text = "pen"
    /// Its colour, `#rrggbb` or `#rrggbbaa`.
    colour: Text = "#ff545c"
    /// Its width in the picture's own pixels.
    width: Float = 4.0
    /// Its points, x and y in turn, in the picture's own pixels.
    points: List<Float>
}

/// The picture being marked up and the marks on it: the editor's own record, so every mark is a
/// change history and the person's undo see, never a stack the editor keeps.
type Markup {
    /// Its marks, oldest first: each is one change, which an undo takes back whole.
    strokes: Collection<Stroke>
}

root markup: Markup

/// Marks the picture with one stroke.
action add_stroke(m: Markup, tool: Text, colour: Text, width: Float, points: List<Float>) (
    label: "Mark up",
    did: "marked the picture up",
) {
    m.strokes.insert(Stroke(tool: tool, colour: colour, width: width, points: points))
}

/// What the studio's own window shows when a person opens Captures from the Store: the studio
/// itself comes from the shortcut or the bar, and its editor stands over a shot.
default view home for Markup

view home(m: Markup) {
    std.page(m) {
        stack(gap: .related, padding: .related, fill) {
            ui.EmptyState(
                "Screenshots are marked up from the capture studio",
                message: "Take a screenshot, then choose Mark up on its card.",
                icon: .camera,
            )
            row(align: .center, distribute: .center) {
                ui.KeyHints {
                    ui.KeyHint(["PrintScreen"], "Open the capture studio")
                }
            }
        }
    }
}

// The capture studio is a view of the session's `captures` reading: the bar the
// person takes a screenshot or a recording with, and what came of each capture.
// The session draws this view over the display the person works on, and takes
// the pointer and the keys while it is up. Every control calls the studio's
// verbs, so a key, the palette, a script and an agent take what a press does;
// the bar keeps its own choices (what to make, of what) and nothing of what the
// session made.
// ---------------------------------------------------------------- the studio
/// The studio over the desktop: the bar while it is up, what a capture that came
/// out says, and what became of one that did not.
view bar(c: session.Captures) {
    // What the bar is making, and how.
    state output: Int = if c.opens_on == "recording" {
        1
    } else if c.opens_on == "picture_in_picture" { 2 } else { 0 }
    state target: Int = 2
    state options: Bool = false
    state sending: Bool = false
    state picked: Text = ""
    state delay: Int = 0
    state pointer: Bool = false
    state sound: Bool = false
    state microphone: Bool = false
    state clipboard: Bool = false
    // The rectangle the person drags on the display, in fractions of it: where the
    // drag began and where it is now, whether it is going on, and what it does — a new
    // area, a move, or one of the last area's handles.
    state from_x: Float = -1.0
    state from_y: Float = -1.0
    state to_x: Float = -1.0
    state to_y: Float = -1.0
    state dragging: Bool = false
    state drag_kind: Text = "new"
    layers(fill) {
        // What the person is choosing: the display dimmed around the rectangle they drag,
        // the windows to pick outlined, and the area a recording takes outlined while it
        // runs.
        if c.open and (c.asking != "" or target == 0 and output != 2) {
            ui.Drawing(
                chooser(c, dragging, from_x, from_y, to_x, to_y, drag_kind),
                meaning: .decoration,
                width: .some(dimension(c, 2)),
                height: .some(dimension(c, 3)),
            ) {
                on drag_start(x, y): set(from_x, x)
                    .then(set(from_y, y))
                    .then(set(to_x, x))
                    .then(set(to_y, y))
                    .then(set(drag_kind, kind_at(c, x, y)))
                    .then(set(dragging, true))
                on drag_at(at: List<Float>): set(to_x, at.at(0) ?? -1.0)
                    .then(set(to_y, at.at(1) ?? -1.0))
                // Where the drag ended is the studio's selection, for the keys that take it, or
                // the app's when it asked for an area: a new area, one moved, or one resized by
                // a handle.
                on release_at: set(dragging, false)
                    .then(
                        if c.asking == "window" {
                            if window_at(c, to_x, to_y) == "" {
                                set(from_x, -1.0)
                            } else {
                                session.screenshot(
                                    c,
                                    source: "window",
                                    window: window_at(c, to_x, to_y),
                                    pointer: false,
                                    destination: "file",
                                )
                            }
                        } else {
                            session.choose(
                                c,
                                mode: drawn_mode(drag_kind),
                                regions: drawn_list(c, drag_kind, from_x, from_y, to_x, to_y),
                            )
                        },
                    )
            }
        } else if c.open and c.scope.len() > 0 {
            ui.Drawing(
                outline(c),
                meaning: .decoration,
                width: .some(dimension(c, 2)),
                height: .some(dimension(c, 3)),
            )
        }
        if c.open and c.asking == "" {
            // The bar stands along the display's foot, centred on it: as wide as the display has
            // room for and no wider than a bar needs, its rows wrapping on a phone rather than
            // running past it.
            stack(at: .bottom, fill, padding: .group) {
                row(fill, align: .center, distribute: .center) {
                    if let recording = c.recording {
                        ui.Card(fill: true, max: 760dp) {
                            row(gap: .related, align: .center) {
                                ui.Icon(.circle_dot, tone: .danger, description: "Recording")
                                ui.Text(clock(recording.seconds), role: .label, numeric: true)
                                if recording.skipped > 0 {
                                    ui.Badge("{recording.skipped} skipped", tone: .warning)
                                }
                                if c.replay > 0 {
                                    ui.Text(
                                        "Keeping the last {c.replay} s",
                                        role: .caption,
                                        secondary: true,
                                    )
                                    ui.Button("Save the last half minute", icon: .download) {
                                        on press: session.save_replay(c)
                                    }
                                    ui.Button("Stop keeping", icon: .square, icon_only: true) {
                                        on press: session.stop_replay(c)
                                    }
                                }
                                spacer()
                                if recording.paused {
                                    ui.Button("Resume recording", icon: .play, role: .primary) {
                                        on press: session.resume_recording(c)
                                    }
                                } else {
                                    ui.Button("Pause recording", icon: .pause) {
                                        on press: session.pause_recording(c)
                                    }
                                }
                                ui.Button("Stop recording", icon: .square, role: .primary) {
                                    on press: session.stop_recording(c)
                                }
                            }
                        }
                    } else if target == 1 and c.windows.len() > 0 {
                        ui.Card(fill: true, max: 760dp) {
                            stack(gap: .tight) {
                                ui.Text("Take a window", role: .heading)
                                scroll {
                                    if output == 1 {
                                        for window in c.windows {
                                            ui.ListRow(
                                                window.title,
                                                secondary: app_name(window),
                                                selected: window.id == picked
                                                    or picked == "" and window.focused,
                                            ) {
                                                on activate: session.record(
                                                    c,
                                                    source: "window",
                                                    window: window.id,
                                                    audio: audio_word(sound, microphone),
                                                    pointer: pointer,
                                                )
                                            }
                                        }
                                    } else {
                                        for window in c.windows {
                                            ui.ListRow(
                                                window.title,
                                                secondary: app_name(window),
                                                selected: window.id == picked
                                                    or picked == "" and window.focused,
                                            ) {
                                                on activate: session.screenshot(
                                                    c,
                                                    source: "window",
                                                    window: window.id,
                                                    pointer: pointer,
                                                    destination: destination_word(clipboard),
                                                )
                                            }
                                        }
                                    }
                                }
                                row(gap: .tight) {
                                    spacer()
                                    ui.Button("Cancel") {
                                        on press: session.dismiss(c)
                                    }
                                }
                            }
                        }
                    } else {
                        ui.Card(fill: true, max: 760dp) {
                            stack(gap: .related) {
                                row(gap: .related, align: .center, wrap: true) {
                                    ui.ToggleGroup(
                                        selected: .some(output),
                                        label: "What to capture",
                                    ) {
                                        ui.Segment("Screenshot", icon: .camera) {
                                            on press: set(output, 0)
                                                .then(
                                                    session.choose(c, output: "screenshot"),
                                                )
                                        }
                                        ui.Segment("Recording", icon: .circle_dot) {
                                            on press: set(output, 1)
                                                .then(
                                                    session.choose(c, output: "recording"),
                                                )
                                        }
                                        ui.Segment(
                                            "Picture in picture",
                                            icon: .picture_in_picture_2,
                                        ) {
                                            on press: set(output, 2)
                                                .then(
                                                    session.choose(c, output: "picture_in_picture"),
                                                )
                                        }
                                    }
                                    ui.ToggleGroup(selected: .some(target), label: "What of") {
                                        ui.Segment("Selection", icon: .square_dashed) {
                                            on press: set(target, 0)
                                                .then(
                                                    session.choose(c, source: "region"),
                                                )
                                        }
                                        ui.Segment("Window", icon: .app_window) {
                                            on press: set(target, 1)
                                                .then(
                                                    session.choose(c, source: "window"),
                                                )
                                        }
                                        ui.Segment("Screen", icon: .monitor) {
                                            on press: set(target, 2)
                                                .then(
                                                    session.choose(c, source: "display"),
                                                )
                                        }
                                        ui.Segment("Strip", icon: .gallery_horizontal) {
                                            on press: set(target, 3)
                                                .then(
                                                    session.choose(c, source: "strip"),
                                                )
                                        }
                                    }
                                    spacer()
                                    if output == 1 {
                                        ui.Button(
                                            "Start recording",
                                            icon: .circle_dot,
                                            role: .primary,
                                        ) {
                                            on press: session.record(
                                                c,
                                                source: source_word(target),
                                                audio: audio_word(sound, microphone),
                                                pointer: pointer,
                                            )
                                        }
                                    } else {
                                        ui.Button(
                                            "Take screenshot",
                                            icon: .camera,
                                            role: .primary,
                                        ) {
                                            on press: session.screenshot(
                                                c,
                                                source: source_word(target),
                                                pointer: pointer,
                                                destination: destination_word(clipboard),
                                            )
                                        }
                                    }
                                    ui.Button(
                                        "Options",
                                        icon: .sliders_horizontal,
                                        icon_only: true,
                                    ) {
                                        on press: set(options, not options)
                                    }
                                }
                                if options {
                                    row(gap: .related, align: .center, wrap: true) {
                                        ui.ToggleGroup(
                                            selected: .some(delay_index(delay)),
                                            caption: "Delay",
                                        ) {
                                            ui.Segment("None") {
                                                on press: set(delay, 0)
                                            }
                                            ui.Segment("3 s") {
                                                on press: set(delay, 3)
                                            }
                                            ui.Segment("5 s") {
                                                on press: set(delay, 5)
                                            }
                                            ui.Segment("10 s") {
                                                on press: set(delay, 10)
                                            }
                                        }
                                        ui.Checkbox("Show pointer", bind: pointer)
                                        if c.system_audio {
                                            ui.Checkbox("System sound", bind: sound)
                                        }
                                        if c.microphone {
                                            ui.Checkbox("Microphone", bind: microphone)
                                        }
                                        if output != 1 {
                                            ui.Checkbox("Also copy", bind: clipboard)
                                        }
                                        if output == 1 and c.replay == 0 {
                                            ui.Button("Keep the last half minute", icon: .history) {
                                                on press: session.keep_replay(
                                                    c,
                                                    audio: audio_word(sound, microphone),
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // The shell's dock takes the foot of the display: the bar stands above it.
                stack(height: c.foot.to_float() * 1dp)
            }
        }
        if let kept = c.kept {
            stack(at: .center, fill, padding: .group) {
                row(fill, align: .center, distribute: .center) {
                    ui.Card(title: "Screenshot", fill: true, max: 760dp) {
                        stack(gap: .related) {
                            ui.Text(
                                if kept.saved and kept.copied {
                                    "Copied and saved"
                                } else if kept.copied { "Copied" } else { "Saved" },
                                role: .label,
                            )
                            ui.Text(
                                "{kept.width} × {kept.height}",
                                role: .caption,
                                secondary: true,
                            )
                            row(gap: .tight, wrap: true) {
                                ui.Button("Copy", icon: .copy) {
                                    on press: session.copy_last(c)
                                }
                                ui.Button("Edit", icon: .pencil) {
                                    on press: session.annotate(c)
                                }
                                ui.Button("Open", icon: .external_link) {
                                    on press: session.open_last(c)
                                }
                                ui.Button("Show in Files", icon: .folder) {
                                    on press: session.reveal_last(c)
                                }
                                ui.Button("Send…", icon: .send) {
                                    on press: set(sending, true).then(session.choose(c, busy: true))
                                }
                                spacer()
                                ui.Button("Done") {
                                    on press: set(sending, false)
                                        .then(
                                            session.choose(c, busy: false),
                                        )
                                        .then(
                                            session.dismiss(c),
                                        )
                                }
                            }
                            if sending {
                                stack(gap: .tight) {
                                    ui.Button("Save to this workspace's files", icon: .folder) {
                                        on press: set(sending, false)
                                            .then(
                                                session.choose(c, busy: false),
                                            )
                                            .then(
                                                session.send(c, to: "workspace"),
                                            )
                                    }
                                    if c.devices.len() == 0 {
                                        ui.Text(
                                            "No other device is online",
                                            role: .caption,
                                            secondary: true,
                                        )
                                    }
                                    for device in c.devices {
                                        ui.Button("Send to {device.label}", icon: .send) {
                                            on press: set(sending, false)
                                                .then(
                                                    session.choose(c, busy: false),
                                                )
                                                .then(
                                                    session.send(c, to: "device:" + device.id),
                                                )
                                        }
                                    }
                                }
                            }
                            if let sent = c.sent {
                                ui.Text(sent_words(sent), role: .caption)
                            }
                        }
                    }
                }
            }
        }
        if let finished = c.finished {
            stack(at: .center, fill, padding: .group) {
                row(fill, align: .center, distribute: .center) {
                    ui.Card(title: "Recording", fill: true, max: 760dp) {
                        stack(gap: .related) {
                            if finished.failure == "" {
                                ui.Text("Recording saved", role: .label)
                            } else if finished.whole {
                                ui.Text("Recording incomplete: {finished.failure}", role: .label)
                            } else {
                                ui.Text("Recording not saved: {finished.failure}", role: .label)
                            }
                            if finished.skipped > 0 {
                                ui.Text(
                                    "{finished.skipped} frames were skipped: the file is that much shorter",
                                    role: .caption,
                                    secondary: true,
                                )
                            }
                            row(gap: .tight) {
                                if finished.whole {
                                    ui.Button("Play", icon: .play, role: .primary) {
                                        on press: session.open_last(c)
                                    }
                                }
                                ui.Button("Show in Files", icon: .folder) {
                                    on press: session.reveal_last(c)
                                }
                                spacer()
                                ui.Button("Done") {
                                    on press: session.dismiss(c)
                                }
                            }
                        }
                    }
                }
            }
        }
        if let failed = c.failed {
            stack(at: .center) {
                spacer()
                ui.Badge(failed_words(failed), tone: .danger)
            }
        }
    }
}

// ---------------------------------------------------------------- the editor
/// The picture being marked up, over the desktop: the shot the session read back, the marks on
/// it, and the tools. The view fills the display the person works on.
view editor(m: Markup, c: session.Captures) {
    state tool: Text = "pen"
    state ink: Text = "#f4545c"
    // The picture's view: its zoom over the fitted picture, then how far it is dragged from the
    // middle, across and down. One state, because a wheel or the fingers turn them together: the
    // zoom and the pan that holds a point still are one reading.
    state viewport: List<Float> = [1.0, 0.0, 0.0]
    // The points of the stroke the hand is drawing, x and y in turn.
    state drawing: List<Float> = []
    // How hard the pen is down, and where the pointer was last: what a pan is measured from.
    state pressure: Float = 1.0
    state pointer_x: Float = 0.5
    state pointer_y: Float = 0.5
    // The middle button is down: the hand shows closed while the picture follows it.
    state panning: Bool = false
    layers(fill) {
        ui.Drawing(
            [ui.Shape.area(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.0, colour: "#000000b3")],
            meaning: .decoration,
            width: .some(dimension(c, 2)),
            height: .some(dimension(c, 3)),
        )
        let width = marked_width(c)
        let height = marked_height(c)
        if width >= 1.0 and height >= 1.0 {
            stack(
                at: .top_leading,
                x: marked_x(c),
                y: marked_y(c),
                min: width * 1dp,
                max: width * 1dp,
                height: height * 1dp,
            ) {
                ui.Drawing(
                    canvas_of(m, c, tool, ink, drawing, viewport),
                    meaning: .picture,
                    label: "Screenshot being marked up",
                    width: .some(width),
                    height: .some(height),
                    clip: .some(8.0),
                    cursor: if panning { .grabbing } else { .crosshair },
                ) {
                    on pointer(x, y): set(pointer_x, x).then(set(pointer_y, y))
                    on pen(p): set(pressure, p)
                    on press_at(at: List<Float>): set(drawing, at)
                    on drag_at(at: List<Float>): set(drawing, drawing + at)
                    on release_at: {
                        if drawing.len() >= 2 {
                            add_stroke(
                                    m,
                                    tool,
                                    stroke_colour(tool, ink),
                                    stroke_width(tool, pressure),
                                    drawing,
                                )
                                .then(set(drawing, []))
                        } else { set(drawing, []) }
                    }
                    // The wheel and the fingers grow the picture about the point under the
                    // pointer: a pixel a person aims at stays where they point.
                    on wheel(across, down): set(
                        viewport,
                        wheeled(viewport, pointer_x, pointer_y, across, down, width, height),
                    )
                    on pinch(scale): set(
                        viewport,
                        pinched(viewport, pointer_x, pointer_y, scale, width, height),
                    )
                    on pan_start(at: List<Float>): set(panning, true)
                        .then(set(pointer_x, at.at(0) ?? 0.5))
                        .then(set(pointer_y, at.at(1) ?? 0.5))
                    on pan_at(at: List<Float>): set(
                            viewport,
                            dragged_view(
                                viewport,
                                (at.at(0) ?? 0.0) - pointer_x,
                                (at.at(1) ?? 0.0) - pointer_y,
                                width,
                                height,
                            ),
                        )
                        .then(set(pointer_x, at.at(0) ?? 0.5))
                        .then(set(pointer_y, at.at(1) ?? 0.5))
                    on pan_end(at: List<Float>): set(panning, false)
                        .then(set(pointer_x, at.at(0) ?? 0.5))
                        .then(set(pointer_y, at.at(1) ?? 0.5))
                }
            }
        }
        stack(at: .top, fill, padding: .group) {
            ui.Card {
                row(fill, align: .center, gap: .related) {
                    ui.Text("Markup", role: .heading)
                    if dimension(c, 2) >= 620.0 {
                        ui.Text(picture_words(c), role: .caption, secondary: true)
                    }
                    spacer()
                    ui.Text(zoom_words(c, view_zoom(viewport)), role: .caption, secondary: true)
                }
            }
        }
        stack(at: .bottom, fill, padding: .group) {
            ui.Card(fill: true) {
                row(gap: .tight, align: .center, wrap: true) {
                    ui.Button("Close", icon: .x, icon_only: true, key: "Esc") {
                        on press: session.markup_cancel(c)
                    }
                    ui.Button("Undo", icon: .arrow_left, icon_only: true, key: "Ctrl+Z") {
                        on press: session.markup_undo(c)
                    }
                    ui.Button("Redo", icon: .arrow_right, icon_only: true, key: "Ctrl+Shift+Z") {
                        on press: session.markup_redo(c)
                    }
                    ui.ToggleGroup(selected: .some(tool_index(tool)), label: "Pen tools") {
                        ui.Segment("Pen", icon: .pencil) {
                            on press: set(tool, "pen")
                        }
                        ui.Segment("Highlight", icon: .pen_tool) {
                            on press: set(tool, "highlighter")
                        }
                        ui.Segment("Arrow", icon: .arrow_right) {
                            on press: set(tool, "arrow")
                        }
                        ui.Segment("Rectangle", icon: .square) {
                            on press: set(tool, "rectangle")
                        }
                        ui.Segment("Redact", icon: .ban) {
                            on press: set(tool, "redact")
                        }
                    }
                    ui.ColorSwatchPicker(
                        swatches: mark_swatches(),
                        columns: 5,
                        selected: colour_index(ink),
                        label: "Colour",
                    ) {
                        on change(index): set(ink, swatch_at(index))
                    }
                    ui.Button("Fit", icon: .maximize_2, icon_only: true) {
                        on press: set(viewport, [1.0, 0.0, 0.0])
                    }
                    if tool == "redact" {
                        ui.Badge("Opaque", tone: .neutral)
                    }
                    spacer()
                    ui.Button("Open", icon: .external_link, icon_only: true) {
                        on press: session.open_last(c)
                    }
                    ui.Button("Copy", icon: .copy, icon_only: true) {
                        on press: session.markup_copy(c)
                    }
                    ui.Button("Save copy", icon: .download, role: .primary) {
                        on press: session.markup_keep(c)
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the editor's geometry
/// The five inks a mark is drawn in.
fn mark_swatches() -> List<Text> {
    ["#f4545c", "#ffbe46", "#52a0ff", "#6fdda6", "#f5f5f7"]
}

/// The ink at `index` of the swatches, and the first when there is none.
fn swatch_at(index: Int) -> Text {
    mark_swatches().at(index) ?? "#f4545c"
}

/// The swatch `ink` is, and none when it is not one.
fn colour_index(ink: Text) -> Int {
    mark_swatches().index_of(ink) ?? 0
}

/// The tool's place in the tools, for the picker's selection.
fn tool_index(tool: Text) -> Int {
    if tool == "highlighter" {
        1
    } else if tool == "arrow" {
        2
    } else if tool == "rectangle" { 3 } else if tool == "redact" { 4 } else { 0 }
}

/// The colour a stroke of `tool` is drawn in: a redaction picks its own, and a highlighter is
/// laid on at `0x5c` so what it covers still reads.
fn stroke_colour(tool: Text, ink: Text) -> Text {
    if tool == "redact" {
        "#121216ff"
    } else if tool == "highlighter" { ink + "5c" } else { ink + "ff" }
}

/// The width a stroke of `tool` is drawn in: the pen swells with `pressure`, and a redaction is
/// an area.
fn stroke_width(tool: Text, pressure: Float) -> Float {
    if tool == "highlighter" {
        18.0
    } else if tool == "redact" {
        0.0
    } else if tool == "pen" {
        4.0 * (0.35 + 0.65 * pressure.clamp(0.0, 1.0))
    } else { 4.0 }
}

/// The picture's own width in pixels: nothing until the session read one back.
fn picture_width(c: session.Captures) -> Int {
    if let picture = c.markup { picture.width } else { 0 }
}

/// The picture's own height in pixels.
fn picture_height(c: session.Captures) -> Int {
    if let picture = c.markup { picture.height } else { 0 }
}

/// Where the picture's bytes are read at: empty until the session read one back.
fn picture_address(c: session.Captures) -> Text {
    if let picture = c.markup { picture.picture } else { "" }
}

/// What the header says the picture is.
fn picture_words(c: session.Captures) -> Text {
    "{picture_width(c)} × {picture_height(c)} original pixels"
}

/// What the header says the zoom is, and how to work it: the gestures are said where there is
/// room for them, and the number alone on a phone.
fn zoom_words(c: session.Captures, zoom: Float) -> Text {
    if dimension(c, 2) >= 620.0 {
        "{zoomed_percent(c, zoom)}%: wheel zoom, middle-drag"
    } else { "{zoomed_percent(c, zoom)}%" }
}

/// How much the picture is scaled into the space between the header and the toolbar: never
/// larger than one screen pixel per picture pixel.
fn mark_fit(c: session.Captures) -> Float {
    let width = picture_width(c)
    let height = picture_height(c)
    if width <= 0 or height <= 0 {
        1.0
    } else {
        let space_w = (dimension(c, 2) - 48.0).max(1.0)
        let space_h = (dimension(c, 3) - header_band(c) - footer_band(c)).max(1.0)
        (space_w / width.to_float()).min(space_h / height.to_float()).min(1.0)
    }
}

/// The picture's width on screen when it is fitted.
fn marked_width(c: session.Captures) -> Float {
    picture_width(c).to_float() * mark_fit(c)
}

/// The picture's height on screen when it is fitted.
fn marked_height(c: session.Captures) -> Float {
    picture_height(c).to_float() * mark_fit(c)
}

/// Where the fitted picture's left edge stands in the display.
fn marked_x(c: session.Captures) -> Float {
    (dimension(c, 2) - marked_width(c)) / 2.0
}

/// Where the fitted picture's top edge stands: the header above it, and the toolbar's room
/// below.
fn marked_y(c: session.Captures) -> Float {
    header_band(c)
        + ((dimension(c, 3) - header_band(c) - footer_band(c)).max(1.0) - marked_height(c)) / 2.0
}

/// The room the header card takes above the picture.
fn header_band(c: session.Captures) -> Float {
    84.0
}

/// The room the toolbar takes below the picture: its rows wrap on a phone, so it stands taller.
fn footer_band(c: session.Captures) -> Float {
    if dimension(c, 2) < 620.0 { 200.0 } else { 96.0 }
}

/// The zoom as the person reads it, of the picture as it really is on screen.
fn zoomed_percent(c: session.Captures, zoom: Float) -> Int {
    (mark_fit(c) * zoom * 100.0).round()
}

/// The zoom in a picture's view.
fn view_zoom(viewport: List<Float>) -> Float {
    (viewport.at(0) ?? 1.0).clamp(1.0, 8.0)
}

/// How far a picture's view is dragged from the middle: `1` across, `2` down.
fn view_pan(viewport: List<Float>, at: Int) -> Float {
    viewport.at(at) ?? 0.0
}

/// How far the picture may be dragged from the middle at `zoom`, so its edge never leaves the
/// frame.
fn clamped_pan(pan: Float, side: Float, zoom: Float) -> Float {
    let reach = (side * (zoom - 1.0) / 2.0).max(0.0)
    pan.clamp(-reach, reach)
}

/// Where a picture point `fraction` of the way across stands in the frame, at `zoom` and `pan`.
fn zoomed_fraction(fraction: Float, zoom: Float, pan: Float, side: Float) -> Float {
    (1.0 - zoom) / 2.0 + clamped_pan(pan, side, zoom) / side.max(1.0) + fraction * zoom
}

/// How far the picture moves with a pan of `fraction` of the frame, kept inside it.
fn panned(pan: Float, fraction: Float, side: Float, zoom: Float) -> Float {
    clamped_pan(pan + fraction * side, side, zoom)
}

/// Where the pan must stand to keep the picture point under `at` — a fraction of the frame —
/// where it is while the zoom goes from `before` to `after`: the wheel turns about the pointer,
/// and the pixel a person points at stays under it.
fn anchored(pan: Float, at: Float, side: Float, before: Float, after: Float) -> Float {
    let clear = side.max(1.0)
    let resting = (1.0 - before) / 2.0
    let point = (at - resting - pan / clear) / before.max(0.0001)
    let grown = (1.0 - after) / 2.0
    clamped_pan(clear * (at - grown - point * after), clear, after)
}

/// The zoom the wheel turned to, a notch or a fraction of one at a time.
fn zoomed(zoom: Float, down: Float) -> Float {
    (zoom * 1.18.pow((down / 40.0).clamp(-4.0, 4.0))).clamp(1.0, 8.0)
}

/// The view after the wheel turned `down` over the point at (`at_x`, `at_y`) and across `across`:
/// it grows about the pointer, and the pan it gathers holds the point under it where it is.
fn wheeled(
    viewport: List<Float>,
    at_x: Float,
    at_y: Float,
    across: Float,
    down: Float,
    width: Float,
    height: Float,
) -> List<Float> {
    let before = view_zoom(viewport)
    let after = zoomed(before, down)
    let held = anchored(view_pan(viewport, 1), at_x, width, before, after)
    [
        after,
        panned(held, across / 400.0, width, after),
        anchored(view_pan(viewport, 2), at_y, height, before, after),
    ]
}

/// The view after the fingers pinched it `scale` about the point at (`at_x`, `at_y`).
fn pinched(
    viewport: List<Float>,
    at_x: Float,
    at_y: Float,
    scale: Float,
    width: Float,
    height: Float,
) -> List<Float> {
    let before = view_zoom(viewport)
    let after = (before * scale).clamp(1.0, 8.0)
    [
        after,
        anchored(view_pan(viewport, 1), at_x, width, before, after),
        anchored(view_pan(viewport, 2), at_y, height, before, after),
    ]
}

/// The view after the middle button dragged the picture `across` and `down`, a fraction of the
/// frame: the zoom stays as it is.
fn dragged_view(
    viewport: List<Float>,
    across: Float,
    down: Float,
    width: Float,
    height: Float,
) -> List<Float> {
    let zoom = view_zoom(viewport)
    [
        zoom,
        panned(view_pan(viewport, 1), across, width, zoom),
        panned(view_pan(viewport, 2), down, height, zoom),
    ]
}

/// The picture and its marks, as the frame draws them.
fn canvas_of(
    m: Markup,
    c: session.Captures,
    tool: Text,
    ink: Text,
    drawing: List<Float>,
    viewport: List<Float>,
) -> List<ui.Shape> {
    let width = marked_width(c)
    let height = marked_height(c)
    let zoom = view_zoom(viewport)
    let pan_x = view_pan(viewport, 1)
    let pan_y = view_pan(viewport, 2)
    let address = picture_address(c)
    let picture: List<ui.Shape> = if address == "" {
        []
    } else {
        [
            ui.Shape.picture(
                x: (1.0 - zoom) / 2.0 + clamped_pan(pan_x, width, zoom) / width.max(1.0),
                y: (1.0 - zoom) / 2.0 + clamped_pan(pan_y, height, zoom) / height.max(1.0),
                w: zoom,
                h: zoom,
                src: address,
            ),
        ]
    }
    let marks = m.strokes.flat_map(
        s -> mark_shapes(s.tool, s.colour, s.width, s.points, zoom, pan_x, pan_y, c),
    )
    let going: List<ui.Shape> = if drawing.len() < 2 {
        []
    } else {
        mark_shapes(
            tool,
            stroke_colour(tool, ink),
            stroke_width(tool, 1.0),
            drawing,
            zoom,
            pan_x,
            pan_y,
            c,
        )
    }
    picture
        + marks
        + going
        + [
            ui.Shape.area(
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
                round: 0.0,
                colour: "#00000000",
                stroke_colour: "#80808066",
                stroke_width: 0.0015,
            ),
        ]
}

/// One mark, as the frame draws it, in fractions of the frame.
fn mark_shapes(
    tool: Text,
    colour: Text,
    width_px: Float,
    points: List<Float>,
    zoom: Float,
    pan_x: Float,
    pan_y: Float,
    c: session.Captures,
) -> List<ui.Shape> {
    let frame_w = marked_width(c).max(1.0)
    let frame_h = marked_height(c).max(1.0)
    let pictures_w = picture_width(c).to_float().max(1.0)
    let pictures_h = picture_height(c).to_float().max(1.0)
    // A stroke's width in pixels becomes a fraction of the frame's shorter side, as a drawing
    // measures every line.
    let line = width_px * (frame_w / pictures_w) * zoom / frame_w.min(frame_h)
    let count = points.len() / 2
    if count == 0 {
        []
    } else if tool == "redact" {
        if count < 2 {
            []
        } else {
            let x0 = points.at(0) ?? 0.0
            let y0 = points.at(1) ?? 0.0
            let x1 = points.at(points.len() - 2) ?? x0
            let y1 = points.at(points.len() - 1) ?? y0
            let left = zoomed_fraction(x0.min(x1) / pictures_w, zoom, pan_x, frame_w)
            let top = zoomed_fraction(y0.min(y1) / pictures_h, zoom, pan_y, frame_h)
            let right = zoomed_fraction(x0.max(x1) / pictures_w, zoom, pan_x, frame_w)
            let bottom = zoomed_fraction(y0.max(y1) / pictures_h, zoom, pan_y, frame_h)
            [
                ui.Shape.area(
                    x: left,
                    y: top,
                    w: (right - left).max(0.0),
                    h: (bottom - top).max(0.0),
                    round: 0.0,
                    colour: colour,
                ),
            ]
        }
    } else if tool == "arrow" and count >= 2 {
        arrow_shapes(points, colour, width_px, line, zoom, pan_x, pan_y, c)
    } else if tool == "rectangle" and count >= 2 {
        let x0 = points.at(0) ?? 0.0
        let y0 = points.at(1) ?? 0.0
        let x1 = points.at(points.len() - 2) ?? x0
        let y1 = points.at(points.len() - 1) ?? y0
        let left = zoomed_fraction(x0.min(x1) / pictures_w, zoom, pan_x, frame_w)
        let top = zoomed_fraction(y0.min(y1) / pictures_h, zoom, pan_y, frame_h)
        let right = zoomed_fraction(x0.max(x1) / pictures_w, zoom, pan_x, frame_w)
        let bottom = zoomed_fraction(y0.max(y1) / pictures_h, zoom, pan_y, frame_h)
        [
            ui.Shape.stroke(
                points: [left, top, right, top, right, bottom, left, bottom, left, top],
                colour: colour,
                width: line,
            ),
        ]
    } else if count == 1 {
        let x = zoomed_fraction((points.at(0) ?? 0.0) / pictures_w, zoom, pan_x, frame_w)
        let y = zoomed_fraction((points.at(1) ?? 0.0) / pictures_h, zoom, pan_y, frame_h)
        let dot = line.max(0.0005)
        [
            ui.Shape.oval(
                cx: x,
                cy: y,
                rx: dot,
                ry: dot,
                colour: colour,
                stroke_colour: "",
                stroke_width: 0.0,
            ),
        ]
    } else {
        [
            ui.Shape.stroke(
                points: flat_points(
                    points,
                    0,
                    zoom,
                    pan_x,
                    pan_y,
                    pictures_w,
                    pictures_h,
                    frame_w,
                    frame_h,
                ),
                colour: colour,
                width: line,
            ),
        ]
    }
}

/// The arrow's shaft and its head, drawn in fractions of the frame.
fn arrow_shapes(
    points: List<Float>,
    colour: Text,
    width_px: Float,
    line: Float,
    zoom: Float,
    pan_x: Float,
    pan_y: Float,
    c: session.Captures,
) -> List<ui.Shape> {
    let pictures_w = picture_width(c).to_float().max(1.0)
    let pictures_h = picture_height(c).to_float().max(1.0)
    let frame_w = marked_width(c).max(1.0)
    let frame_h = marked_height(c).max(1.0)
    let start_x = points.at(0) ?? 0.0
    let start_y = points.at(1) ?? 0.0
    let end_x = points.at(points.len() - 2) ?? start_x
    let end_y = points.at(points.len() - 1) ?? start_y
    let head = arrow_head(start_x, start_y, end_x, end_y, width_px)
    let shaft = [
        zoomed_fraction(start_x / pictures_w, zoom, pan_x, frame_w),
        zoomed_fraction(start_y / pictures_h, zoom, pan_y, frame_h),
        zoomed_fraction(end_x / pictures_w, zoom, pan_x, frame_w),
        zoomed_fraction(end_y / pictures_h, zoom, pan_y, frame_h),
    ]
    if head.len() < 4 {
        [ui.Shape.stroke(points: shaft, colour: colour, width: line)]
    } else {
        [
            ui.Shape.stroke(points: shaft, colour: colour, width: line),
            ui.Shape.stroke(
                points: [
                    zoomed_fraction((head.at(0) ?? 0.0) / pictures_w, zoom, pan_x, frame_w),
                    zoomed_fraction((head.at(1) ?? 0.0) / pictures_h, zoom, pan_y, frame_h),
                    zoomed_fraction(end_x / pictures_w, zoom, pan_x, frame_w),
                    zoomed_fraction(end_y / pictures_h, zoom, pan_y, frame_h),
                    zoomed_fraction((head.at(2) ?? 0.0) / pictures_w, zoom, pan_x, frame_w),
                    zoomed_fraction((head.at(3) ?? 0.0) / pictures_h, zoom, pan_y, frame_h),
                ],
                colour: colour,
                width: line,
            ),
        ]
    }
}

/// The two ends of an arrow's head, `[left_x, left_y, right_x, right_y]` in picture pixels, or
/// none for a distance too short to point.
fn arrow_head(
    start_x: Float,
    start_y: Float,
    end_x: Float,
    end_y: Float,
    width_px: Float,
) -> List<Float> {
    let dx = end_x - start_x
    let dy = end_y - start_y
    let distance = (dx * dx + dy * dy).sqrt()
    if distance < 0.5 {
        []
    } else {
        let length = (14.0 + width_px * 1.5).min(distance * 0.45)
        let unit_x = dx / distance
        let unit_y = dy / distance
        let perp_x = -unit_y
        let perp_y = unit_x
        let base_x = end_x - unit_x * length
        let base_y = end_y - unit_y * length
        let spread = length * 0.52
        [
            base_x + perp_x * spread,
            base_y + perp_y * spread,
            base_x - perp_x * spread,
            base_y - perp_y * spread,
        ]
    }
}

/// The points `points` from `at`, x and y in turn, mapped into the frame.
fn flat_points(
    points: List<Float>,
    at: Int,
    zoom: Float,
    pan_x: Float,
    pan_y: Float,
    pictures_w: Float,
    pictures_h: Float,
    frame_w: Float,
    frame_h: Float,
) -> List<Float> {
    if at + 1 >= points.len() {
        []
    } else {
        [
            zoomed_fraction((points.at(at) ?? 0.0) / pictures_w, zoom, pan_x, frame_w),
            zoomed_fraction((points.at(at + 1) ?? 0.0) / pictures_h, zoom, pan_y, frame_h),
        ]
            + flat_points(
                points,
                at + 2,
                zoom,
                pan_x,
                pan_y,
                pictures_w,
                pictures_h,
                frame_w,
                frame_h,
            )
    }
}

// ---------------------------------------------------------------- the choosing
/// A side of the display the studio stands over, in logical pixels: `2` its width,
/// `3` its height. A reading with no display yet names a whole screen, so the view
/// still has a box to draw in.
fn dimension(c: session.Captures, at: Int) -> Float {
    let side = (c.display.at(at) ?? 0).to_float()
    if side > 1.0 { side } else if at == 2 { 1920.0 } else { 1080.0 }
}

/// Where a side of the display starts on the desktop, in logical pixels: `0` its left,
/// `1` its top.
fn display_at(c: session.Captures, at: Int) -> Float {
    (c.display.at(at) ?? 0).to_float()
}

/// The rectangle the person is dragging, as left, top, right and bottom in fractions of
/// the display, kept inside it.
fn dragged(from_x: Float, from_y: Float, to_x: Float, to_y: Float) -> List<Float> {
    let left = if from_x < to_x { from_x } else { to_x }.clamp(0.0, 1.0)
    let top = if from_y < to_y { from_y } else { to_y }.clamp(0.0, 1.0)
    let right = if from_x < to_x { to_x } else { from_x }.clamp(0.0, 1.0)
    let bottom = if from_y < to_y { to_y } else { from_y }.clamp(0.0, 1.0)
    [left, top, right, bottom]
}

/// Whether the rectangle the person drew is too small to be a selection: a press is no
/// area.
fn selection_small(c: session.Captures, area: List<Float>) -> Bool {
    let width = ((area.at(2) ?? 0.0) - (area.at(0) ?? 0.0)) * dimension(c, 2)
    let height = ((area.at(3) ?? 0.0) - (area.at(1) ?? 0.0)) * dimension(c, 3)
    width < 2.0 or height < 2.0
}

/// What the person drew, in the display's own pixels, as the capture takes it.
fn region_text(area: List<Float>, width: Float, height: Float) -> Text {
    let x = ((area.at(0) ?? 0.0) * width).round()
    let y = ((area.at(1) ?? 0.0) * height).round()
    let w = (((area.at(2) ?? 0.0) - (area.at(0) ?? 0.0)) * width).round()
    let h = (((area.at(3) ?? 0.0) - (area.at(1) ?? 0.0)) * height).round()
    "{x},{y},{w},{h}"
}

/// The last area drawn, as left, top, right and bottom in fractions of the display.
fn selection_last(c: session.Captures) -> List<Float> {
    let count = c.selection.len() / 4
    if count == 0 { [] } else { selection_at(c, count - 1) }
}

fn selection_at(c: session.Captures, index: Int) -> List<Float> {
    let width = dimension(c, 2)
    let height = dimension(c, 3)
    let at = index * 4
    let x = (c.selection.at(at) ?? 0).to_float()
    let y = (c.selection.at(at + 1) ?? 0).to_float()
    let w = (c.selection.at(at + 2) ?? 0).to_float()
    let h = (c.selection.at(at + 3) ?? 0).to_float()
    [x / width, y / height, (x + w) / width, (y + h) / height]
}

/// What a press at `(x, y)` does to the last area: a move, one of its eight handles, or a
/// new area on bare display.
fn kind_at(c: session.Captures, x: Float, y: Float) -> Text {
    let region = selection_last(c)
    if region.len() == 0 {
        "new"
    } else {
        let left = region.at(0) ?? 0.0
        let top = region.at(1) ?? 0.0
        let right = region.at(2) ?? 0.0
        let bottom = region.at(3) ?? 0.0
        let reach = 0.02
        let on_left = (x - left).abs() <= reach
        let on_right = (x - right).abs() <= reach
        let on_top = (y - top).abs() <= reach
        let on_bottom = (y - bottom).abs() <= reach
        // An edge's handle stands on that edge alone, not on a line across the whole display.
        let along_x = x >= left - reach and x <= right + reach
        let along_y = y >= top - reach and y <= bottom + reach
        if on_left and on_top {
            "nw"
        } else if on_right and on_top {
            "ne"
        } else if on_right and on_bottom {
            "se"
        } else if on_left and on_bottom {
            "sw"
        } else if on_left and along_y {
            "w"
        } else if on_right and along_y {
            "e"
        } else if on_top and along_x {
            "n"
        } else if on_bottom and along_x {
            "s"
        } else if x > left and x < right and y > top and y < bottom { "move" } else { "new" }
    }
}

/// The last area moved or resized by the handle `kind`, in fractions of the display.
fn moved_region(
    start: List<Float>,
    kind: Text,
    from_x: Float,
    from_y: Float,
    to_x: Float,
    to_y: Float,
) -> List<Float> {
    let left = start.at(0) ?? 0.0
    let top = start.at(1) ?? 0.0
    let right = start.at(2) ?? 0.0
    let bottom = start.at(3) ?? 0.0
    if kind == "move" {
        let across = (left + to_x - from_x).clamp(0.0, 1.0 - (right - left))
        let down = (top + to_y - from_y).clamp(0.0, 1.0 - (bottom - top))
        [across, down, across + (right - left), down + (bottom - top)]
    } else {
        let west = if kind.contains("w") { to_x.clamp(0.0, right - 0.002) } else { left }
        let east = if kind.contains("e") { to_x.clamp(left + 0.002, 1.0) } else { right }
        let north = if kind.contains("n") { to_y.clamp(0.0, bottom - 0.002) } else { top }
        let south = if kind.contains("s") { to_y.clamp(top + 0.002, 1.0) } else { bottom }
        [west, north, east, south]
    }
}

/// How the drag that ended changes what the bar holds: a new area is added, and one moved or
/// resized replaces the last.
fn drawn_mode(kind: Text) -> Text {
    if kind == "new" { "add" } else { "replace-last" }
}

/// The area the drag that ended adds or changes, as the capture takes it, in the display's own
/// pixels: one area, or none when a press drew nothing.
fn drawn_list(
    c: session.Captures,
    kind: Text,
    from_x: Float,
    from_y: Float,
    to_x: Float,
    to_y: Float,
) -> List<Text> {
    let width = dimension(c, 2)
    let height = dimension(c, 3)
    if kind == "new" {
        let area = dragged(from_x, from_y, to_x, to_y)
        if selection_small(c, area) { [] } else { [region_text(area, width, height)] }
    } else if selection_last(c).len() == 0 {
        []
    } else {
        [
            region_text(
                moved_region(selection_last(c), kind, from_x, from_y, to_x, to_y),
                width,
                height,
            ),
        ]
    }
}

/// The window under the point `(x, y)` of the display, as its identifier, or empty for
/// none.
fn window_at(c: session.Captures, x: Float, y: Float) -> Text {
    let at_x = display_at(c, 0) + x * dimension(c, 2)
    let at_y = display_at(c, 1) + y * dimension(c, 3)
    let found = c.windows.find(w -> window_holds(w, at_x, at_y))
    if let w = found { w.id } else { "" }
}

fn window_holds(w: session.CapturesWindow, x: Float, y: Float) -> Bool {
    let left = (w.rect.at(0) ?? 0).to_float()
    let top = (w.rect.at(1) ?? 0).to_float()
    let width = (w.rect.at(2) ?? 0).to_float()
    let height = (w.rect.at(3) ?? 0).to_float()
    x >= left and x <= left + width and y >= top and y <= top + height
}

/// What the person choosing sees: the display dimmed around the areas they drew, the
/// windows to pick outlined, and the area a recording takes outlined while it runs.
fn chooser(
    c: session.Captures,
    dragging: Bool,
    from_x: Float,
    from_y: Float,
    to_x: Float,
    to_y: Float,
    kind: Text,
) -> List<ui.Shape> {
    if c.asking == "window" {
        windows_choice(c)
    } else {
        let clear = clear_rect(c, dragging, from_x, from_y, to_x, to_y, kind)
        if clear.len() == 0 {
            [
                ui.Shape.area(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.0, colour: "#00000066"),
                ui.Shape.text(
                    x: 0.5,
                    y: 0.5,
                    text: "Drag to choose the area to capture",
                    role: .heading,
                    ink: .ink,
                    anchor: .middle,
                ),
            ]
        } else {
            selection_choice(c, clear, dragging, kind, from_x, from_y, to_x, to_y)
        }
    }
}

/// The area kept clear of the dim: every area drawn, and what the drag going on makes.
fn clear_rect(
    c: session.Captures,
    dragging: Bool,
    from_x: Float,
    from_y: Float,
    to_x: Float,
    to_y: Float,
    kind: Text,
) -> List<Float> {
    let drawn = selection_union(c)
    if not dragging {
        drawn
    } else if kind == "new" {
        combine(drawn, dragged(from_x, from_y, to_x, to_y))
    } else {
        combine(drawn, moved_region(selection_last(c), kind, from_x, from_y, to_x, to_y))
    }
}

fn selection_union(c: session.Captures) -> List<Float> {
    union_upto(c, 0, [])
}

fn union_upto(c: session.Captures, at: Int, bounds: List<Float>) -> List<Float> {
    if at + 3 >= c.selection.len() {
        bounds
    } else {
        union_upto(c, at + 4, combine(bounds, selection_at(c, at / 4)))
    }
}

fn combine(a: List<Float>, b: List<Float>) -> List<Float> {
    if a.len() == 0 {
        b
    } else if b.len() == 0 {
        a
    } else {
        [
            (a.at(0) ?? 0.0).min(b.at(0) ?? 0.0),
            (a.at(1) ?? 0.0).min(b.at(1) ?? 0.0),
            (a.at(2) ?? 0.0).max(b.at(2) ?? 0.0),
            (a.at(3) ?? 0.0).max(b.at(3) ?? 0.0),
        ]
    }
}

/// The dimmed display around `clear`, every area drawn outlined, the drag going on
/// outlined, and the last area's handles.
fn selection_choice(
    c: session.Captures,
    clear: List<Float>,
    dragging: Bool,
    kind: Text,
    from_x: Float,
    from_y: Float,
    to_x: Float,
    to_y: Float,
) -> List<ui.Shape> {
    let left = clear.at(0) ?? 0.0
    let top = clear.at(1) ?? 0.0
    let right = clear.at(2) ?? 1.0
    let bottom = clear.at(3) ?? 1.0
    let dim = "#00000066"
    let dragged_outline = if dragging and kind == "new" {
        [outline_rect(dragged(from_x, from_y, to_x, to_y))]
    } else { [] }
    [
        ui.Shape.area(x: 0.0, y: 0.0, w: 1.0, h: top.max(0.0), round: 0.0, colour: dim),
        ui.Shape.area(
            x: 0.0,
            y: bottom,
            w: 1.0,
            h: (1.0 - bottom).max(0.0),
            round: 0.0,
            colour: dim,
        ),
        ui.Shape.area(
            x: 0.0,
            y: top,
            w: left.max(0.0),
            h: (bottom - top).max(0.0),
            round: 0.0,
            colour: dim,
        ),
        ui.Shape.area(
            x: right,
            y: top,
            w: (1.0 - right).max(0.0),
            h: (bottom - top).max(0.0),
            round: 0.0,
            colour: dim,
        ),
    ]
        + selection_outlines(c)
        + dragged_outline
        + handles(c)
        + scope_shapes(c)
}

fn selection_outlines(c: session.Captures) -> List<ui.Shape> {
    outlines_upto(c, 0)
}

fn outlines_upto(c: session.Captures, at: Int) -> List<ui.Shape> {
    if at + 3 >= c.selection.len() {
        []
    } else {
        [outline_rect(selection_at(c, at / 4))] + outlines_upto(c, at + 4)
    }
}

fn outline_rect(area: List<Float>) -> ui.Shape {
    ui.Shape.rect(
        x: area.at(0) ?? 0.0,
        y: area.at(1) ?? 0.0,
        w: ((area.at(2) ?? 0.0) - (area.at(0) ?? 0.0)).max(0.0),
        h: ((area.at(3) ?? 0.0) - (area.at(1) ?? 0.0)).max(0.0),
        round: 0.0,
        stroke: .some(.accent),
        weight: .strong,
    )
}

/// The eight handles of the last area drawn.
fn handles(c: session.Captures) -> List<ui.Shape> {
    let area = selection_last(c)
    if area.len() == 0 {
        []
    } else {
        let left = area.at(0) ?? 0.0
        let top = area.at(1) ?? 0.0
        let right = area.at(2) ?? 0.0
        let bottom = area.at(3) ?? 0.0
        let across = (left + right) / 2.0
        let down = (top + bottom) / 2.0
        let side = 0.012
        [
            handle(left, top, side),
            handle(across, top, side),
            handle(right, top, side),
            handle(right, down, side),
            handle(right, bottom, side),
            handle(across, bottom, side),
            handle(left, bottom, side),
            handle(left, down, side),
        ]
    }
}

fn handle(x: Float, y: Float, side: Float) -> ui.Shape {
    ui.Shape.area(
        x: x - side / 2.0,
        y: y - side / 2.0,
        w: side,
        h: side,
        round: 0.5,
        colour: "#ffffff",
    )
}

/// The display dimmed, with each window a capture may take outlined: the person presses
/// one to take it.
fn windows_choice(c: session.Captures) -> List<ui.Shape> {
    [ui.Shape.area(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.0, colour: "#00000066")]
        + c.windows.map(w -> window_shape(c, w))
}

fn window_shape(c: session.Captures, w: session.CapturesWindow) -> ui.Shape {
    let width = dimension(c, 2)
    let height = dimension(c, 3)
    ui.Shape.rect(
        x: ((w.rect.at(0) ?? 0).to_float() - display_at(c, 0)) / width,
        y: ((w.rect.at(1) ?? 0).to_float() - display_at(c, 1)) / height,
        w: (w.rect.at(2) ?? 0).to_float() / width,
        h: (w.rect.at(3) ?? 0).to_float() / height,
        round: 0.0,
        stroke: .some(.accent),
        weight: .strong,
    )
}

/// The area a recording takes, outlined while it runs.
fn outline(c: session.Captures) -> List<ui.Shape> {
    scope_shapes(c)
}

fn scope_shapes(c: session.Captures) -> List<ui.Shape> {
    scope_from(c, 0)
}

fn scope_from(c: session.Captures, at: Int) -> List<ui.Shape> {
    if at + 3 >= c.scope.len() {
        []
    } else {
        let width = dimension(c, 2)
        let height = dimension(c, 3)
        [
            ui.Shape.rect(
                x: ((c.scope.at(at) ?? 0).to_float() - display_at(c, 0)) / width,
                y: ((c.scope.at(at + 1) ?? 0).to_float() - display_at(c, 1)) / height,
                w: (c.scope.at(at + 2) ?? 0).to_float() / width,
                h: (c.scope.at(at + 3) ?? 0).to_float() / height,
                round: 0.0,
                stroke: .some(.accent),
                weight: .strong,
            ),
        ]
            + scope_from(c, at + 4)
    }
}

// ---------------------------------------------------------------- the words
/// The app a window is of, where it says one.
fn app_name(window: session.CapturesWindow) -> Option<Text> {
    if window.app == "" { .none } else { .some(window.app) }
}

/// What of the desktop a capture takes, as the verbs name it.
fn source_word(target: Int) -> Text {
    if target == 0 {
        "region"
    } else if target == 1 { "window" } else if target == 2 { "display" } else { "strip" }
}

/// What sound a capture takes, as the verbs name it.
fn audio_word(sound: Bool, microphone: Bool) -> Text {
    if sound and microphone {
        "system-and-microphone"
    } else if sound { "system" } else if microphone { "microphone" } else { "none" }
}

/// Where a screenshot goes, as the verbs name it.
fn destination_word(clipboard: Bool) -> Text {
    if clipboard { "both" } else { "file" }
}

/// How long a recording has run, in minutes and seconds.
fn clock(total: Int) -> Text {
    let seconds = total - total / 60 * 60
    if seconds < 10 { "{total / 60}:0{seconds}" } else { "{total / 60}:{seconds}" }
}

/// The delay's place in its choices.
fn delay_index(delay: Int) -> Int {
    if delay == 3 { 1 } else if delay == 5 { 2 } else if delay == 10 { 3 } else { 0 }
}

/// What became of the last send, in the person's words.
fn sent_words(sent: session.CapturesSent) -> Text {
    if sent.kind == "offered" {
        "Offered to {sent.device}; accept it there to save"
    } else if sent.kind == "saved" {
        "Saved to this workspace's files as {sent.name}"
    } else { refusal_words(sent) }
}

/// Why a screenshot went nowhere, in the person's words.
fn refusal_words(sent: session.CapturesSent) -> Text {
    if sent.refusal == "sync-off" {
        "Device sync is not running"
    } else if sent.refusal == "offline" {
        "That device is no longer online"
    } else if sent.refusal == "gone" {
        "The screenshot {sent.path} is gone"
    } else if sent.refusal == "not-kept" {
        "There is no screenshot to send"
    } else if sent.refusal == "no-folder" {
        "{sent.path} has no folder"
    } else if sent.refusal == "too-large" {
        "A Nearby send is smaller than this screenshot"
    } else if sent.refusal == "no-workspace" {
        "This session has no workspace open"
    } else if sent.refusal == "no-file-name" {
        "{sent.path} has no file name"
    } else if sent.refusal == "create-failed" {
        "Cannot create {sent.path}: {sent.reason}"
    } else if sent.refusal == "save-failed" {
        "Cannot save to this workspace's files: {sent.reason}"
    } else if sent.refusal == "too-many" {
        "Every name in {sent.path} is taken"
    } else {
        "The screenshot was not offered: {sent.reason}"
    }
}

/// Why a capture the person took did not come out, in the person's words. The
/// system's own error is never what the person reads.
fn failed_words(failed: session.CapturesFailed) -> Text {
    if failed.kind == "not-written" {
        "Couldn't save the screenshot: {write_cause(failed)}"
    } else if failed.kind == "not-opened" {
        "{failed.path} could not be opened: {failed.error}"
    } else if failed.kind == "recording-not-started" {
        "A recording was not started: {failed.why}"
    } else if failed.kind == "recording-stopped" {
        "The recording stopped: {failed.why}"
    } else if failed.kind == "replay-not-started" {
        "The last half minute could not be kept: {failed.why}"
    } else if failed.kind == "replay-stopped" {
        "The last half minute is not kept any more: {failed.why}"
    } else if failed.kind == "sound-lost" {
        "The recording carries no more sound: its source stopped"
    } else if failed.kind == "not-taken" {
        "A screenshot was not taken: {failed.why}"
    } else if failed.kind == "not-copied" {
        "A screenshot was saved, but not copied: {failed.why}"
    } else if failed.kind == "not-read" {
        "A screenshot was not copied: {failed.why}"
    } else if failed.kind == "not-marked" {
        "Couldn't open the screenshot for marking up: {failed.why}"
    } else {
        "A clip of what just happened was not saved: {failed.why}"
    }
}

/// Why a folder refused a screenshot, as what it means for the person.
fn write_cause(failed: session.CapturesFailed) -> Text {
    if failed.cause == "permission" {
        "Tilo can't write to {failed.folder}"
    } else if failed.cause == "no-room" {
        "there's no room left in {failed.folder}"
    } else if failed.cause == "read-only" {
        "{failed.folder} is read-only"
    } else if failed.cause == "folder" {
        "there's no folder at {failed.folder}"
    } else {
        "the system wouldn't let Tilo write to {failed.folder}"
    }
}
