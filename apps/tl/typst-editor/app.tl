app so.tilo.typst-editor "Typst" (
    icon: .text_cursor,
    category: .office,
    tagline: "Typesets Typst documents, the page beside the source",
    keywords: ["typst", "typesetting", "typeset", "document", "paper", "pdf", "editor", "markup", "satz", "dokument", "schreiben", "typst-editor", "latex", "tex", "thesis", "academic", "report", "textsatz", "setzen", "abschlussarbeit", "wissenschaftlich", "latex-alternative", "dokument setzen", "seminararbeit"],
    document: library.documents,
)

op "compile"
op "problems"
op "pages"
op "outline"
op "picture"
op "text"

/// How much a problem the typesetter found matters.
enum Severity {
    error
    warning
}

/// One problem the typesetter reported: what it says, and where in the source it stands, its
/// lines and columns counted from 1 (0 where the compiler states none).
type Problem (title: message) {
    severity: Severity = .error
    message: Text
    line: Int = 0
    column: Int = 0
    end_line: Int = 0
    end_column: Int = 0
    hints: List<Text>

    search {
        hide line
        hide column
        hide end_line
        hide end_column
        hide hints
    }
}

/// One page of the typeset document: how big it is, an identity for what it draws, and the
/// thumbnail every window's rail shows it by.
type Page (untitled: "Page") {
    /// Its width and height as the document lays it out, in points.
    width: Float
    height: Float
    /// What it draws, as the typesetter names it: a window draws its picture from the source, and
    /// a page drawn again after a typeset that leaves it as it was draws the same picture.
    look: Text
    /// The address of its thumbnail; empty until it is drawn.
    thumb: Text = ""
    /// The width its thumbnail was drawn at, in pixels; 0 until it is drawn.
    thumb_width: Int = 0

    search {
        hide width
        hide height
        hide look
        hide thumb
        hide thumb_width
    }
}

/// One heading of the document, read from its source's syntax: its line, counted from 1, how deep
/// it stands, and its words.
type Heading (title: title) {
    title: Text
    line: Int
    level: Int
}

/// A Typst document: its source, the file it is saved as, what the typesetter said of it, and the
/// pages it lays out. The source is the document's own text, so two people typing in it splice
/// each other's words rather than replacing it.
type Document (title: name, untitled: "Untitled.typ") {
    /// What the document is called.
    name: Text
    /// Its source: the Typst text, merged character by character.
    source: Text
    /// The source the last typeset read; one whose source moved past this is typeset again.
    typeset: Text = ""
    /// The source the pages the window shows were typeset from: a window draws a page's picture
    /// from it, so a page whose source stopped typesetting keeps the picture of what it drew.
    drawable: Text = ""
    /// Whether the last typeset found a document (false while it does not typeset).
    typesets: Bool = false
    /// How long the last typeset took, in milliseconds.
    took_ms: Int = 0
    /// Why it does not typeset, in the typesetter's words; empty while it does.
    trouble: Text = ""
    /// The source that was last written to a file the person chose.
    written: Text = ""
    /// What the typesetter found, blocking problems first.
    problems: Collection<Problem>
    /// What the document lays out, in its order.
    pages: Collection<Page>
    /// Its headings, read from the source's syntax.
    headings: Collection<Heading>
    /// The address of the PDF the last typeset wrote, and what it is called; empty until one did.
    pdf: Text = ""
    pdf_name: Text = ""
    /// What the window shows: `split` (the source beside the page), `editor`, `preview`,
    /// `problems` or `outline`.
    showing: Text = "split"
    /// Where the editor goes to, written `line:column:count`, counted from 1; empty for nowhere.
    reveal: Text = ""
    /// How many places were gone to: each ask counts, so the same place shows again.
    reveals: Int merge counter
    /// The page the person reads, so they come back to it.
    reading_page: Option<Page>
    /// Whether the pages shown are the last that typeset, while the source no longer does.
    stale: Bool = false

    search {
        // The source is what search finds the document's lines in. These two are copies of it
        // (what the last typeset read, what was written to a file), so indexing them would list
        // every line twice.
        conceal typeset
        conceal written
        sort name a_z
    }
}

/// The workspace's Typst documents.
type Library {
    documents: Collection<Document>
}

root library: Library

default view library for Library

default view editor for Document

row view document_row for Document

/// A Typst file opens in the editor: Files, the person's own file system and the system's search
/// hand it over as the file it is, and it opens on the document those words are.
primary action open_typ(lib: Library, file: File) -> Document uses files (
    icon: .file_plus,
    label: "Open a Typst document",
    opens: [.typ, "text/plain"],
    did: "opened a Typst document",
) {
    let words = match file.text() {
        .ok(text) => text,
        .err(why) => {
            return lib.documents.insert(Document(name: file.name, source: "", trouble: why))
        }
    }
    let made = lib.documents.insert(Document(name: named(file.name), source: words, written: words))
    typeset(made)
    made
}

/// A new, empty document.
action new_document(lib: Library, name: Text = "Untitled.typ", source: Text = "") -> Document (
    icon: .file_plus,
    label: "New Typst document",
    key: "Ctrl+N",
    did: "made a Typst document",
) {
    let made = lib.documents.insert(
        Document(
            name: named(name),
            source: source,
            written: if source == "" { "" } else { source },
        ),
    )
    typeset(made)
    made
}

/// A document leaves the workspace.
destructive action close_document(lib: Library, d: Document) (
    icon: .trash,
    label: "Close the document",
    did: "closed a document",
) {
    lib.documents.remove(d)
}

/// What a document is called.
fn named(name: Text) -> Text {
    let trimmed = name.trim()
    if trimmed == "" {
        "Untitled.typ"
    } else if trimmed.lower().ends_with(".typ") { trimmed } else { "{trimmed}.typ" }
}

/// The library: the workspace's documents, and opening one.
view library(lib: Library) {
    std.page(lib) {
        header: {
            library_head(lib)
        }
        if lib.documents.is_empty() {
            ui.EmptyState(
                "No Typst documents yet",
                message: "Open one from this device, or start a new one.",
                icon: .code,
                action: "New document",
            ) {
                on act: new_document(lib)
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

/// One document in a list: what it is called, how many pages it has, and what the typesetter said.
view document_row(d: Document) {
    ui.ListRow(
        title: d.name,
        secondary: if d.trouble != "" {
            d.trouble
        } else if d.pages.is_empty() and d.source != d.typeset {
            "Not typeset yet"
        } else { pages_said(d) },
        mark: if d.trouble == "" { .code } else { .triangle_alert },
        tone: if d.trouble == "" { .neutral } else { .warning },
    )
}

/// How many pages a document has, in words.
fn pages_said(d: Document) -> Text {
    if d.pages.len() == 1 { "1 page" } else { "{d.pages.len()} pages" }
}

/// The problems the typesetter found that stop the document, if any.
fn problems_said(d: Document) -> Text {
    let errors = d.problems.filter(p -> p.severity == .error).count()
    if errors == 1 { "1 problem" } else { "{errors} problems" }
}

/// The library's own controls: opening a document, and starting one.
view library_head(lib: Library) {
    ui.Toolbar {
        ui.ToolbarButton("Open", icon: .folder_open) {
            on press: file.choose(open_typ(lib), accept: [".typ", "text/plain"])
        }
        ui.ToolbarButton("New document", icon: .file_plus) {
            on press: new_document(lib)
        }
    }
}

/// The editor: the source, the page it typesets to, and what the typesetter found.
view editor(d: Document) {
    let lib = root Library
    ui.NavShell(content_kind: .document, title: d.name) {
        actions: {
            ui.SearchButton(item: d, label: d.name)
            ui.Button("Open", icon: .folder_open, icon_only: true, role: .plain) {
                on press: file.choose(open_typ(lib), accept: [".typ", "text/plain"])
            }
            ui.Button("Save", icon: .save, icon_only: true, role: .plain) {
                on press: file.save(save_file(d), name: d.name)
            }
            ui.Button("Export PDF", icon: .download, icon_only: true, role: .plain) {
                on press: file.save(export_pdf(d), name: pdf_name(d))
            }
            ui.Button("Typeset", icon: .play, role: .primary) {
                on press: typeset(d)
            }
            ui.Button(
                "Problems",
                icon: .triangle_alert,
                icon_only: true,
                role: .plain,
                toggled: d.showing == "problems",
            ) {
                on press: problems(d)
            }
            ui.Button(
                "Outline",
                icon: .list_tree,
                icon_only: true,
                role: .plain,
                toggled: d.showing == "outline",
            ) {
                on press: outline(d)
            }
            ui.Button(
                "The source beside the page",
                icon: .columns_2,
                icon_only: true,
                role: .plain,
                toggled: d.showing == "split",
            ) {
                on press: side_by_side(d)
            }
            ui.Button(
                "The source",
                icon: .file_code,
                icon_only: true,
                role: .plain,
                toggled: d.showing == "editor",
            ) {
                on press: editor_view(d)
            }
            ui.Button(
                "The page",
                icon: .file,
                icon_only: true,
                role: .plain,
                toggled: d.showing == "preview",
            ) {
                on press: preview_view(d)
            }
        }
        content: {
            stack(gap: .none, fill) {
                if d.trouble != "" {
                    ui.Banner(
                        if d.stale {
                            "The page shown is from before this change"
                        } else { "This document does not typeset" },
                        message: d.trouble,
                        kind: .error,
                    )
                }
                if d.showing == "editor" {
                    source_pane(d)
                } else if d.showing == "preview" {
                    preview_pane(d)
                } else if d.showing == "problems" {
                    problems_panel(d)
                } else if d.showing == "outline" {
                    outline_panel(d)
                } else if space.width_class != .wide {
                    source_pane(d)
                } else {
                    split(side: .trailing, collapse: .stack, fill: 1.0) {
                        primary(min: 22rem) {
                            source_pane(d)
                        }
                        secondary(min: 20rem) {
                            preview_pane(d)
                        }
                    }
                }
            }
        }
    }
}

/// The window's own controls: the file, the typeset, the view and the panels.
view editor_head(d: Document, lib: Library) {
    ui.Button("Open", icon: .folder_open, icon_only: true, role: .plain) {
        on press: file.choose(open_typ(lib), accept: [".typ", "text/plain"])
    }
    ui.Button("Save", icon: .save, icon_only: true, role: .plain) {
        on press: file.save(save_file(d), name: d.name)
    }
    ui.Button("Export PDF", icon: .download, icon_only: true, role: .plain) {
        on press: file.save(export_pdf(d), name: pdf_name(d))
    }
    ui.Button("Typeset", icon: .play, role: .primary) {
        on press: typeset(d)
    }
    ui.Button(
        "Problems",
        icon: .triangle_alert,
        icon_only: true,
        role: .plain,
        toggled: d.showing == "problems",
    ) {
        on press: problems(d)
    }
    ui.Button(
        "Outline",
        icon: .list_tree,
        icon_only: true,
        role: .plain,
        toggled: d.showing == "outline",
    ) {
        on press: outline(d)
    }
    ui.Button(
        "The source beside the page",
        icon: .columns_2,
        icon_only: true,
        role: .plain,
        toggled: d.showing == "split",
    ) {
        on press: side_by_side(d)
    }
    ui.Button(
        "The source",
        icon: .file_code,
        icon_only: true,
        role: .plain,
        toggled: d.showing == "editor",
    ) {
        on press: editor_view(d)
    }
    ui.Button(
        "The page",
        icon: .file,
        icon_only: true,
        role: .plain,
        toggled: d.showing == "preview",
    ) {
        on press: preview_view(d)
    }
}

/// The page column's own gutter, in pixels, on each side of a page: the rhythm's group gutter,
/// which the column keeps as its padding.
fn page_gutter() -> Float {
    24.0
}

/// The gap the page column keeps before the thumbnails' rail, in pixels: the row's related gap.
fn rail_gap() -> Float {
    8.0
}

/// The bar the page column scrolls by, in pixels: the gutter the theme keeps for a scroll.
fn page_scroll() -> Float {
    16.0
}

/// The room the page rail takes beside the pages, in pixels: the thumbnails' 9 rem and the gap
/// the row keeps before the column.
fn rail_room(rem: Float) -> Float {
    9.0 * rem + rail_gap()
}

/// What a window drew for one page: the picture's address, the look it shows, and the width it
/// was drawn at. An entry stands empty until that page is drawn in this window.
type DrawnPage {
    picture: Text
    look: Text
    width: Int
}

/// The page's entry in `drawn`, or an empty one where the window drew nothing yet.
fn drawn_at(drawn: List<DrawnPage>, at: Int) -> DrawnPage {
    drawn.at(at) ?? DrawnPage(picture: "", look: "", width: 0)
}

/// Whether the page at `at` has its picture drawn here, from the look it has now, at `wanted`.
fn drawn_here(drawn: List<DrawnPage>, looks: List<Text>, at: Int, wanted: Int) -> Bool {
    let held = drawn_at(drawn, at)
    held.look == (looks.at(at) ?? "") and held.width == wanted
}

/// `drawn` with `page` at `at`, padded with empty entries up to it, so a window opened at page
/// 300 writes that page's entry at 300, never at 0.
fn with_drawn(drawn: List<DrawnPage>, at: Int, page: DrawnPage) -> List<DrawnPage> {
    let out: List<DrawnPage> = []
    let index = 0
    for held in drawn {
        out = out + [if index == at { page } else { held }]
        index = index + 1
    }
    for _fill in drawn.len()..at {
        out = out + [DrawnPage(picture: "", look: "", width: 0)]
    }
    if at >= drawn.len() {
        out = out + [page]
    }
    out
}

/// The address of the picture the page at `at` shows: the window's, kept while the page is
/// typeset again until its new picture arrives, so the page a person types into never blanks.
/// Only a page this window has never drawn shows its placeholder.
fn picture_of_page(drawn: List<DrawnPage>, at: Int) -> Text {
    drawn_at(drawn, at).picture
}

/// The page whose picture this window still owes, starting with the page the person reads and
/// going forward to the last, then back to the first; -1 when every page has the picture it
/// should show.
fn picture_owed(
    drawn: List<DrawnPage>,
    looks: List<Text>,
    standing: Int,
    pages: List<Page>,
    page_at: Int,
) -> Int {
    let count = looks.len()
    // Ahead and behind the page the person last turned to, alternately, stopping at the ends: the
    // page they read and its neighbours are drawn before pages far from it, and a reader on page
    // 300 of 500 gets 300, 301, 299, 302 … before page 1.
    for step in 0..count {
        let ahead = page_at + step
        if ahead < count {
            let wanted = drawn_width(standing, pages.at(ahead))
            if not drawn_here(drawn, looks, ahead, wanted) {
                return ahead
            }
        }
        if step > 0 {
            let behind = page_at - step
            if behind >= 0 {
                let wanted = drawn_width(standing, pages.at(behind))
                if not drawn_here(drawn, looks, behind, wanted) {
                    return behind
                }
            }
        }
    }
    -1
}

/// The longest side a picture is decoded at: the window's picture store keeps no picture past
/// this on either side, so a page drawn wider than its shape allows is decoded smaller and then
/// stretched. An A4 page decoded here holds about 45 MiB of pixels.
fn draw_cap() -> Int {
    4096
}

/// The width a page of this shape is drawn at, in pixels: the width it stands at, or as wide as
/// its longer side may be decoded at `draw_cap`, whichever is narrower, so the engine never draws
/// pixels the window throws away.
fn drawn_width(standing: Int, page: Option<Page>) -> Int {
    if let held = page {
        let widest = (draw_cap().to_float() * (held.width / held.height).min(1.0)).floor()
        standing.min(widest)
    } else { standing }
}

/// The widest a page may stand at in this window: the width the narrowest page's shape is
/// decoded at, or the window's own column when that is wider. A zoom steps within it, so it
/// never narrows a page, and stops where every page is drawn at the bound the window decodes.
/// One very tall page therefore caps the zoom for every page, which costs a wide page sharpness
/// it would otherwise have but never stretches the tall one.
fn draw_ceiling(fit: Int, pages: List<Page>) -> Int {
    let lowest = -1
    for page in pages {
        let widest = (draw_cap().to_float() * (page.width / page.height).min(1.0)).floor()
        if lowest < 0 or widest < lowest {
            lowest = widest
        }
    }
    if lowest < 0 or fit > lowest { fit } else { lowest }
}

/// The zoom a width stands for, in words: the share of a page's own width it is drawn at.
fn zoom_of(width: Int) -> Text {
    let percent = (width.to_float() * 100.0 / 794.0).round()
    "{percent}%"
}

/// The source pane: the editor, and under it what the typesetter said.
view source_pane(d: Document) {
    ui.Docked(fill: 1.0) {
        content: {
            ui.CodeEditor(
                bind: d.source,
                language: .typst,
                min_lines: 6,
                placeholder: "Write a Typst document",
                reveal: if d.reveal == "" { .none } else { .some(d.reveal) },
            )
        }
        foot: {
            status_line(d)
        }
    }
}

/// What the editor says of the document: its pages, what the typesetter found and how long it took.
view status_line(d: Document) {
    row(gap: .related, align: .center, wrap: true) {
        ui.Text(pages_said(d), role: .caption, secondary: true)
        if d.problems.filter(p -> p.severity == .error).count() > 0 {
            ui.Text(problems_said(d), role: .caption, secondary: true)
        }
        if d.took_ms > 0 {
            ui.Text("typeset in {d.took_ms} ms", role: .caption, secondary: true)
        }
        ui.Text("{d.source.split("\n").len()} lines", role: .caption, secondary: true)
        spacer
        if d.pdf != "" {
            ui.Text("PDF ready", role: .caption, secondary: true)
        }
    }
}

/// The page column: the typeset pages down the window, each drawn as the typesetter made it, with
/// the words a person selects over it. The pages drawn first are those around the page the person
/// last turned to; until the toolkit reports the row in view, that is what "in view" means here.
view preview_pane(d: Document) {
    state page_at: Int = at_page(d)
    state from: Option<List<Float>> = .none
    state to: Option<List<Float>> = .none
    state rail: Bool = false
    // How this window shows its pages: fitted to its own column from the moment it opens, or at
    // the zoom the person chose. Both are the window's and kept nowhere else, like a browser's
    // zoom: another window on the same document, and the person's phone, fit their own column
    // instead of reading a width someone chose on another screen.
    state fitted: Bool = true kept
    state zoom: Int = 900 kept
    // What this window drew, one entry for each page: the picture's address, the look it shows
    // and the width it was drawn at. It is the window's, so one reader's zoom draws nothing for
    // anyone else, and each entry is kept until its page is typeset differently or the window
    // stands wider.
    state drawn: List<DrawnPage> = [] kept
    // Whether a picture this window asked for came back none: said in this window's foot, so a
    // moment's failure draws no banner over the document for every reader.
    state draw_trouble: Bool = false kept
    // The width a fitted page stands at in this pane, in pixels: the pane less the page column's
    // gutters, the bar the column scrolls by and, when it stands open, the thumbnails' rail
    // beside it. A zoom steps from it, so stepping out of a fit always narrows the page.
    // These are the theme's own numbers (its rhythm and its scroll's bar), which the language
    // cannot read: a fill-width part that keeps its aspect, or a token the view could ask for,
    // would say the column's width from the layout instead.
    let fitted_width = (space.width * space.rem - 2.0 * page_gutter() - page_scroll() - if rail { rail_room(space.rem) } else { 0.0 })
        .round()
    let pages: List<Page> = d.pages.map(p -> p)
    let limit = draw_ceiling(fitted_width, pages)
    // The width the page stands at in this window: the column's room while fitted, else the zoom,
    // never past the bound the window decodes a page at.
    let standing = if fitted { fitted_width } else { zoom.min(limit) }
    let looks = d.pages.map(p -> p.look)
    // A page's picture is the window's, drawn at the width the window stands at: a zoom draws it
    // sharp, and the column's own width is what a fit draws at. A page keeps its picture until
    // that page is typeset differently or the window stands at another width, and the sharp one
    // replaces the old only once it is drawn, so a page never flashes blank. The ask runs one
    // page a tick, from the page the person reads outward, and stands only while a page is owed.
    let owed = picture_owed(drawn, looks, standing, pages, page_at)
    if owed >= 0 {
        ui.Timer(after: 0.05, restart: "{owed}:{standing}:{page_at}:{looks.len()}:{drawn.len()}") {
            on tick: {
                // No pixels the window would throw away: the width is the page's own shape's
                // bound, not the box it stands in.
                let width = drawn_width(standing, d.pages.at(owed))
                let url = draw_for_window(d, owed + 1, width)
                let entry = DrawnPage(picture: url, look: looks.at(owed) ?? "", width: width)
                set(drawn, with_drawn(drawn, owed, entry)).then(set(draw_trouble, url == ""))
            }
        }
    }
    ui.Docked(fill: 1.0) {
        content: {
            if d.pages.is_empty() {
                ui.EmptyState(
                    if d.source != d.typeset {
                        // A typeset pending is the source that moved past the last one; a document
                        // typeset to no pages says so instead of claiming it is still typesetting.
                        "Typesetting the document"
                    } else { "This document lays out no pages" },
                    icon: .file,
                    inline: true,
                )
            } else {
                // The page column keeps the page's own content gutter, and scrolls down its pages
                // and sideways to a page wider than it, under the foot: the room a page reads is
                // the column's inside the gutter.
                ui.Scroll(both: true, fill_height: true) {
                    row(gap: .related, align: .start) {
                        if rail {
                            page_rail(d, page_at)
                        }
                        stack(gap: .section, fill: 1.0, padding: .group) {
                            for p in d.pages {
                                let at = d.pages.index_of(p) ?? 0
                                page_sheet(
                                    d,
                                    p,
                                    page_at,
                                    from,
                                    to,
                                    standing,
                                    picture_of_page(drawn, at),
                                )
                            }
                        }
                    }
                }
            }
        }
        foot: {
            stack(gap: .tight) {
                if d.source != d.typeset {
                    ui.Text("Typesetting", role: .caption, secondary: true)
                }
                if draw_trouble {
                    ui.Text("A page could not be drawn", role: .caption, secondary: true)
                }
                if owed >= 0 {
                    ui.Text("Drawing the pages", role: .caption, secondary: true)
                }
                if to != .none {
                    selection_bar(d, page_at, from, to)
                }
                row(gap: .related, align: .center) {
                    ui.Text(
                        if d.pages.is_empty() {
                            ""
                        } else { "Page {page_at + 1} of {d.pages.len()}" },
                        role: .caption,
                        secondary: true,
                    )
                    spacer
                    if fitted {
                        ui.Text("Fit width", role: .caption, secondary: true)
                    } else {
                        ui.Text(zoom_of(standing), role: .caption, secondary: true)
                    }
                    ui.Button(
                        "Zoom out",
                        icon: .zoom_out,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                        key: "Ctrl+-",
                    ) {
                        on press: set(fitted, false)
                            .then(
                                set(zoom, (standing - 120).max(240.min(standing))),
                            )
                    }
                    ui.Button(
                        "Zoom in",
                        icon: .zoom_in,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                        key: "Ctrl+=",
                    ) {
                        on press: set(fitted, false).then(set(zoom, (standing + 120).min(limit)))
                    }
                    ui.Button(
                        "Fit width",
                        icon: .expand,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                    ) {
                        on press: set(fitted, true)
                    }
                    ui.Button(
                        "The pages' thumbnails",
                        icon: .panel_left,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                        toggled: rail,
                    ) {
                        on press: set(rail, not rail)
                    }
                }
            }
        }
    }
}

/// The page the window opens on: the one the person last read.
fn at_page(d: Document) -> Int {
    if let p = d.reading_page { d.pages.index_of(p) ?? 0 } else { 0 }
}

/// The row the page column shows for the page at `at`: what the list scrolls to when the person
/// turns a page.
fn page_reveal(d: Document, at: Int) -> Option<Text> {
    if let p = d.pages.at(at) { .some(p.id) } else { .none }
}

/// The rail of page thumbnails beside the pages: choosing one turns to it.
view page_rail(d: Document, page_at: State<Int>) {
    stack(gap: .related, max: 9rem) {
        ui.Text("Pages", role: .caption, secondary: true)
        ui.VirtualList(fill, reveal: page_reveal(d, page_at)) {
            on select(p: Page): set(page_at, d.pages.index_of(p) ?? 0).then(turn_to(d, p))
            for p in d.pages {
                ui.ListItem(item: p) {
                    page_thumb(d, p, page_at)
                }
            }
        }
    }
}

/// One page's thumbnail, with the page it is.
view page_thumb(d: Document, p: Page, page_at: State<Int>) {
    let index = (d.pages.index_of(p) ?? 0) + 1
    stack(gap: .tight) {
        if p.thumb == "" {
            ui.Skeleton(.media, aspect: .portrait)
        } else {
            ui.Image(
                p.thumb,
                alt: "Page {index}",
                aspect: p.width / p.height,
                fit: .contain,
                max: 132dp,
            )
        }
        ui.Text("{index}", role: .caption, secondary: page_at + 1 != index, numeric: true)
    }
}

/// One page, drawn as the typesetter made it, with the selection a person drags over it.
view page_sheet(
    d: Document,
    p: Page,
    page_at: State<Int>,
    from: State<Option<List<Float>>>,
    to: State<Option<List<Float>>>,
    width: Int,
    picture: Text,
) {
    // A page stands at one width: its column's room while fitted, else the zoom the person chose.
    // Its marks take that width and the page's own shape, so the column scrolls the whole page
    // under the foot, and it scrolls sideways to a page wider than it.
    let standing = width.to_float() * 1dp
    stack(gap: .related, min: standing, max: standing) {
        page_marks(d, p, page_at, from, to, width, picture)
    }
}

/// One page, drawn as the typesetter made it, at the shape it laid the page out at, with the
/// selection a person drags over it: its picture and its words take one box, `width` across at
/// that shape.
view page_marks(
    d: Document,
    p: Page,
    page_at: State<Int>,
    from: State<Option<List<Float>>>,
    to: State<Option<List<Float>>>,
    width: Int,
    picture: Text,
) {
    let index = (d.pages.index_of(p) ?? 0) + 1
    let across = width.to_float() * 1dp
    // The marks take the width the page stands at and the height its shape gives, so a page is as
    // tall as it is drawn and the column is as long as its pages.
    let tall = width.to_float() * (p.height / p.width)
    if picture == "" {
        ui.Skeleton(.media, height: tall, max: across)
    } else {
        layers {
            ui.Image(
                picture,
                alt: "Page {index} of {d.pages.len()}",
                aspect: p.width / p.height,
                fit: .contain,
                max: across,
            )
            ui.Drawing(
                selection_shapes(from, to),
                meaning: .decoration,
                label: "Page {index}, its words",
                width: width.to_float(),
                height: tall,
            ) {
                on press_at(at: List<Float>): set(from, .some(at))
                    .then(set(to, .none))
                    .then(set(page_at, d.pages.index_of(p) ?? 0))
                on drag_at(at: List<Float>): set(to, .some(at))
            }
        }
    }
    ui.Text("Page {index} of {d.pages.len()}", role: .caption, secondary: true)
}

/// The box a person drags over a page, while they drag it: a share of the page's own box.
fn selection_shapes(start: Option<List<Float>>, end: Option<List<Float>>) -> List<ui.Shape> {
    if let from = start {
        if let to = end {
            let x = (from.at(0) ?? 0.0).min(to.at(0) ?? 0.0)
            let y = (from.at(1) ?? 0.0).min(to.at(1) ?? 0.0)
            let w = (from.at(0) ?? 0.0).max(to.at(0) ?? 0.0) - x
            let h = (from.at(1) ?? 0.0).max(to.at(1) ?? 0.0) - y
            [ui.Shape.area(x: x, y: y, w: w, h: h, round: 0.0, colour: "#60a5fa55")]
        } else { [] }
    } else { [] }
}

/// What can be done with what a person selected: copy its words, or put the selection away.
view selection_bar(
    d: Document,
    page_at: State<Int>,
    from: State<Option<List<Float>>>,
    to: State<Option<List<Float>>>,
) {
    row(gap: .related, align: .center) {
        ui.Text("Words selected", role: .caption)
        ui.Button("Copy", icon: .copy, role: .secondary, size: .small) {
            on press: copy_selection(d, page_at, from, to)
        }
        ui.Button("Copy the page", icon: .file, role: .plain, size: .small) {
            on press: copy_page(d, page_at)
        }
        ui.Button("Clear", icon: .x, role: .plain, size: .small) {
            on press: set(from, .none).then(set(to, .none))
        }
    }
}

/// The problems the typesetter found, each one a place the editor goes to.
view problems_panel(d: Document) {
    if d.problems.is_empty() {
        ui.EmptyState(
            if d.source != d.typeset { "Typesetting the document" } else { "No problems" },
            message: if d.typesets { "The document typesets cleanly." } else { "" },
            icon: .check,
        )
    } else {
        ui.VirtualList {
            for p in d.problems {
                ui.ListItem(item: p) {
                    ui.ListRow(
                        title: p.message,
                        secondary: if p.line > 0 { "Line {p.line}:{p.column}" } else { "" },
                        note: match p.hints.first() {
                            .some(hint) => hint,
                            .none => "",
                        },
                        mark: if p.severity == .error { .triangle_alert } else { .circle_alert },
                        tone: if p.severity == .error { .danger } else { .warning },
                    ) {
                        on activate: go_to_problem(d, p)
                    }
                }
            }
        }
    }
}

/// The document's headings, each one a line the editor goes to.
view outline_panel(d: Document) {
    if d.headings.is_empty() {
        ui.EmptyState("No headings", message: "A heading starts with `=`.", icon: .list_tree)
    } else {
        ui.VirtualList {
            for h in d.headings {
                ui.ListItem(item: h) {
                    ui.ListRow(
                        title: h.title,
                        note: "Line {h.line}",
                        mark: .heading_1,
                        prefix: if h.level > 1 { "  " } else { "" },
                        dense: true,
                    ) {
                        on activate: go_to_heading(d, h)
                    }
                }
            }
        }
    }
}

/// The ask a typeset makes.
// ---------------------------------------------------------------- typesetting
type CompileAsk {
    source: Text
}

/// The ask one page's picture makes.
type PageAsk {
    source: Text
    page: Int
    width: Int
}

/// The ask a page's words make.
type TextAsk {
    source: Text
    page: Int
}

/// The ask the outline makes.
type OutlineAsk {
    source: Text
}

/// What the typesetter answered one page with.
type PageRow {
    width: Float
    height: Float
    look: Text
}

/// What the typesetter answered a problem with.
type ProblemRow {
    kind: Text
    message: Text
    line: Option<Int>
    column: Option<Int>
    end_line: Option<Int>
    end_column: Option<Int>
    hints: List<Text>
}

/// What the typesetter answered a typeset with.
type CompiledRow {
    ok: Bool
    elapsed_ms: Int
    /// The address of the PDF the typeset wrote, and what it is called; none while it wrote none.
    pdf_url: Option<Text>
    pdf_name: Option<Text>
    pdf_size: Option<Int>
    pdf_trouble: Option<Text>
}

/// What the typesetter answered the outline with.
type HeadingRow {
    line: Int
    level: Int
    title: Text
}

/// One placed glyph of a page.
type CellRow {
    text: Text
    x0: Float
    x1: Float
    top: Float
    bottom: Float
    line: Int
}

/// Typesets the document, as the window and the background do.
action typeset(d: Document) (
    icon: .play,
    label: "Typeset the document",
    did: "typeset a document",
) {
    match engine.call("compile", json.encode(CompileAsk(source: d.source))) {
        .ok(text) => match json.decode<CompiledRow>(text) {
            .ok(out) => {
                d.typeset = d.source
                d.typesets = out.ok
                d.took_ms = out.elapsed_ms
                match engine.call("problems", json.encode(CompileAsk(source: d.source))) {
                    .ok(problems) => match json.decode<List<ProblemRow>>(problems) {
                        .ok(rows) => take_problems(d, rows),
                        .err(why) => {
                            d.trouble = why
                        }
                    },
                    .err(why) => {
                        d.trouble = why
                    }
                }
                if let why = out.pdf_trouble {
                    d.trouble = why
                } else if out.ok {
                    d.trouble = ""
                } else if let first = d.problems.first() {
                    d.trouble = first.message
                }
                if out.ok {
                    d.drawable = d.source
                    match engine.call("pages", json.encode(CompileAsk(source: d.source))) {
                        .ok(pages) => match json.decode<List<PageRow>>(pages) {
                            .ok(rows) => take_pages(d, rows),
                            .err(why) => {
                                d.trouble = why
                            }
                        },
                        .err(why) => {
                            d.trouble = why
                        }
                    }
                    d.stale = false
                    if let url = out.pdf_url {
                        d.pdf = url
                        d.pdf_name = out.pdf_name ?? pdf_name_of(d.name)
                    } else {
                        d.pdf = ""
                    }
                } else {
                    d.stale = d.pages.len() > 0
                    d.pdf = ""
                }
                // The outline is read from the source's syntax, not from the pages a compile
                // made: a document that does not typeset still lists its headings.
                read_outline(d)
            }
            .err(why) => {
                d.trouble = why
            }
        },
        .err(why) => {
            d.trouble = "The document could not be typeset: {why}"
        }
    }
}

/// Typesets the document when its source moved past the last typeset.
action typeset_if_stale(d: Document) (label: "Typeset the document when it changes") {
    if d.source != d.typeset { typeset(d) }
}

/// Typesets the document as the source changes: the window beside the source stays live, and the
/// workspace's origin typesets it while no window is open.
trigger typeset_on_change(d: Document) every 1s: typeset_if_stale(d)

/// Lays the problems a typeset reported over the ones the document held, blocking ones first.
action take_problems(d: Document, rows: List<ProblemRow>) {
    let held: List<Problem> = []
    for problem in d.problems {
        held = [held, [problem]].flat_map(x -> x)
    }
    for problem in held {
        d.problems.remove(problem)
    }
    for row in rows {
        d.problems.insert(
            Problem(
                severity: if row.kind == "warning" { .warning } else { .error },
                message: row.message,
                line: row.line ?? 0,
                column: row.column ?? 0,
                end_line: row.end_line ?? 0,
                end_column: row.end_column ?? 0,
                hints: row.hints,
            ),
        )
    }
}

/// Lays the typeset pages over the ones the document held: a page that draws what it drew keeps
/// its thumbnail, and one that draws something else is drawn again.
action take_pages(d: Document, rows: List<PageRow>) {
    let at = 0
    for row in rows {
        if let page = d.pages.at(at) {
            if page.look != row.look {
                page.look = row.look
                page.thumb = ""
                page.thumb_width = 0
            }
            page.width = row.width
            page.height = row.height
        } else {
            d.pages.insert(Page(width: row.width, height: row.height, look: row.look))
        }
        at = at + 1
    }
    // Pages the document no longer lays out leave.
    let held: List<Page> = []
    for page in d.pages {
        held = [held, [page]].flat_map(x -> x)
    }
    for page in held {
        if let place = d.pages.index_of(page) {
            if place >= rows.len() { d.pages.remove(page) }
        }
    }
}

/// Reads the document's headings from its source's syntax.
action read_outline(d: Document) {
    match engine.call("outline", json.encode(OutlineAsk(source: d.source))) {
        .ok(text) => match json.decode<List<HeadingRow>>(text) {
            .ok(rows) => {
                let held: List<Heading> = []
                for heading in d.headings {
                    held = [held, [heading]].flat_map(x -> x)
                }
                for heading in held {
                    d.headings.remove(heading)
                }
                for row in rows {
                    d.headings.insert(Heading(line: row.line, level: row.level, title: row.title))
                }
            }
            .err(why) => {
                d.trouble = "The outline could not be read: {why}"
            }
        },
        .err(why) => {
            d.trouble = "The outline could not be read: {why}"
        }
    }
}

/// Draws the page at `at`, counting from 1, at `width` pixels wide, and answers the address of
/// its picture. The picture belongs to the window that asked: another window draws its own at
/// the width it stands at, so no reader's fit or zoom changes what anyone else sees.
action draw_for_window(d: Document, at: Int, width: Int) -> Text uses image (
    label: "Draw a page for the window",
) {
    match engine.picture(
        "picture",
        json.encode(PageAsk(source: d.drawable, page: at, width: width)),
    ) {
        .ok(file) => file.url,
        .err(why) => "",
    }
}

/// Draws the next page's thumbnail, one a second: the rail fills in page by page without anyone
/// waiting, and every window of the document reads the same thumbnails.
action draw_thumb(d: Document) (label: "Draw the next thumbnail") {
    if let next = d.pages.find(p -> p.thumb == "") {
        let index = (d.pages.index_of(next) ?? 0) + 1
        match engine.picture(
            "picture",
            json.encode(PageAsk(source: d.drawable, page: index, width: 132)),
        ) {
            .ok(file) => {
                next.thumb = file.url
                next.thumb_width = 132
            }
            .err(_) => {}
        }
    }
}

/// Draws the pages' thumbnails as the source changes.
trigger draw_thumbs(d: Document) every 1s: draw_thumb(d)

/// Shows the source beside the page.
// ---------------------------------------------------------------- views and zoom
action side_by_side(d: Document) (icon: .columns_2, label: "Show the source beside the page") {
    d.showing = "split"
}

/// Shows the source alone.
action editor_view(d: Document) (icon: .file_code, label: "Show the source") {
    d.showing = "editor"
}

/// Shows the page alone.
action preview_view(d: Document) (icon: .file, label: "Show the page") {
    d.showing = "preview"
}

/// Shows what the typesetter found, or goes back to the page.
action problems(d: Document) (icon: .triangle_alert, label: "Problems") {
    if d.showing == "problems" {
        d.showing = "split"
    } else {
        d.showing = "problems"
    }
}

/// Shows the document's headings, or goes back to the page.
action outline(d: Document) (icon: .list_tree, label: "Outline") {
    if d.showing == "outline" {
        d.showing = "split"
    } else {
        d.showing = "outline"
    }
}

/// Turns to a page, so the person comes back to it.
action turn_to(d: Document, page: Page) (label: "Turn to a page") {
    d.reading_page = .some(page)
}

/// Goes to the place a problem names.
action go_to_problem(d: Document, problem: Problem) (
    icon: .locate_fixed,
    label: "Go to the problem",
) {
    if problem.line > 0 { go_to(d, problem.line, problem.column) }
}

/// Goes to the line a heading stands on.
action go_to_heading(d: Document, heading: Heading) (
    icon: .locate_fixed,
    label: "Go to the heading",
) {
    go_to(d, heading.line, 1)
}

/// Puts the caret at `line`:`column` and shows it, counting each ask so the same place shows again.
action go_to(d: Document, line: Int, column: Int) {
    d.reveals += 1
    d.reveal = "{line}:{column}:{d.reveals}"
    if d.showing == "problems" or d.showing == "outline" {
        d.showing = "split"
    }
}

/// The document as the file it is saved as, marked as written.
// ---------------------------------------------------------------- files
action save_file(d: Document) -> File (
    icon: .save,
    label: "Save the document",
    key: "Ctrl+S",
    did: "saved a document",
) {
    d.written = d.source
    File.of_text(d.name, d.source)
}

/// The PDF the last typeset wrote, as the file a person saves. A source that moved past the last
/// typeset is typeset first, so the file holds what the person reads as they export it.
action export_pdf(d: Document) -> File (icon: .download, label: "Export the PDF", key: "Ctrl+E") {
    if d.source != d.typeset { typeset(d) }
    if d.pdf != "" {
        File.at(pdf_name(d), d.pdf)
    } else {
        File.of_text(
            "The document has no PDF yet.txt",
            if d.trouble == "" {
                "Typeset the document before exporting it."
            } else { d.trouble },
        )
    }
}

/// What the document's PDF is called.
fn pdf_name(d: Document) -> Text {
    pdf_name_of(d.name)
}

/// The PDF's name for a document called `name`.
fn pdf_name_of(name: Text) -> Text {
    if name.lower().ends_with(".typ") {
        "{name.slice(0, name.len() - 4)}.pdf"
    } else if name == "" { "document.pdf" } else { "{name}.pdf" }
}

/// Copies the words a person selected on a page.
action copy_selection(
    d: Document,
    page_at: Int,
    from: Option<List<Float>>,
    to: Option<List<Float>>,
) uses clipboard (icon: .copy, label: "Copy the selected words") {
    if let start = from {
        if let end = to {
            clipboard.copy(selection_text(d, page_at, start, end))
        }
    }
}

/// Copies all of a page's words.
action copy_page(d: Document, page_at: Int) uses clipboard (
    icon: .file,
    label: "Copy the page's words",
) {
    if let page = d.pages.at(page_at) {
        let index = page_at + 1
        clipboard.copy(page_text(d, page_at))
    }
}

/// All of a page's words, as the typesetter read them.
action page_text(d: Document, page_at: Int) -> Text {
    words_of_cells(page_words(d, page_at))
}

/// The words of a page inside the box from `start` to `end`.
action selection_text(d: Document, page_at: Int, start: List<Float>, end: List<Float>) -> Text {
    if let page = d.pages.at(page_at) {
        words_within(page, page_words(d, page_at), start, end)
    } else { "" }
}

/// The placed glyphs of one page, as the typesetter read them.
action page_words(d: Document, page_at: Int) -> List<CellRow> {
    let index = page_at + 1
    match engine.call("text", json.encode(TextAsk(source: d.source, page: index))) {
        .ok(text) => match json.decode<List<CellRow>>(text) {
            .ok(cells) => cells,
            .err(why) => {
                d.trouble = why
                []
            }
        },
        .err(why) => {
            d.trouble = why
            []
        }
    }
}

/// All of a page's words, a space between its lines.
fn words_of_cells(cells: List<CellRow>) -> Text {
    let said = ""
    let line = -1
    for cell in cells {
        if cell.line != line {
            said = "{said} "
            line = cell.line
        }
        said = "{said}{cell.text}"
    }
    said.trim()
}

/// The words of a page inside the box from `start` to `end`, each a share of the page's box.
fn words_within(page: Page, cells: List<CellRow>, start: List<Float>, end: List<Float>) -> Text {
    let x1 = (start.at(0) ?? 0.0).min(end.at(0) ?? 0.0)
    let y1 = (start.at(1) ?? 0.0).min(end.at(1) ?? 0.0)
    let x2 = (start.at(0) ?? 0.0).max(end.at(0) ?? 0.0)
    let y2 = (start.at(1) ?? 0.0).max(end.at(1) ?? 0.0)
    let inside: List<CellRow> = []
    for cell in cells {
        let middle_x = (cell.x0 + cell.x1) / 2.0 / page.width
        let middle_y = (cell.top + cell.bottom) / 2.0 / page.height
        if middle_x >= x1 and middle_x <= x2 and middle_y >= y1 and middle_y <= y2 {
            inside = [inside, [cell]].flat_map(x -> x)
        }
    }
    words_of_cells(inside)
}
