/// The workspace's PDFs: what can be opened, and how one opens.
// ! The reader's views: the workspace's PDFs, the pages of one, and the panels beside them.
view library(lib: Library) {
    std.page(lib) {
        header: {
            library_head(lib)
        }
        if lib.documents.is_empty() {
            ui.EmptyState(
                "No PDFs yet",
                message: "Open one from this device, or from the workspace's files.",
                icon: .file,
                action: "Open PDF",
            ) {
                on act: file.choose(open_pdf(lib), accept: ["application/pdf"])
            }
        } else {
            ui.VirtualList(selection_follows_focus: true) {
                on activate(d: Document): open(d)
                for d in lib.documents {
                    ui.ListItem(item: d) {
                        document_row(d)
                    }
                }
            }
        }
    }
}

/// One PDF in a list: what it is called, how many pages it has and why it cannot be read.
view document_row(d: Document) {
    ui.ListRow(
        title: d.source_name,
        secondary: if d.trouble == "" { pages_said(d) } else { d.trouble },
        mark: if d.trouble == "" { .file } else { .triangle_alert },
        tone: if d.trouble == "" { .neutral } else { .warning },
    )
}

/// The library's own controls: opening a PDF, from this device or from the workspace.
template view library_head(lib: Library) {
    ui.Button("Open PDF", icon: .file_plus, role: .primary) {
        on press: file.choose(open_pdf(lib), accept: ["application/pdf"])
    }
}

/// How many pages a document has, in words.
fn pages_said(d: Document) -> Text {
    let count = d.pages.len()
    if count == 1 { "1 page" } else { "{count} pages" }
}

/// The reader: the pages down the window, the rail beside them, and the review panel with what
/// people said, the contents and the signing.
view reader(d: Document) {
    // What the window is doing: which page it stands on, the zoom in percent, how the pages fit the
    // room they have, the tool and its colour, and what it says.
    state page_at: Int = at_page(d)
    state zoom: Float = if d.reading_zoom <= 0.0 { 100.0 } else { d.reading_zoom }
    // "" for the person's own zoom, "width" or "page" for the pages fitted to the column they
    // stand in: the fit is the view's, so it is kept while the window shows the document.
    state fit: Text = ""
    state review: Bool = false
    state tab: Int = 0
    state tool: Text = "select"
    state colour: Text = "#facc15"
    state note: Text = ""
    // A selection being dragged on a page: where it started, as fractions of the page, and the
    // runs of words it covers so far, the first and last counted in.
    state from: Option<List<Float>> = .none
    state to: Option<List<Float>> = .none
    state sel_from: Int = -1
    state sel_to: Int = -1
    // The stroke being drawn with the ink tool, its points x and y in turn.
    state stroke: List<Float> = []
    state finding: Bool = false
    state query: Text = ""
    // The room the pages area has, from this view's own space: what a whole page is fitted to.
    // Each page reads the width of the row it stands in for itself.
    let tall = space.height
    let rem = space.rem
    // Let the shell dock or fold the rail. The space beside it changes when it opens.
    ui.NavShell(
        content_kind: .canvas,
        title: meta(d).title,
        sidebar_title: "Pages",
        sidebar_collapse: .drawer,
    ) {
        // The window's search is the find in this PDF: what the person searches for is marked
        // on the pages, counted above them and stepped through there.
        on search(words: Text): set(query, words).then(set(finding, words.trim() != ""))
        actions: {
            reader_head(d, page_at, zoom, fit, review, tool, colour)
        }
        sidebar: {
            if d.trouble == "" and not d.pages.is_empty() {
                rail_view(d, page_at, zoom, note)
            }
        }
        band: {
            if d.trouble == "" and not d.pages.is_empty() {
                row(gap: .related, align: .center, padding: .related) {
                    spacer()
                    ui.Text(
                        "Page {page_at + 1} of {d.pages.len()}",
                        role: .caption,
                        secondary: true,
                    )
                    ui.Text("·", role: .caption, secondary: true)
                    ui.Text(zoom_said(fit, zoom.round()), role: .caption, secondary: true)
                }
            }
        }
        content: {
            stack(gap: .group, fill: true) {
                if d.trouble != "" {
                    ui.EmptyState(
                        "This PDF cannot be opened",
                        message: d.trouble,
                        icon: .triangle_alert,
                        action: "Try again",
                        error: true,
                    ) {
                        on act: if let p = d.pages.at(page_at) {
                            show_page(d, p, width_for(d))
                        } else { lay_out(d) }
                    }
                } else if d.pages.is_empty() {
                    ui.EmptyState("Laying out the pages", icon: .file)
                } else {
                    // Give the page we opened or jumped to the first frame after layout.
                    // A quick run of page turns cancels work on the pages we skipped.
                    if let p = d.pages.at(page_at) {
                        let width = width_for(d)
                        if p.source_page > 0
                            and (not p.read
                                or not d.pictures.any(x -> x.page == p and x.width == width)) {
                            ui.Timer(after: 0.05, restart: "{p.id}:{width}") {
                                on tick: show_page(d, p, width).then(read_page(d, p))
                            }
                        }
                    }
                    if finding {
                        find_bar(d, query, page_at)
                    }
                    if note != "" {
                        ui.Banner(note, kind: .info, action: "Dismiss") {
                            on act: set(note, "")
                        }
                    }
                    row(gap: .none, fill) {
                        // The pages, each built as it scrolls into view: turning to one, in the rail or
                        // with the window's keys, scrolls the list to its row.
                        ui.VirtualList(fill, page_column: true, reveal: at_page_row(d, page_at)) {
                            // A page chosen here, or the page a search hit names, is
                            // where the reader is, as turning to it in the rail is.
                            on select(p: Page): remember_reading(d, p, 0.0, zoom)
                                .then(
                                    set(page_at, d.pages.index_of(p) ?? 0),
                                )
                            for p in d.pages {
                                ui.ListItem(item: p) {
                                    page_sheet(
                                        d,
                                        p,
                                        zoom,
                                        fit,
                                        tall,
                                        rem,
                                        tool,
                                        colour,
                                        from,
                                        to,
                                        note,
                                        sel_from,
                                        sel_to,
                                        page_at,
                                        query,
                                        finding,
                                        stroke,
                                    )
                                }
                            }
                        }
                        if review {
                            review_panel(d, tab)
                        }
                    }
                }
            }
        }
    }
}

/// The page the window opens on: the one the reader left off at.
fn at_page(d: Document) -> Int {
    if let p = d.reading_page { d.pages.index_of(p) ?? 0 } else { 0 }
}

/// The reader's own controls: turning pages, the zoom, the tool and its colour, the review panel,
/// and saving a copy with the mark-up.
template view reader_head(
    d: Document,
    page_at: State<Int>,
    zoom: State<Float>,
    fit: State<Text>,
    review: State<Bool>,
    tool: State<Text>,
    colour: State<Text>,
) {
    let percent = zoom.round()
    ui.Button("Previous", icon: .chevron_left, icon_only: true) {
        on press: turn_to(d, stepped(d, page_at, -1), zoom)
            .then(set(page_at, stepped(d, page_at, -1)))
    }
    ui.Button("Next", icon: .chevron_right, icon_only: true) {
        on press: turn_to(d, stepped(d, page_at, 1), zoom)
            .then(set(page_at, stepped(d, page_at, 1)))
    }
    ui.Button("Zoom out", icon: .zoom_out, icon_only: true) {
        on press: set(fit, "").then(set(zoom, (zoom * 0.8).clamp(25.0, 1600.0)))
    }
    ui.Button("Zoom in", icon: .zoom_in, icon_only: true) {
        on press: set(fit, "").then(set(zoom, (zoom * 1.25).clamp(25.0, 1600.0)))
    }
    ui.Button("Fit width", icon: .expand, icon_only: true, toggled: fit == "width") {
        on press: set(fit, if fit == "width" { "" } else { "width" })
    }
    ui.Button("Fit page", icon: .maximize, icon_only: true, toggled: fit == "page") {
        on press: set(fit, if fit == "page" { "" } else { "page" })
    }
    ui.MenuButton("{percent}%") {
        for step in zoom_steps() {
            ui.MenuItem("{step}%", checked: fit == "" and percent == step) {
                on choose: set(fit, "").then(set(zoom, step.to_float()))
            }
        }
    }
    ui.MenuButton(
        "Tools",
        icon: if tool == "ink" {
            .pencil
        } else if tool == "note" {
            .message_square
        } else if tool == "text" {
            .text_cursor
        } else if tool == "sign" {
            .square_pen
        } else if tool == "picture" {
            .image
        } else if tool == "select" { .mouse_pointer_2 } else { .highlighter },
        icon_only: true,
    ) {
        ui.MenuItem("Select", icon: .mouse_pointer_2, checked: tool == "select") {
            on choose: set(tool, "select")
        }
        ui.MenuSeparator()
        ui.MenuItem("Highlight", icon: .highlighter, checked: tool == "highlight") {
            on choose: set(tool, "highlight")
        }
        ui.MenuItem("Underline", icon: .underline, checked: tool == "underline") {
            on choose: set(tool, "underline")
        }
        ui.MenuItem("Strike through", icon: .strikethrough, checked: tool == "strikeout") {
            on choose: set(tool, "strikeout")
        }
        ui.MenuItem("Squiggle", icon: .pencil, checked: tool == "squiggly") {
            on choose: set(tool, "squiggly")
        }
        ui.MenuSeparator()
        ui.MenuItem("Draw", icon: .pencil, checked: tool == "ink") {
            on choose: set(tool, "ink")
        }
        ui.MenuItem("Note", icon: .message_square, checked: tool == "note") {
            on choose: set(tool, "note")
        }
        ui.MenuItem("Text box", icon: .text_cursor, checked: tool == "text") {
            on choose: set(tool, "text")
        }
        ui.MenuItem("Sign", icon: .square_pen, checked: tool == "sign") {
            on choose: set(tool, "sign")
        }
        ui.MenuItem("Picture", icon: .image, checked: tool == "picture") {
            on choose: set(tool, "picture")
        }
    }
    ui.MenuButton("Colour", icon: .palette, icon_only: true) {
        for c in marker_colours() {
            ui.MenuItem(c.name, checked: colour == c.value) {
                on choose: set(colour, c.value)
            }
        }
    }
    ui.Button("Review", icon: .message_circle, icon_only: true, toggled: review) {
        on press: set(review, not review)
    }
    ui.Button("Save a copy", icon: .download, icon_only: true) {
        on press: file.save(save_copy(d), name: "Document (annotated).pdf")
    }
}

/// What the zoom stands at, in words: the fit the person chose, else the percent.
fn zoom_said(fit: Text, percent: Int) -> Text {
    if fit == "width" { "Fit width" } else if fit == "page" { "Fit page" } else { "{percent}%" }
}

/// The zoom steps the zoom menu offers, in percent.
fn zoom_steps() -> List<Int> {
    [50, 75, 100, 125, 150, 200, 400]
}

/// The zoom, in percent, a page stands at: the person's own, or the one that fits it to the room
/// it has — its width, or the whole page in the column's height, whichever is smaller.
fn page_zoom(p: Page, fit: Text, zoom: Float, room: Float, tall: Float) -> Float {
    if fit == "width" {
        fitted(room, p.width)
    } else if fit == "page" {
        fitted(room, p.width).min(fitted(tall, p.height))
    } else { zoom }
}

/// A PDF point in device-independent pixels: 72 to the inch, against the screen's 96.
fn point() -> Float {
    4.0 / 3.0
}

/// The zoom, in percent, at which a page `size` points across stands in `room` pixels.
fn fitted(room: Float, size: Float) -> Float {
    if size <= 0.0 {
        100.0
    } else {
        (room / (size * point()) * 100.0).clamp(10.0, 1600.0)
    }
}

/// The colours a marker comes in.
fn marker_colours() -> List<MarkColour> {
    [
        MarkColour(name: "Yellow", value: "#facc15"),
        MarkColour(name: "Green", value: "#4ade80"),
        MarkColour(name: "Pink", value: "#f472b6"),
        MarkColour(name: "Blue", value: "#60a5fa"),
        MarkColour(name: "Purple", value: "#c084fc"),
    ]
}

/// A marker colour, by the name it is chosen by and the colour it draws.
type MarkColour {
    name: Text
    value: Text
}

/// How many conversations about the document are open: what the review button's dot counts.
fn open_comments(d: Document) -> Int {
    d.comments.filter(c -> not c.resolved).count()
}

/// The page `step` places from `at`, kept inside the document.
fn stepped(d: Document, at: Int, step: Int) -> Int {
    (at + step).clamp(0, d.pages.len() - 1)
}

/// The rail of page thumbnails beside the pages: choosing one turns to it, dragging reorders,
/// and its foot takes more pages in.
view rail_view(d: Document, page_at: State<Int>, zoom: State<Float>, note: State<Text>) {
    let at = d.pages.at(page_at)
    ui.PageSidebar(
        aspect: if let p = at { p.width / p.height } else { 0.77 },
        count: d.pages.len(),
        current: page_at + 1,
        header: "Pages",
        add: "Import…",
        pictures: d.pages.map(p -> page_picture(d, p)),
    ) {
        on select(index: Int): turn_to(d, index, zoom).then(set(page_at, index))
        on reorder(index: Int, at: Int): reorder(d, index, at)
        on add_page: file.choose(import_after(d, at), accept: ["application/pdf", "image/*"])
    }
}

/// The address of the picture a page is drawn by, as the reader shows it; empty until the
/// engine has drawn the page, so its thumbnail keeps its placeholder until then.
fn page_picture(d: Document, p: Page) -> Text {
    if let held = d.pictures.find(x -> x.page == p) { held.url } else { "" }
}

/// The row the page column shows for the page at `at`: what the list scrolls to when the person
/// turns a page.
fn at_page_row(d: Document, at: Int) -> Option<Text> {
    if let p = d.pages.at(at) { .some(p.id) } else { .none }
}

/// Remembers that the reader turned to the page at `at`.
action turn_to(d: Document, at: Int, zoom: Float) (label: "Turn to a page") {
    if let p = d.pages.at(at) {
        remember_reading(d, p, 0.0, zoom)
        show_page(d, p, width_for(d))
        read_page(d, p)
    }
}

/// Puts the page at `index` where the rail dropped it: after the page at `at`.
action reorder(d: Document, index: Int, at: Int) (label: "Move a page", did: "moved a page") {
    let moved = d.pages.at(index)
    let over = d.pages.at(at)
    if let p = moved {
        if let q = over { if p != q { d.pages.move(p, after: q) } }
    }
}

/// Imports pages after `p`: what the rail's add asks the person for.
action import_after(d: Document, p: Option<Page>, file: File) -> Document (label: "Import pages") {
    import_pages(d, p, file)
    d
}

/// One page of the document, drawn as the engine renders it with its marks over it.
view page_sheet(
    d: Document,
    p: Page,
    zoom: State<Float>,
    fit: Text,
    tall: Float,
    rem: Float,
    tool: Text,
    colour: Text,
    from: State<Option<List<Float>>>,
    to: State<Option<List<Float>>>,
    note: State<Text>,
    sel_from: State<Int>,
    sel_to: State<Int>,
    page_at: State<Int>,
    query: Text,
    finding: Bool,
    stroke: State<List<Float>>,
) {
    let picture = d.pictures.find(x -> x.page == p)
    let shown = if let held = picture { held.url } else { "" }
    // The page's own room is the width of the row it stands in; the whole page's is the room the
    // pages area has, which the reader passes down.
    let scale = page_zoom(p, fit, zoom, space.width * rem, tall * rem)
    let width = p.width * point() * (scale / 100.0) * 1dp
    let at = d.pages.index_of(p) ?? 0
    stack(gap: .related) {
        layers(aspect: p.width / p.height, max: width) {
            if shown == "" {
                ui.Skeleton(.block, fill: true, max: width)
            } else {
                ui.Image(
                    shown,
                    alt: page_alt(p),
                    aspect: p.width / p.height,
                    fit: .contain,
                    max: width,
                )
            }
            ui.Drawing(
                mark_shapes(d, p, from, to, sel_from, sel_to, query, finding, stroke),
                meaning: .picture,
                label: "Page {p.source_page}, its marks",
                max: width,
                aspect: p.width / p.height,
            ) {
                on press_at(at: List<Float>): press(d, p, at, tool, colour)
                    .then(read_page(d, p))
                    .then(
                        set(
                            note,
                            if link_said(d, p, at) != "" {
                                link_said(d, p, at)
                            } else { pressed_note(tool) },
                        ),
                    )
                    .then(
                        set(
                            from,
                            if tool == "select"
                                or tool == "picture"
                                or tool == "highlight"
                                or tool == "underline"
                                or tool == "strikeout"
                                or tool == "squiggly" {
                                .some(at)
                            } else { .none },
                        ),
                    )
                    .then(
                        set(
                            to,
                            if tool == "select"
                                or tool == "picture"
                                or tool == "highlight"
                                or tool == "underline"
                                or tool == "strikeout"
                                or tool == "squiggly" {
                                .some(at)
                            } else { .none },
                        ),
                    )
                    .then(set(stroke, if tool == "ink" { at } else { [] }))
                on drag_at(at: List<Float>): set(to, .some(at))
                    .then(
                        set(
                            stroke,
                            if tool == "ink" { [stroke, at].flat_map(x -> x) } else { stroke },
                        ),
                    )
                on release_at: {
                    // The picture tool takes the box the person dragged over as a copy of the
                    // page's part, never as a marking.
                    if tool == "picture" {
                        let said = if picture == .none {
                            "The page is not drawn yet"
                        } else if box_big_enough(p, from, to) {
                            "Copied part of the page"
                        } else { "Drag over the part of the page to copy" }
                        copy_region(d, p, from ?? [], to ?? [])
                            .then(set(note, said))
                            .then(set(from, .none))
                            .then(set(to, .none))
                    } else {
                        release(d, p, tool, colour, from, to, stroke)
                            .then(
                                set(note, released_note(tool, from, to)),
                            )
                            .then(set(from, .none))
                            .then(set(to, .none))
                            .then(set(stroke, []))
                            .then(
                                set(sel_from, picked_from(p, from, to)),
                            )
                            .then(set(sel_to, picked_to(p, from, to)))
                    }
                }
            }
            // The fields and signatures the file places, standing over the picture where it puts
            // them rather than in a column under it.
            if d.fields.any(f -> f.page == p.source_page) or d.signatures.any(s -> s.page == p) {
                page_placements(d, p)
            }
        }
        row(gap: .related, align: .center) {
            ui.Text("Page {at + 1} of {d.pages.len()}", role: .caption, secondary: true)
            ui.Button("Rotate", icon: .rotate_cw, role: .plain, size: .small) {
                on press: rotate_page(d, p)
            }
            ui.MenuButton("More", icon: .ellipsis, icon_only: true) {
                ui.MenuItem("Duplicate this page", icon: .copy) {
                    on choose: duplicate_page(d, p)
                }
                ui.MenuItem("Move to the front", icon: .arrow_up) {
                    on choose: move_page(d, p, after: .none)
                }
                ui.MenuItem("Move to the end", icon: .arrow_down) {
                    on choose: move_page(d, p, after: d.pages.last())
                }
                ui.MenuSeparator
                ui.MenuItem("Delete this page", icon: .trash, destructive: true) {
                    on choose: delete_page(d, p)
                }
            }
        }
        if sel_from >= 0 and sel_to >= 0 {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("{selected_words(p, sel_from, sel_to)}", role: .caption, secondary: true)
                ui.Button("Highlight", icon: .highlighter, size: .small) {
                    on press: mark_selection(d, p, "highlight", colour, sel_from, sel_to)
                        .then(set(sel_from, -1))
                        .then(set(sel_to, -1))
                }
                ui.Button("Underline", icon: .underline, size: .small) {
                    on press: mark_selection(d, p, "underline", colour, sel_from, sel_to)
                        .then(set(sel_from, -1))
                        .then(set(sel_to, -1))
                }
                ui.Button("Strike through", icon: .strikethrough, size: .small) {
                    on press: mark_selection(d, p, "strikeout", colour, sel_from, sel_to)
                        .then(set(sel_from, -1))
                        .then(set(sel_to, -1))
                }
                ui.Button("Squiggle", icon: .pencil, size: .small) {
                    on press: mark_selection(d, p, "squiggly", colour, sel_from, sel_to)
                        .then(set(sel_from, -1))
                        .then(set(sel_to, -1))
                }
                ui.Button("Copy", icon: .copy, size: .small) {
                    on press: copy_selected(d, p, sel_from, sel_to)
                }
                ui.Button("Select all", icon: .box, size: .small) {
                    on press: set(sel_from, 0).then(set(sel_to, p.run_words.len() - 1))
                }
                ui.Button("Dismiss", icon: .x, size: .small) {
                    on press: set(sel_from, -1).then(set(sel_to, -1))
                }
            }
        }
        let links = d.links.filter(l -> l.page == p)
        if not links.is_empty() {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Links", role: .caption, secondary: true)
                for l in links {
                    if l.kind == "page" {
                        ui.Button("Page {l.to}", icon: .arrow_right, role: .plain, size: .small) {
                            on press: set(page_at, (l.to.to_int() ?? 1) - 1).then(set(note, ""))
                        }
                    } else if l.kind == "uri" {
                        ui.Link(l.to, label: l.to)
                    } else {
                        ui.Text(l.to, role: .caption, secondary: true)
                    }
                }
            }
        }
        for f in d.fields.filter(f -> f.page == p.source_page) {
            field_note(d, f)
        }
    }
}

/// The page's form fields and signatures, standing over its picture where the file puts them: a
/// field at its box, a signature at its own, moved by dragging it to a new place.
view page_placements(d: Document, p: Page) {
    ui.Stage(
        name: "Page {p.source_page}, its fields and signatures",
        canvas: [p.width.round(), p.height.round()],
        still: true,
    ) {
        for f in d.fields.filter(f -> f.page == p.source_page) {
            ui.StagePin(
                name: f.name,
                x: field_box(f, 0).round(),
                y: field_box(f, 1).round(),
                width: field_box(f, 2).round(),
                height: field_box(f, 3).round(),
            ) {
                field_widget(d, f)
            }
        }
        for s in d.signatures.filter(s -> s.page == p) {
            ui.StagePin(
                name: s.signer,
                x: s.x.round(),
                y: s.y.round(),
                width: s.width.round(),
                height: s.height.round(),
                moves: true,
                item: s.id,
            ) {
                signature_body(s)
            }
        }
        on moved(who: Text, at: List<Int>): move_placed_signature(d, p, who, at)
    }
}

/// One of a field's box measures, in points: its x, y, width or height, by `at`.
fn field_box(f: Field, at: Int) -> Float {
    f.rect.at(at) ?? 0.0
}

/// The first run a selection covers, counted in, or -1 when it covers none.
fn picked_from(p: Page, start: Option<List<Float>>, end: Option<List<Float>>) -> Int {
    if let s = start {
        if let e = end { runs_in(p, s, e).at(0) ?? -1 } else { -1 }
    } else { -1 }
}

/// The last run a selection covers, counted in, or -1 when it covers none.
fn picked_to(p: Page, start: Option<List<Float>>, end: Option<List<Float>>) -> Int {
    if let s = start {
        if let e = end { runs_in(p, s, e).at(1) ?? -1 } else { -1 }
    } else { -1 }
}

/// The link of `p` the press at `at` lands on, when one does.
fn link_at(d: Document, p: Page, at: List<Float>) -> Option<Link> {
    let x = (at.at(0) ?? 0.0) * p.width
    let y = (at.at(1) ?? 0.0) * p.height
    d.links.find(l -> l.page == p and box_holds(l.rect, x, y))
}

/// Whether a link's box, in points, holds the point `x`, `y`.
fn box_holds(rect: List<Float>, x: Float, y: Float) -> Bool {
    let bx = rect.at(0) ?? 0.0
    let by = rect.at(1) ?? 0.0
    let bw = rect.at(2) ?? 0.0
    let bh = rect.at(3) ?? 0.0
    x >= bx and x <= bx + bw and y >= by and y <= by + bh
}

/// What pressing a link says: where it leads, or nothing when no link is there.
fn link_said(d: Document, p: Page, at: List<Float>) -> Text {
    match link_at(d, p, at) {
        .some(l) => {
            if l.kind == "page" { "This link leads to page {l.to}" } else { "Link: {l.to}" }
        }
        .none => "",
    }
}

/// What pressing on a page does, by the tool the window holds: places a note, a text box or a
/// signature where the person pressed. A marking tool starts a selection instead, which the
/// window keeps.
action press(d: Document, p: Page, at: List<Float>, tool: Text, colour: Text) (
    label: "Press a page",
) {
    let x = (at.at(0) ?? 0.0) * p.width
    let y = (at.at(1) ?? 0.0) * p.height
    if tool == "note" {
        new_note(d, p, x, y, colour)
    } else if tool == "text" {
        new_text_box(d, p, x, y, 200.0, 32.0)
    } else if tool == "sign" { place_signature(d, p, x, y) }
}

/// What letting go does: ink keeps the stroke drawn, and a marking tool marks the words the box
/// covers, or the box itself where the page's words are not read.
action release(
    d: Document,
    p: Page,
    tool: Text,
    colour: Text,
    start: Option<List<Float>>,
    end: Option<List<Float>>,
    stroke: List<Float>,
) (label: "Release a page") {
    if tool == "ink" {
        if stroke.len() >= 2 {
            draw_ink(d, p, colour, [stroke])
        } else {
            if let e = end {
                draw_ink(d, p, colour, [[e.at(0) ?? 0.0, e.at(1) ?? 0.0]])
            }
        }
    } else if tool != "select"
        and tool != "note"
        and tool != "text"
        and tool != "sign"
        and tool != "picture" {
        if let s = start {
            if let e = end {
                let words = run_rects(p, runs_in(p, s, e))
                if words.is_empty() {
                    mark_text(d, p, tool, colour, box_between(p, s, e))
                } else { mark_text(d, p, tool, colour, words) }
            }
        }
    }
}

/// The boxes, in points, of the runs between `covered`'s first and last, counted in.
fn run_rects(p: Page, covered: List<Int>) -> List<Float> {
    if covered.len() < 2 {
        []
    } else {
        let first = covered.at(0) ?? 0
        let last = covered.at(1) ?? 0
        count_between(first, last).flat_map(i -> run_box(p, i))
    }
}

/// The box of the run at `i` of `p`'s runs, in points of the page.
fn run_box(p: Page, i: Int) -> List<Float> {
    let at = i * 4
    [
        (p.runs.at(at) ?? 0.0) * p.width,
        (p.runs.at(at + 1) ?? 0.0) * p.height,
        (p.runs.at(at + 2) ?? 0.0) * p.width,
        (p.runs.at(at + 3) ?? 0.0) * p.height,
    ]
}

/// What pressing says, by the tool.
fn pressed_note(tool: Text) -> Text {
    if tool == "note" {
        "Added a note"
    } else if tool == "text" {
        "Added a text box"
    } else if tool == "sign" { "Signed the page" } else if tool == "ink" { "Drawing" } else { "" }
}

/// Whether the box a person dragged over is big enough to be a picture of something.
fn box_big_enough(p: Page, start: Option<List<Float>>, end: Option<List<Float>>) -> Bool {
    if let from = start {
        if let to = end {
            let across = ((from.at(0) ?? 0.0) - (to.at(0) ?? 0.0)).abs() * p.width
            let down = ((from.at(1) ?? 0.0) - (to.at(1) ?? 0.0)).abs() * p.height
            return across >= 3.0 and down >= 3.0
        } else { false }
    } else { false }
}

/// What letting go says, when it marked something.
fn released_note(tool: Text, start: Option<List<Float>>, end: Option<List<Float>>) -> Text {
    if tool == "ink" {
        if end != .none { "Drew on the page" } else { "" }
    } else if tool != "select" and tool != "note" and tool != "text" and tool != "sign" {
        if start != .none and end != .none { "Marked the page" } else { "" }
    } else { "" }
}

/// The box two points of a page's box make, in the page's points.
fn box_between(p: Page, start: List<Float>, end: List<Float>) -> List<Float> {
    let x1 = (start.at(0) ?? 0.0).min(end.at(0) ?? 0.0) * p.width
    let y1 = (start.at(1) ?? 0.0).min(end.at(1) ?? 0.0) * p.height
    let x2 = (start.at(0) ?? 0.0).max(end.at(0) ?? 0.0) * p.width
    let y2 = (start.at(1) ?? 0.0).max(end.at(1) ?? 0.0) * p.height
    [x1, y1, x2 - x1, y2 - y1]
}

/// The shapes drawn over a page: its marks, the signatures on it, and the selection being made.
fn mark_shapes(
    d: Document,
    p: Page,
    from: Option<List<Float>>,
    to: Option<List<Float>>,
    sel_from: Int,
    sel_to: Int,
    query: Text,
    finding: Bool,
    stroke: List<Float>,
) -> List<ui.Shape> {
    let lines = d.marks
        .filter(m -> m.page == p and m.kind == .markup)
        .flat_map(m -> markup_lines(m, p))
    let ink = d.marks.filter(m -> m.page == p and m.kind == .ink).flat_map(m -> ink_strokes(m))
    let boxes = d.marks
        .filter(m -> m.page == p and (m.kind == .text or m.kind == .note))
        .flat_map(m -> box_shapes(m, p))
    let selected = run_areas(p, sel_from, sel_to, "#60a5fa55")
    let found = if finding { run_hits(p, query) } else { [] }
    let picked = if let start = from {
        if let end = to { [selection_shape(p, start, end)] } else { [] }
    } else { [] }
    let drawn = if stroke.len() >= 2 {
        [ui.Shape.stroke(points: stroke, colour: "#1c212f", width: 0.004)]
    } else { [] }
    [lines, ink, boxes, selected, found, picked, drawn].flat_map(x -> x)
}

/// The runs of `p` from `first` to `finish`, both counted in, as areas in the colour given.
fn run_areas(p: Page, first: Int, finish: Int, colour: Text) -> List<ui.Shape> {
    if first < 0 or finish < 0 or first > finish {
        []
    } else {
        count_between(first, finish).map(i -> run_area(p, i, colour))
    }
}

/// The box of the run at `i` of `p`'s runs, in fractions of the page's box, as an area.
fn run_area(p: Page, i: Int, colour: Text) -> ui.Shape {
    let at = i * 4
    ui.Shape.area(
        x: p.runs.at(at) ?? 0.0,
        y: p.runs.at(at + 1) ?? 0.0,
        w: p.runs.at(at + 2) ?? 0.0,
        h: p.runs.at(at + 3) ?? 0.0,
        round: 0.0,
        colour: colour,
    )
}

/// The runs of `p` that say `query`, as the areas a find marks them with.
fn run_hits(p: Page, query: Text) -> List<ui.Shape> {
    let said = query.trim().lower()
    if said == "" {
        []
    } else {
        count_between(0, p.run_words.len() - 1)
            .filter(i -> (p.run_words.at(i) ?? "").lower().contains(said))
            .flat_map(i -> run_areas(p, i, i, "#facc1555"))
    }
}

/// A text mark's lines over its page.
fn markup_lines(m: Mark, p: Page) -> List<ui.Shape> {
    rect_rows(m.rects, p)
        .map(
            r -> ui.Shape.area(
                x: r.at(0) ?? 0.0,
                y: r.at(1) ?? 0.0,
                w: r.at(2) ?? 0.0,
                h: r.at(3) ?? 0.0,
                round: 0.02,
                colour: m.colour,
            ),
        )
}

/// A mark's rectangles as fractions of its page's box.
fn rect_rows(rects: List<Float>, p: Page) -> List<List<Float>> {
    rect_rows_from(rects, p, 0)
}

/// The rectangles of `rects` from the point `at` on, as fractions of `p`'s box.
fn rect_rows_from(rects: List<Float>, p: Page, at: Int) -> List<List<Float>> {
    if at + 3 >= rects.len() or p.width <= 0.0 or p.height <= 0.0 {
        return []
    }
    let row = [
        (rects.at(at) ?? 0.0) / p.width,
        (rects.at(at + 1) ?? 0.0) / p.height,
        (rects.at(at + 2) ?? 0.0) / p.width,
        (rects.at(at + 3) ?? 0.0) / p.height,
    ]
    [[row], rect_rows_from(rects, p, at + 4)].flat_map(x -> x)
}

/// An ink mark's strokes.
fn ink_strokes(m: Mark) -> List<ui.Shape> {
    m.strokes.map(s -> ui.Shape.stroke(points: s.points, colour: m.colour, width: 0.004))
}

/// A text box's box and words, and a note's marker.
fn box_shapes(m: Mark, p: Page) -> List<ui.Shape> {
    if m.kind == .note {
        let x = if p.width > 0.0 { m.x / p.width } else { 0.0 }
        let y = if p.height > 0.0 { m.y / p.height } else { 0.0 }
        [
            ui.Shape.area(x: x, y: y, w: 0.03, h: 0.03, round: 0.5, colour: m.colour),
            ui.Shape.label(
                x: x + 0.02,
                y: y + 0.01,
                text: m.words,
                colour: "#1c212f",
                size: 0.02,
                anchor: .start,
            ),
        ]
    } else {
        let box = rect_rows(m.rects, p)
        [
            box.map(
                r -> ui.Shape.area(
                    x: r.at(0) ?? 0.0,
                    y: r.at(1) ?? 0.0,
                    w: r.at(2) ?? 0.0,
                    h: r.at(3) ?? 0.0,
                    round: 0.01,
                    colour: "#ffffff00",
                ),
            ),
            [
                ui.Shape.label(
                    x: (box.at(0)?.at(0) ?? 0.0) + 0.005,
                    y: (box.at(0)?.at(1) ?? 0.0) + 0.01,
                    text: m.words,
                    colour: m.colour,
                    size: 0.02,
                    anchor: .start,
                ),
            ],
        ]
            .flat_map(x -> x)
    }
}

/// One placed signature in its own box: the signer's name, or the strokes they drew.
view signature_body(s: Signature) {
    if s.strokes.is_empty() {
        ui.Text(s.signer, role: .label)
    } else {
        ui.Drawing(
            signature_ink(s),
            meaning: .decoration,
            label: "Signature of {s.signer}",
            height: s.height,
        )
    }
}

/// A drawn signature's strokes, in fractions of its own box: the places the person drew them.
fn signature_ink(s: Signature) -> List<ui.Shape> {
    s.strokes.map(stroke -> ui.Shape.stroke(points: stroke.points, colour: "#1c212f", width: 0.01))
}

/// The box a person is dragging over a page, while they drag.
fn selection_shape(p: Page, start: List<Float>, end: List<Float>) -> ui.Shape {
    let x = (start.at(0) ?? 0.0).min(end.at(0) ?? 0.0)
    let y = (start.at(1) ?? 0.0).min(end.at(1) ?? 0.0)
    let w = (start.at(0) ?? 0.0).max(end.at(0) ?? 0.0) - x
    let h = (start.at(1) ?? 0.0).max(end.at(1) ?? 0.0) - y
    ui.Shape.area(x: x, y: y, w: w, h: h, round: 0.0, colour: "#60a5fa55")
}

/// One form field at its own box on its page: its words as a field, its box as a switch, its
/// choice as a menu.
view field_widget(d: Document, f: Field) {
    if f.kind == "checkbox" or f.kind == "radio" {
        ui.Button(
            f.name,
            icon: if d.form_checked.get(f.name) ?? false { .check } else { .square },
            role: .plain,
            toggled: d.form_checked.get(f.name) ?? false,
        ) {
            on press: check_field(d, f.name, not (d.form_checked.get(f.name) ?? false), f.export)
        }
    } else if f.kind == "choice" {
        row(gap: .related, align: .center) {
            ui.Text(f.name, role: .caption)
            ui.MenuButton(d.form_choice.get(f.name) ?? "Choose", icon: .chevron_down) {
                for option in f.options {
                    ui.MenuItem(option) {
                        on choose: choose_field(d, f.name, option)
                    }
                }
            }
        }
    } else {
        ui.TextInput(
            text: d.form_text.get(f.name) ?? "",
            placeholder: f.name,
            read_only: f.read_only,
        ) {
            on submit(word: Text): fill_field(d, f.name, word)
        }
    }
}

/// What the file says of a field, under its page: the one it locks, and the one it needs before
/// a copy goes.
view field_note(d: Document, f: Field) {
    if f.read_only {
        ui.Text("{f.name}: The document locks this field.", role: .caption, secondary: true)
    } else if f.required and field_empty(d, f) {
        ui.Text("{f.name}: The document needs this field filled.", role: .caption, secondary: true)
    }
}

/// Whether a person has filled `f`: its word, its box, or its choice.
fn field_empty(d: Document, f: Field) -> Bool {
    if f.kind == "checkbox" or f.kind == "radio" {
        not (d.form_checked.get(f.name) ?? false)
    } else if f.kind == "choice" {
        (d.form_choice.get(f.name) ?? "") == ""
    } else {
        (d.form_text.get(f.name) ?? "").trim() == ""
    }
}

/// The review panel: what people said, the document's contents and the signing.
view review_panel(d: Document, tab: State<Int>) {
    ui.Docked {
        stack(gap: .none) {
            ui.ViewTabs(selected: tab, label: "Review") {
                ui.Segment("Comments")
                ui.Segment("Contents")
                ui.Segment("Signing")
                on change(i): set(tab, i)
            }
            ui.Scroll(fill_height: true) {
                review_body(d, tab)
            }
        }
    }
}

/// What the review panel shows, by the tab the window holds.
view review_body(d: Document, tab: State<Int>) {
    if tab == 0 {
        comments_panel(d)
    } else if tab == 1 {
        contents_panel(d, tab)
    } else {
        signing_panel(d)
    }
}

/// What people said about the document: each conversation with its answers and what to do with
/// it, and an entry that says something new.
view comments_panel(d: Document) {
    stack(gap: .section) {
        if d.comments.is_empty() {
            ui.Text("Nothing is said about this PDF yet.", role: .caption, secondary: true)
        } else {
            for c in d.comments {
                comment_card(d, c)
            }
        }
        std.add_entry("Say something about this PDF", speak(d))
    }
}

/// Says something about the page the window shows.
action speak(d: Document, words: Text) -> Option<Comment> (label: "Comment") {
    if let page = d.pages.first() { .some(comment_on(d, page, .none, words)) } else { .none }
}

/// One conversation about the document, or about a mark on it.
view comment_card(d: Document, c: Comment) {
    state editing: Bool = false
    state draft: RichText = c.body
    ui.Card {
        row(gap: .related, align: .center) {
            ui.Text(if c.words == "" { "A note" } else { c.words }, role: .label)
            if c.resolved {
                ui.Badge("Resolved", tone: .success)
            }
            ui.MenuButton("More", icon: .ellipsis, icon_only: true, target: c) {
                ui.MenuItem("Edit comment", icon: .pencil) {
                    on choose: set(draft, c.body).then(set(editing, true))
                }
                ui.MenuItem(if c.resolved { "Reopen" } else { "Resolve" }, icon: .check) {
                    on choose: resolve_comment(d, c, not c.resolved)
                }
                ui.MenuItem("Delete", icon: .trash) {
                    on choose: delete_comment(d, c)
                }
            }
        }
        ui.Text("Page {(d.pages.index_of(c.page) ?? 0) + 1}", role: .caption, secondary: true)
        if editing {
            row(gap: .related, align: .center) {
                ui.RichInput(bind: draft, placeholder: "Edit the comment")
                ui.Button("Save", icon: .check, size: .small) {
                    on press: edit_comment(d, c, draft.text).then(set(editing, false))
                }
                ui.Button("Cancel", icon: .x, size: .small) {
                    on press: set(editing, false)
                }
            }
        }
        for r in c.replies {
            row(gap: .related, align: .center) {
                ui.Text(r.words, role: .body, fill: 1.0)
                ui.Button(
                    "Delete reply",
                    icon: .trash,
                    icon_only: true,
                    role: .plain,
                    size: .small,
                ) {
                    on press: delete_reply(d, c, r)
                }
            }
        }
        ui.TextInput(placeholder: "Reply") {
            on submit(word: Text): reply(d, c, word)
        }
    }
}

/// The document's contents: each entry at its depth, choosing one showing its page.
view contents_panel(d: Document, tab: State<Int>) {
    if d.outlines.is_empty() {
        ui.Text("This PDF has no contents.", role: .caption, secondary: true)
    } else {
        stack(gap: .tight) {
            for entry in d.outlines {
                ui.ListRow(title: entry.title, note: "Page {entry.page}", dense: true) {
                    on activate: set(tab, 0)
                }
            }
        }
    }
}

/// The signing: the name typed signatures carry, the pad a signature is drawn on, and where it
/// is placed.
view signing_panel(d: Document) {
    let lib = root Library
    state strokes: List<List<Float>> = []
    state drawing: List<Float> = []
    stack(gap: .section) {
        ui.Section("Sign as") {
            ui.TextInput(bind: lib.signer, placeholder: "Your name")
        }
        ui.Section("Draw a signature") {
            ui.Drawing(
                [
                    [
                        ui.Shape.area(
                            x: 0.0,
                            y: 0.0,
                            w: 1.0,
                            h: 1.0,
                            round: 0.04,
                            colour: "#ffffff",
                        ),
                    ],
                    strokes.map(s -> ui.Shape.stroke(points: s, colour: "#1c212f", width: 0.01)),
                    [ui.Shape.stroke(points: drawing, colour: "#1c212f", width: 0.01)],
                ]
                    .flat_map(x -> x),
                meaning: .decoration,
                label: "Sign here",
                height: 120.0,
            ) {
                on press_at(at: List<Float>): set(drawing, at)
                on drag_at(at: List<Float>): set(drawing, [drawing, at].flat_map(x -> x))
                on release_at: set(strokes, [strokes, [drawing]].flat_map(x -> x))
                    .then(set(drawing, []))
            }
            row(gap: .related) {
                ui.Button("Keep this signature", icon: .check) {
                    on press: draw_signature(lib, strokes)
                }
                ui.Button("Clear", icon: .eraser, role: .plain) {
                    on press: set(strokes, [])
                }
            }
        }
        ui.Section("Place it") {
            ui.Text(
                "Choose Sign, then press the page where the signature goes.",
                role: .caption,
                secondary: true,
            )
        }
        ui.Section("Placed") {
            if d.signatures.is_empty() {
                ui.Text("No signature is placed yet.", role: .caption, secondary: true)
            }
            for s in d.signatures {
                row(gap: .related, align: .center) {
                    ui.Text(
                        "{s.signer} on page {(d.pages.index_of(s.page) ?? 0) + 1}, {s.date}",
                        role: .caption,
                        fill: 1.0,
                    )
                    ui.Button(
                        "Delete signature",
                        icon: .trash,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                    ) {
                        on press: delete_signature(d, s)
                    }
                }
            }
        }
    }
}

/// The find bar under the window's search: how often what the person searched for stands in the
/// document, and the pages it stands on, each a press away.
view find_bar(d: Document, query: State<Text>, page_at: State<Int>) {
    stack(gap: .tight) {
        row(gap: .related, align: .center) {
            ui.Text(
                "{matches(d, query)} found in {pages_with(d, query)} pages",
                role: .caption,
                secondary: true,
            )
            if unread(d) > 0 {
                ui.Text("Reading {unread(d)} pages", role: .caption, secondary: true)
            }
            ui.Button("Previous", icon: .chevron_left, role: .plain, size: .small) {
                on press: set(page_at, next_hit(d, page_at, query, -1))
            }
            ui.Button("Next", icon: .chevron_right, role: .plain, size: .small) {
                on press: set(page_at, next_hit(d, page_at, query, 1))
            }
        }
        if query.trim() != "" {
            let pages = pages_hit(d, query)
            if not pages.is_empty() {
                row(gap: .tight, align: .center, wrap: true) {
                    for p in pages {
                        ui.Button(
                            "Page {(d.pages.index_of(p) ?? 0) + 1} ({hits_on(p, query)})",
                            role: .plain,
                            size: .small,
                        ) {
                            on press: set(page_at, d.pages.index_of(p) ?? 0)
                        }
                    }
                }
            }
        }
    }
}

/// How often the words looked for stand in the document, page by page.
fn matches(d: Document, query: Text) -> Int {
    d.pages.map(p -> hits_on(p, query)).sum()
}

/// How many of the document's pages say the words looked for.
fn pages_with(d: Document, query: Text) -> Int {
    pages_hit(d, query).len()
}

/// The pages that say the words looked for, in reading order.
fn pages_hit(d: Document, query: Text) -> List<Page> {
    d.pages.filter(p -> hits_on(p, query) > 0)
}

/// The page a step from `at` reaches that says the words looked for, staying where there is
/// none.
fn next_hit(d: Document, at: Int, query: Text, step: Int) -> Int {
    let places = pages_hit(d, query).map(p -> d.pages.index_of(p) ?? 0)
    if places.is_empty() {
        at
    } else if step > 0 {
        let later = places.filter(i -> i > at)
        if later.is_empty() { places.first() ?? at } else { later.first() ?? at }
    } else {
        let earlier = places.filter(i -> i < at)
        if earlier.is_empty() { places.last() ?? at } else { earlier.last() ?? at }
    }
}

/// How many of the document's pages nobody has read yet.
fn unread(d: Document) -> Int {
    d.pages.filter(p -> not p.read).count()
}
