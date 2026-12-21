app so.tilo.word-processor "Writer" (
    icon: .file_text,
    category: .office,
    tagline: "Formatted documents you write alone or together",
    keywords: ["word", "docs", "document", "documents", "writer", "microsoft word", "docx", "odt", "rtf", "libreoffice writer", "wordpad", "textverarbeitung", "dokument", "schreiben", "brief", "lebenslauf", "bericht"],
    document: document,
)

use so.tilo.lang.discussion as discussion
use tilo.workspace as workspace

/// One comment a file brought with it when it was opened: who wrote it, when, what they said,
/// and the paragraph of the page it is about.
type BroughtComment {
    author: Text
    date: Text
    text: Text
    block: Text
}

/// One comment the page made, as a file writes comments: the id the mark that anchors it holds,
/// who wrote it, when, what they said and the answers under it. A saved file carries each one
/// where the page marked its words, so another writer opens the thread as a comment.
type ThreadStamp {
    thread_id: Text
    author: Text
    date: Option<Time>
    text: Text
    replies: List<AnswerStamp>
}

/// One answer under a comment the page made, as a file writes it.
type AnswerStamp {
    author: Text
    date: Option<Time>
    text: Text
}

/// A live file projection of a document into the workspace's files (e.g. `.docx` or `.odt`).
/// Tracks the last synced file content hash (`last_file_url`) and document snapshot
/// (`last_body_snapshot`) so edits in either direction sync cleanly without infinite loops and
/// detect two-sided conflicts.
type Projection (title: path) {
    /// Workspace file path, e.g. `Reports/Q3 report.docx` or `Reports/Q3 report.odt`.
    path: Text = ""
    /// Lowercase file extension (`docx`, `odt`, `rtf`, `html`, `md`, `txt`, `pdf`).
    format: Text = "docx"
    /// Whether changes automatically sync between the document and `path` while open.
    auto_sync: Bool = true
    /// Content-addressed URL (`tilo-blob://<hash>`) of the file bytes at the last sync.
    last_file_url: Text = ""
    /// Markdown snapshot of `d.body` at the last sync, used to detect local edits.
    last_body_snapshot: Text = ""
    /// Sync state: `"synced"`, `"pulled"`, `"conflict"`, or `"error"`.
    state: Text = "synced"
    /// Human-readable status or error detail.
    detail: Text = ""
}

/// A document: what a person writes, together with anyone else at it. Its words are its body —
/// the paragraphs, headings, lists, quotes, code and tables the shared editor edits — and who
/// wrote what, when, comes from the log rather than from a field.
///
/// A document is named by its title; an empty one is "Untitled Document". The app is the one
/// Writer document of a workspace, as a desk holds one sheet being written, and a file opened
/// into it replaces what it held — the move a person makes opening a file in a word processor.
type Document (untitled: "Untitled Document") {
    title: Text
    body: RichText
    /// The page's margins, in points at 100%: where its writing starts and stops. The page band
    /// draws them and sets them.
    margin_top: Float = 96.0
    margin_right: Float = 96.0
    margin_bottom: Float = 96.0
    margin_left: Float = 96.0
    /// The paper the page is set for, as the panel offers it: A4, Letter or Legal.
    paper: Text = "A4"
    /// The words set in every page's top margin, above the writing. Empty leaves the document's
    /// title there, so a page of a document reads whose it is wherever it is printed.
    header: Text = ""
    /// The words set in every page's bottom margin, before its number; empty for the number
    /// alone.
    footer: Text = ""
    /// What the writing was started as: a blank page, a letter, a report, a résumé or meeting
    /// notes. The page's setup panel says it, so a person reads how the document began.
    started: Text = "blank"
    /// Who reacted to the document, by emoji: the person and agent each pill in the window's bar
    /// stands for, and whose own reaction a press on it takes back.
    reactions: Map<Set<Actor>>
    /// Why the last thing asked of it did not happen, such as a file no codec reads;
    /// empty while nothing went wrong. The page shows it over the writing until it is dismissed.
    notice: Text = ""
    /// The address of the picture the person last chose to write in, and how many times they
    /// have chosen one: the page hands both to the editor, which writes the picture in where
    /// they are writing.
    chosen: Text = ""
    chosen_count: Int merge counter = 0
    /// Where the file it was opened from stands on this device, as the chooser answered: what
    /// Save writes the document back to. Empty for a document that came from nowhere yet.
    source: Text = ""
    /// The name of the file it was opened from, extension and all: what Save writes it under.
    source_name: Text = ""
    /// The format its file is written in, its extension without the dot (`docx`, `odt`, `rtf`,
    /// `md`, `txt`): what Save writes it as. Empty until the document is saved somewhere.
    format: Text = ""
    /// The address of the file it was opened from, as the chooser answered: what Save writes the
    /// file into, so the parts the page never shows stay as that file wrote them: its header and
    /// footer, its footnotes, its bookmarks, its page setup and the pictures it carries.
    /// Empty for a page that came from nowhere, or that a save made a file of its own.
    kept: Text = ""
    /// Whether the words are checked as a person types. A document set in a language no
    /// dictionary knows says so for itself.
    spelling: Bool = true
    /// The dictionary the words are checked against, a language tag such as `de-DE`: empty for
    /// the person's own language.
    spell_language: Text = ""
    /// The comments the file it was opened from carried, as the file wrote them: who wrote each,
    /// when, what they said and the words of the page they are about, as JSON. The page lists
    /// them beside the writing, and the marks in the words are what Save writes back into the
    /// file.
    brought: Text = ""
    /// Whether the page is open to view only: the file it was opened from is one this device
    /// could not open for writing, so its words are read and never changed. Opening a file into
    /// it would replace what cannot be saved, so an open is refused while it is.
    view_only: Bool = false
    /// Whether the page records the changes made to its words: what a person writes is kept as an
    /// insertion and what they remove as a deletion, each marked with who made it and when, until
    /// someone accepts or rejects it. A Word or OpenDocument file keeps the answer with the
    /// document, so a file opened with it on goes on recording.
    record_changes: Bool = false
    /// Live bidirectional file projections of this document (e.g. `.docx`, `.odt`) in workspace
    /// files: edits in Writer project outward, and external edits in Word/LibreOffice import back
    /// through CRDT reconciliation.
    projections: Collection<Projection>
}

root document: Document

default view writer for Document

/// A recovered text preview has no writable format. A regular read-only
/// file keeps its format and can still be saved as an editable copy.
fn is_preview(d: Document) -> Bool {
    d.view_only and d.format == ""
}

/// Whether the page records the changes made to its words: each word written kept as an
/// insertion and each word removed kept, struck through, as a deletion, marked with who made the
/// change and when, until someone accepts or rejects it. The answer is the document's, so every
/// view of it records or none does, and a file keeps it with the document.
action set_recording(d: Document, on: Bool) (label: "Record changes") {
    require not is_preview(d) "This document is open to view only"
    d.record_changes = on
}

/// Accepts the recorded change `change`, or every change when it names none: the words it wrote
/// stay and the words it removed go. Accepting is one change of the document, which the person
/// takes back as any other.
action accept_change(d: Document, change: Text = "") (icon: .check, label: "Accept the change") {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.resolved(change: change, accept: true)
}

/// Rejects the recorded change `change`, or every change when it names none: the words it wrote
/// go and the words it removed come back. Rejecting is one change of the document, which the
/// person takes back as any other.
action reject_change(d: Document, change: Text = "") (icon: .x, label: "Reject the change") {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.resolved(change: change, accept: false)
}

/// Starts the document over: a blank page, or the Markdown one of the templates starts with.
/// A document that holds words is replaced all the same — the change is one the person takes
/// back, as every change is, and the templates are named in the File menu beside New.
primary action new_document(d: Document, template: Text = "blank") -> Document (
    icon: .file_plus,
    label: "New document",
) {
    d.title = ""
    d.body = RichText.from_markdown(template_body(template))
    d.started = template
    d.notice = ""
    d.record_changes = false
    // A page started over is not the file it was opened from: Save asks where it goes.
    d.source = ""
    d.source_name = ""
    d.format = ""
    d.kept = ""
    d.brought = ""
    d.view_only = false
    d
}

/// The Markdown each template starts from: the pages a person starting a letter, a report, a
/// résumé or minutes writes on, and nothing for a blank page.
fn template_body(kind: Text) -> Text {
    if kind == "letter" {
        "# Letter\n\n[Your Name]\n\n[Street Address]\n\n[City, State ZIP]\n\n[Email Address]\n\n[Date]\n\n[Recipient Name]\n\n[Company / Organization]\n\n[Street Address]\n\n[City, State ZIP]\n\nDear [Recipient Name],\n\nWrite your opening paragraph here. State the purpose of your letter clearly and concisely so the reader knows immediately why you are writing.\n\nSincerely,\n\n[Your Name]\n"
    } else if kind == "report" {
        "# Report Title\n\n**Author:** [Your Name]\n\n**Date:** [Date]\n\n**Status:** Draft\n\n## Executive Summary\n\nSummarize the report's purpose, key findings and recommendations in a few sentences.\n\n## Background\n\nWhat led here, and what the reader needs to know to read the rest.\n\n## Findings\n\nWhat the work found, one point a paragraph.\n\n## Recommendations\n\nWhat should happen next, and who does it.\n"
    } else if kind == "resume" {
        "# [Your Name]\n\n[Email] · [Phone] · [City]\n\n## Summary\n\nOne or two sentences on what you do and what you are looking for.\n\n## Experience\n\n### [Role] — [Company]\n\n[Month Year] – [Month Year]\n\n- What you did, and what it changed.\n\n## Education\n\n### [Degree], [School]\n\n[Year]\n\n## Skills\n\n[Skills]\n"
    } else if kind == "meeting-notes" {
        "# Meeting notes\n\n**Date:** [Date]\n\n**Present:** [Names]\n\n## Agenda\n\n- What the meeting is for.\n\n## Notes\n\nWhat was said, as it matters.\n\n## Decisions\n\n- What was decided.\n\n## Next steps\n\n- [ ] Who does what, and by when.\n"
    } else if kind == "proposal" {
        "# Project Proposal\n\n**Author:** [Your Name]\n\n**Date:** [Date]\n\n## Problem Statement\n\nDescribe the problem and why it matters now.\n\n## Proposed Solution\n\nOutline the approach, key milestones, and deliverables.\n\n## Timeline & Resources\n\n- Phase 1: Discovery and design\n- Phase 2: Implementation\n- Phase 3: Review and launch\n\n## Risks & Mitigations\n\n- Key risk and how it will be managed.\n"
    } else { "" }
}

/// Takes away the reason the page shows over the writing: the person read it.
action dismiss_notice(d: Document) {
    d.notice = ""
}

/// Adds a paragraph of `text` at the end of the document, as Markdown says it.
action append_paragraph(d: Document, text: Text) {
    require not is_preview(d) "This document is open to view only"
    require text != "" "The paragraph needs text"
    d.body = d.body.appended(RichText.from_markdown(text))
}

/// Replaces the whole body from Markdown: headings, lists, pipe tables, emphasis and links. A
/// picture is not written into the Markdown; it is placed with `place_image`.
action replace_body(d: Document, markdown: Text) {
    require not is_preview(d) "This document is open to view only"
    d.body = RichText.from_markdown(markdown)
}

/// What the document says as Markdown, ready for an agent or a file.
action read_content(d: Document) -> Text (label: "Read the document") {
    markdown_of(d)
}

/// The document's words as Markdown, each picture it shows written at the address of its bytes.
fn markdown_of(d: Document) -> Text {
    d.body.markdown(links: Map<Text>(), from: "")
}

/// Finds `find` in the document and replaces the first of it, or every one, with `replace`. The
/// words are replaced where they stand, as the editor replaces them: a paragraph's marks, its
/// formatting and the comments anchored in it stay around the words that stay.
action replace_text(d: Document, find: Text, replace: Text, all: Bool = false) {
    require not is_preview(d) "This document is open to view only"
    require find != "" "Name the text to find"
    require d.body.text.contains(find) "The document does not hold {find}"
    d.body = d.body.replaced(find: find, with: replace, all: all)
}

/// Inserts an empty table of `rows` by `columns` where the writing ends, its head the first row.
action insert_table(d: Document, rows: Int = 2, columns: Int = 2) (
    icon: .table,
    label: "Insert table",
) {
    require not is_preview(d) "This document is open to view only"
    let n = columns.max(1)
    let head = table_row(fill(n, "Column"))
    let rule = table_row(fill(n, "---"))
    let body = fill(rows.max(1), table_row(fill(n, ""))).join("\n")
    d.body = d.body.appended(RichText.from_markdown("{head}\n{rule}\n{body}\n"))
}

/// `n` copies of `text`.
fn fill(n: Int, text: Text) -> List<Text> {
    if n <= 0 { [] } else { fill(n - 1, text) + [text] }
}

/// One row of a Markdown table with these cells.
fn table_row(cells: List<Text>) -> Text {
    "| " + cells.join(" | ") + " |"
}

/// Adds a blank row to a table of the document, under the row `row` counted from its head at 1,
/// or under its last row. Only that table changes, as a row added in the editor's grid does.
action add_row(d: Document, row: Int = 0, table: Int = 1) (
    icon: .plus,
    label: "Add row",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    applies has_table(d) "The document holds no table"
    d.body = d.body.table_edited(table: table, edit: "add-row", row: row - 1, column: 0)
}

/// Adds a blank column to a table of the document, right of the column `column` counted from its
/// left at 1, or right of its last.
action add_column(d: Document, column: Int = 0, table: Int = 1) (
    icon: .plus,
    label: "Add column",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    applies has_table(d) "The document holds no table"
    d.body = d.body.table_edited(table: table, edit: "add-column", row: 0, column: column - 1)
}

/// Deletes a row of a table of the document, counted from its head at 1.
destructive action delete_row(d: Document, row: Int, table: Int = 1) (
    icon: .trash,
    label: "Delete row",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.table_edited(table: table, edit: "delete-row", row: row - 1, column: 0)
}

/// Deletes a column of a table of the document, counted from its left at 1.
destructive action delete_column(d: Document, column: Int, table: Int = 1) (
    icon: .trash,
    label: "Delete column",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.table_edited(table: table, edit: "delete-column", row: 0, column: column - 1)
}

/// Deletes a table of the document and everything it holds; the words around it stay.
destructive action delete_table(d: Document, table: Int = 1) (
    icon: .trash,
    label: "Delete table",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.table_edited(table: table, edit: "delete-table", row: 0, column: 0)
}

/// Writes `text` in one cell of a table of the document, at `row` counted from its head at 1 and
/// `column` from its left at 1: that cell's words change and nothing else does, as typing in the
/// editor's grid changes them.
action write_cell(d: Document, row: Int, column: Int, text: Text, table: Int = 1) (
    icon: .table,
    label: "Write in a cell",
    group: "Table",
) {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.cell_written(table: table, row: row - 1, column: column - 1, text: text)
}

/// Whether the document holds a table.
fn has_table(d: Document) -> Bool {
    markdown_of(d).split("\n").any(l -> l.trim().starts_with("|"))
}

/// Changes how the named style `style` looks: its face (sans, serif or mono), its size in points,
/// whether it is bold or italic, its colour (#rrggbb), how its lines align (left, center, right,
/// justify), and the space before and after it and its indent, in points. What is left out stays
/// as it was. The style is the document's own, so every paragraph set in it changes at once, on
/// every device, and the change is one a person takes back.
action set_style_look(
    d: Document,
    style: Text,
    font: Option<Text> = .none,
    size: Option<Float> = .none,
    bold: Option<Bool> = .none,
    italic: Option<Bool> = .none,
    color: Option<Text> = .none,
    align: Option<Text> = .none,
    before: Option<Float> = .none,
    after: Option<Float> = .none,
    indent: Option<Float> = .none,
) (icon: .palette, label: "Change a style", group: "Styles") {
    require not is_preview(d) "This document is open to view only"
    require d.body.style_names().contains(style) "The document has no style called {style}"
    if let f = font {
        d.body = d.body.style_set(style: style, key: "font", value: f)
    }
    if let n = size {
        d.body = d.body.style_set(style: style, key: "size", value: "{n}")
    }
    if let on = bold {
        d.body = d.body.style_set(style: style, key: "bold", value: "{on}")
    }
    if let on = italic {
        d.body = d.body.style_set(style: style, key: "italic", value: "{on}")
    }
    if let c = color {
        d.body = d.body.style_set(style: style, key: "color", value: c)
    }
    if let a = align {
        d.body = d.body.style_set(style: style, key: "align", value: a)
    }
    if let n = before {
        d.body = d.body.style_set(style: style, key: "space_before", value: "{n}")
    }
    if let n = after {
        d.body = d.body.style_set(style: style, key: "space_after", value: "{n}")
    }
    if let n = indent {
        d.body = d.body.style_set(style: style, key: "indent", value: "{n}")
    }
}

/// Sets the ink of the named style `style` to one of the inks the page offers, counted from 0 in
/// the order its colour swatches show them: the page's black and greys, then blue, green, ochre,
/// red, violet and pink.
action set_style_ink(d: Document, style: Text, swatch: Int) (
    icon: .palette,
    label: "Change a style's ink",
    group: "Styles",
) {
    require not is_preview(d) "This document is open to view only"
    require d.body.style_names().contains(style) "The document has no style called {style}"
    require swatch >= 0 and swatch < style_inks().len() "The page offers {style_inks().len()} inks"
    d.body = d.body.style_set(
        style: style,
        key: "color",
        value: style_inks().at(swatch) ?? "#1f2328",
    )
}

/// The inks a style is set in, as the style panel's swatches show them.
fn style_inks() -> List<Text> {
    ["#1f2328", "#57606a", "#0969da", "#1a7f37", "#9a6700", "#cf222e", "#8250df", "#bf3989"]
}

/// Makes a new named style called `name`, looking as the style `from` does: a person sets
/// paragraphs in it and changes its look without touching the styles every document has.
action new_style(d: Document, name: Text, from: Text = "Body") (
    icon: .plus,
    label: "New style",
    group: "Styles",
) {
    require not is_preview(d) "This document is open to view only"
    require name.trim() != "" "Name the style"
    require not d.body.style_names().contains(name.trim()) "The document already has a style called {name}"
    d.body = d.body.style_copied(style: from, named: name.trim())
}

/// Makes a copy of the named style `style`, called "`style` copy", to change apart from it.
action duplicate_style(d: Document, style: Text) (
    icon: .copy,
    label: "Duplicate style",
    group: "Styles",
) {
    require not is_preview(d) "This document is open to view only"
    require d.body.style_names().contains(style) "The document has no style called {style}"
    require not d.body.style_names().contains("{style} copy") "The document already has a style called {style} copy"
    d.body = d.body.style_copied(style: style, named: "{style} copy")
}

/// Deletes a style the document made: its paragraphs go back to the body's look. The styles
/// every document has (Body, the headings, Quote and List item) stay.
destructive action delete_style(d: Document, style: Text) (
    icon: .trash,
    label: "Delete style",
    group: "Styles",
) {
    require not is_preview(d) "This document is open to view only"
    require d.body.style_names().contains(style) "The document has no style called {style}"
    require not built_in_styles().contains(style) "{style} is one of the styles every document has"
    d.body = d.body.style_removed(style: style)
}

/// The styles every document has, which are never deleted.
fn built_in_styles() -> List<Text> {
    ["Body", "Heading 1", "Heading 2", "Heading 3", "Quote", "List item"]
}

/// Sets how the document's words are proof-read: whether spelling is checked as a person types,
/// and the dictionary's language, a tag such as `de-DE` (empty for the person's own language).
action set_proofing(d: Document, spelling: Bool = d.spelling, language: Text = d.spell_language) (
    icon: .spell_check,
    label: "Set proofing",
) {
    require not is_preview(d) "This document is open to view only"
    d.spelling = spelling
    d.spell_language = language
}

/// Sets the page's margins, in points from the page's edges.
action set_page_margins(d: Document, top: Float, right: Float, bottom: Float, left: Float) (
    label: "Set page margins",
) {
    require not is_preview(d) "This document is open to view only"
    d.margin_top = top
    d.margin_right = right
    d.margin_bottom = bottom
    d.margin_left = left
}

/// Sets the paper the page is written on: A4, Letter or Legal.
action set_paper(d: Document, paper: Text) (label: "Set paper") {
    require not is_preview(d) "This document is open to view only"
    d.paper = paper
}

/// Sets the words every page's top or bottom margin carries: `where` is `header` or `footer`.
/// Empty words for the header leave the document's title there.
action set_page_words(d: Document, where: Text, words: Text) (
    label: "Set the page's header and footer",
) {
    require not is_preview(d) "This document is open to view only"
    require where == "header" or where == "footer" "A page has a header and a footer"
    if where == "header" {
        d.header = words
    } else {
        d.footer = words
    }
}

/// Writes a table of contents at the head of the document. It is a field, not a copy: the page
/// draws the document's headings into it as they stand, so an entry a person writes or takes
/// away shows there at once. A document without headings is refused: there is nothing to list.
action generate_toc(d: Document) (icon: .list, label: "Table of contents") {
    require not is_preview(d) "This document is open to view only"
    require not headings_of(d).is_empty() "Add headings first"
    require not has_toc(d) "The document already has a table of contents"
    d.body = RichText.from_markdown("{toc_line()}\n\n{markdown_of(d)}")
}

/// The line a table of contents stands at in the document: the field a page fills with the
/// headings, written as Markdown writes it.
fn toc_line() -> Text {
    "[TOC]"
}

/// Whether the document already lists its headings in a table of contents.
fn has_toc(d: Document) -> Bool {
    markdown_of(d).split("\n").any(l -> l.trim() == toc_line())
}

/// The document's headings, as its words say them: each line that opens with `#`, its markers
/// taken off.
fn headings_of(d: Document) -> List<Text> {
    markdown_of(d)
        .split("\n")
        .filter(l -> l.trim().starts_with("#"))
        .map(l -> without_hashes(l.trim()))
}

/// Gives the document's words a link at the end of it, reading `text` or the address itself.
action set_hyperlink(d: Document, target: Text, text: Text = "") (label: "Set hyperlink") {
    require not is_preview(d) "This document is open to view only"
    require target != "" "Name the address the link goes to"
    let said = if text == "" { target } else { text }
    d.body = d.body.appended(RichText.from_markdown("[{said}]({target})\n"))
}

/// Insert a page break at the end of the writing.
action insert_page_break(d: Document) (label: "Insert page break") {
    require not is_preview(d) "This document is open to view only"
    d.body = d.body.appended(RichText.from_markdown("---\n"))
}

/// Puts `markdown` at the end of the writing, as a paste does.
action paste(d: Document, text: Text = "", markdown: Text = "") (label: "Paste") {
    require not is_preview(d) "This document is open to view only"
    require text != "" or markdown != "" "Nothing to paste"
    let said = if markdown == "" { text } else { markdown }
    d.body = RichText(d.body, RichText.from_markdown(said))
}

/// Replaces the whole body with `text`, as Markdown.
action replace_selection(d: Document, text: Text) {
    require not is_preview(d) "This document is open to view only"
    d.body = RichText.from_markdown(text)
}

/// Writes a picture in where the person is writing: the person picks the file, and the page
/// hands the address of its content to the editor, which puts it at the caret. The document
/// keeps the address rather than the picture.
action place_image(d: Document, image: File) (icon: .image, label: "Insert image") {
    require not is_preview(d) "This document is open to view only"
    d.chosen = image.url
    d.chosen_count += 1
}

/// The first picture the document shows, as content another app can take.
action share_image(d: Document) -> File (label: "Share image") {
    require first_picture(markdown_of(d)) != "" "The document shows no picture"
    let address = first_picture(markdown_of(d))
    File.at("image.png", address)
}

/// The address of the first picture `markdown` shows, and nothing when it shows none.
fn first_picture(markdown: Text) -> Text {
    let at = markdown.find("![](") ?? -1
    if at < 0 {
        ""
    } else {
        let rest = markdown.slice(at + 4, markdown.len())
        if let end = rest.find(")") { rest.slice(0, end) } else { "" }
    }
}

/// Deletes the picture whose address is `image`.
destructive action delete_image(d: Document, image: Text) (icon: .trash, label: "Delete image") {
    require not is_preview(d) "This document is open to view only"
    require image != "" "Name the picture to delete"
    d.body = RichText.from_markdown(markdown_of(d).replace("![]({image})", ""))
}

/// Adds your reaction with an emoji to the document, or takes it back when you had reacted with
/// it: a press on one of the pills in the bar, or the pick the add button opened.
action react(d: Document, emoji: Text) (icon: .smile_plus, label: "React") {
    require not is_preview(d) "This document is open to view only"
    let mine = if let who = d.reactions.get(emoji) { who.any(p -> p == invoker) } else { false }
    if mine { d.reactions.remove(emoji, invoker) } else { d.reactions.add(emoji, invoker) }
}

/// Says something about the document, in the thread beside its page. When `at` names a
/// paragraph and `start..end` cover words in it, the remark is anchored there: the editor marks
/// the words and stands the comment's marker in the margin beside them, so it always points at
/// what it was made about. The comment and its anchor are one change.
action comment_on(
    d: Document,
    text: RichText,
    at: Text = "",
    start: Int = 0,
    end: Int = 0,
) -> discussion.Comment (icon: .message_square, label: "Comment", did: "commented") {
    require not is_preview(d) "This document is open to view only"
    require not text.is_empty() "Write a comment first"
    let c = discussion.comment(discussion.comments, text).made_from(d)
    if at != "" and end > start {
        d.body = d.body.marked(name: "comment", value: c.id(), at: at, start: start, end: end)
    }
    c
}

/// Opens a file into the document: a Word, OpenDocument, RTF or HTML file read by the device's
/// codecs as the page's blocks, its comments and tracked changes marked over the words they are
/// about; Markdown as it stands, and plain text as one paragraph a line. A file no codec here
/// reads is refused with what it is. Opening a file is one change, which the person takes back
/// as any other, and the page is that file from then on: Save writes it back where it was read.
action open_document(d: Document, file: File) -> Document (
    icon: .file_plus,
    label: "Open document",
    opens: [
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.oasis.opendocument.text",
    "application/rtf",
    "text/html",
    "text/markdown",
    "text/plain",
    .docx,
    .odt,
    .rtf,
    .html,
    .htm,
    .md,
    .markdown,
    .txt,
],
) {
    // A page open to view only is not replaced: what it shows is a file this device cannot
    // write, and an import into it would be lost.
    require not d.view_only "This document is open to view only: save a copy with Save as to change it"
    // The device's codecs read the file into the page's blocks, the comments and tracked changes
    // it carries marked over the words they are about; plain text is one paragraph a line.
    match RichText.from_document(file) {
        .ok(body) => {
            d.body = body
            d.title = stem_of(file.name)
            d.started = "blank"
            // The page is the file from now on: Save writes it back where it was read, in the
            // format it was written in.
            d.source = file.path
            d.source_name = file.name
            d.format = extension_of(file.name)
            d.kept = file.url
            d.brought = brought_of(file)
            // A file the host opened for writing is the page the person writes in; one it could
            // only read is a page to view. A file handed over as content names no place on the
            // device and is written out with Save as.
            d.view_only = file.path != "" and not file.editable
            // The file keeps whether it records changes: a document opened from one goes on
            // doing what its file did.
            d.record_changes = file.tracks_changes()
            d.notice = ""
            d
        }
        .err(why) => {
            // A reference without selected words cannot be edited losslessly.
            // Only recover when both independent read projections succeed.
            if extension_of(file.name) == "docx" {
                match file.comments() {
                    .ok(notes) => {
                        match file.markdown() {
                            .ok(words) => {
                                d.body = RichText.from_markdown(words)
                                d.title = stem_of(file.name)
                                d.started = "blank"
                                d.source = ""
                                d.source_name = file.name
                                d.kept = file.url
                                d.format = ""
                                d.record_changes = false
                                d.brought = notes
                                d.view_only = true
                                d.notice = ""
                                return d
                            }
                            .err(_) => {}
                        }
                    }
                    .err(_) => {}
                }
            }
            d.notice = why
            d
        }
    }
}

/// The comments the file carries, as JSON: empty when it carries none or nothing reads them.
fn brought_of(file: File) -> Text {
    match file.comments() {
        .ok(said) => said,
        .err(_) => "",
    }
}

/// The comments the page lists beside the writing: the file's, less the threads the workspace
/// already holds — a thread this page made and saved into the file is listed once, as the
/// thread it is, not again as something the file brought.
fn brought_comments(d: Document) -> List<BroughtComment> {
    if is_preview(d) {
        return read_comments(d)
    }
    let said = threads(d)
    read_comments(d).filter(c -> not said.any(t -> t.author == c.author and t.text == c.text))
}

/// The comments the file the page was opened from carried, as it wrote them.
fn read_comments(d: Document) -> List<BroughtComment> {
    match json.decode<List<BroughtComment>>(d.brought) {
        .ok(list) => list,
        .err(_) => [],
    }
}

/// The comments the workspace holds about the page, as a file writes comments: each one's author,
/// the moment it was said, what it says and the answers under it. What `File.of_rich_document`
/// writes into a saved file where the page marked its words.
fn threads_of(d: Document) -> Text {
    json.encode(threads(d))
}

/// The comments the workspace holds about the page.
fn threads(d: Document) -> List<ThreadStamp> {
    let all = discussion.comments.items
    all
        .filter(c -> created(c)?.from == d and c.reply_to == .none)
        .map(
            c -> ThreadStamp(
                thread_id: c.id(),
                author: said_by(c),
                date: created(c)?.at,
                text: c.text.text,
                replies: all
                    .filter(r -> r.reply_to == .some(c))
                    .map(
                        r -> AnswerStamp(
                            author: said_by(r),
                            date: created(r)?.at,
                            text: r.text.text,
                        ),
                    ),
            ),
        )
}

/// Who said `c`.
fn said_by(c: host.Resource) -> Text {
    if let made = created(c) {
        made.who.name() ?? phrase("tilolang-unnamed-member")
    } else { "" }
}

/// The address of the file whose parts a save in `format` keeps: the file the page was opened
/// from, while it is written in the format it was read in. A save as another format writes the
/// page alone.
fn kept_of(d: Document, format: Text) -> Text {
    if d.format == format { d.kept } else { "" }
}

/// The file's name without its last extension.
fn stem_of(name: Text) -> Text {
    let parts = name.split(".")
    if parts.len() <= 1 { name } else { parts.take(parts.len() - 1).join(".") }
}

/// The extension a file's name ends in, lowercased and without the dot: `docx` for
/// `Letter.docx`, and `md` for `Letter.MD`.
fn extension_of(name: Text) -> Text {
    let ext = name.split(".").last() ?? ""
    ext.lower()
}

/// The document as a Markdown file, named by its title.
action export_content(d: Document) -> File (icon: .download, label: "Export as Markdown") {
    File.of_text("{file_name(d)}.md", markdown_of(d))
}

/// The document as a plain-text file: its words, a paragraph a line.
action export_text(d: Document) -> File (icon: .download, label: "Export as plain text") {
    File.of_text("{file_name(d)}.txt", d.body.text)
}

/// The document written as a document file `name`, of `format`: its words, its comments and the
/// changes it recorded, the parts of the file it was read from kept (`kept`), and whether the
/// file goes on recording changes as the page does.
fn written_document(d: Document, name: Text, format: Text, kept: Text, comments: Text) -> File {
    File.of_rich_document(name, d.body, format, kept, comments, d.record_changes)
}

/// The document as a Word, OpenDocument, RTF, EPUB or PDF file, named by its title: what a
/// person sends someone who does not write in Tilo. The comments and tracked changes the page
/// carries are written with it.
action export_document(d: Document, format: Text) -> File (
    icon: .download,
    label: "Export the document",
) {
    require not is_preview(d) "This document is open to view only"
    written_document(d, "{file_name(d)}.{format}", format, kept_of(d, format), threads_of(d))
}

/// Saves the document back to the file it was opened from, in the format it was written in: the
/// change Ctrl+S makes. Nothing is asked, because the person already chose the file; a file that
/// cannot be written says why over the page, and asking again tries again.
action save(d: Document) uses files (icon: .hard_drive, label: "Save", key: "Ctrl+S") {
    require not d.view_only "This document is open to view only"
    require d.source != "" "This document is not a file on this device yet: save it with Save as"
    let made = written_document(
        d,
        saved_name(d),
        saved_format(d),
        kept_of(d, saved_format(d)),
        threads_of(d),
    )
    match File.overwrite(d.source, made) {
        .ok => {
            d.notice = ""
        }
        .err(why) => {
            d.notice = "Couldn’t save {saved_name(d)}: {why}"
        }
    }
}

/// Saves the document to the file at `path`, written in the format the path's extension names:
/// what an agent calls to put the document somewhere without a chooser, and what a person means
/// when they name a place. The page stays the file it was; this is the document written where it
/// was asked for, its comments and changes with it. The path is answered, or why it could not be
/// written.
action save_to(d: Document, path: Text) -> Result<Text, Text> uses files (
    icon: .hard_drive,
    label: "Save to a file",
) {
    require path != "" "Name the file to save to"
    require not d.view_only "This document is open to view only"
    require extension_of(path) != "" "Name the file's format as its extension, such as Reports/Plan.docx"
    let as_format = extension_of(path)
    let name = name_of_path(path, "{file_name(d)}.{as_format}")
    let made = written_document(d, name, as_format, kept_of(d, as_format), threads_of(d))
    match made.bytes() {
        .ok(bytes) => match File.write(path, bytes) {
            .ok(_) => .ok(path),
            .err(why) => .err("Couldn’t write {path}: {why}"),
        },
        .err(why) => .err("Couldn’t write the document as .{as_format}: {why}"),
    }
}

/// Projects `d` as a live file at `path` (e.g. `Reports/Plan.docx` or `Reports/Plan.odt`) in
/// workspace files and immediately writes the projected bytes. Subsequent edits in Writer push
/// outward, and external edits to `path` pull back into `d` via CRDT reconciliation.
action project_to(
    d: Document,
    path: Text,
    auto_sync: Bool = true,
) -> Result<Text, Text> uses files (icon: .link, label: "Project to a file") {
    require not d.view_only "This document is open to view only"
    require path.trim() != "" "Name the file path to project to, such as Plan.docx or Plan.odt"
    require extension_of(path.trim()) == "docx"
        or extension_of(path.trim()) == "odt"
        or extension_of(path.trim()) == "rtf"
        or extension_of(path.trim()) == "html"
        or extension_of(path.trim()) == "md"
        or extension_of(path.trim()) == "txt"
        or extension_of(path.trim()) == "pdf" "Use a supported extension (.docx, .odt, .rtf, .html, .md, .txt, or .pdf)"
    let clean = path.trim()
    let fmt = extension_of(clean)
    let p = if let existing = d.projections.find(x -> x.path == clean) {
        existing.format = fmt
        existing.auto_sync = auto_sync
        existing
    } else {
        d.projections.insert(Projection(path: clean, format: fmt, auto_sync: auto_sync))
    }
    push_projection(d, p)
}

/// Writes `d` outward to its projected file `p.path` in `p.format`, preserving unmodeled XML
/// parts, embedded images, styles, comments, and tracked changes, and records the written hash.
action push_projection(d: Document, p: Projection) -> Result<Text, Text> uses files (
    icon: .upload,
    label: "Push to projected file",
) {
    require not d.view_only "This document is open to view only"
    let name = name_of_path(p.path, "{file_name(d)}.{p.format}")
    let made = written_document(d, name, p.format, kept_of(d, p.format), threads_of(d))
    match made.bytes() {
        .ok(bytes) => match File.write(p.path, bytes) {
            .ok(_) => {
                p.last_file_url = made.url
                p.last_body_snapshot = d.body.markdown
                p.state = "synced"
                p.detail = ""
                return .ok(p.path)
            }
            .err(why) => {
                p.state = "error"
                p.detail = "Couldn’t write {p.path}: {why}"
                return .err(p.detail)
            }
        },
        .err(why) => {
            p.state = "error"
            p.detail = "Couldn’t encode .{p.format}: {why}"
            return .err(p.detail)
        }
    }
}

/// Imports changes from the linked file while preserving unchanged blocks, history and undo.
action pull_projection(d: Document, p: Projection) -> Result<Text, Text> uses files (
    icon: .download,
    label: "Pull from projected file",
) {
    require not d.view_only "This document is open to view only"
    require p.format != "pdf" "PDF projections are one-way exports and cannot be pulled back"
    match File.read(p.path) {
        .ok(bytes) => {
            let source = File.of_bytes(name_of_path(p.path, "{file_name(d)}.{p.format}"), bytes)
            match RichText.from_document(source) {
                .ok(body) => {
                    d.body = body
                    if d.format == "" or d.format == p.format {
                        d.format = p.format
                        d.kept = source.url
                    }
                    d.brought = brought_of(source)
                    d.record_changes = source.tracks_changes()
                    p.last_file_url = source.url
                    p.last_body_snapshot = d.body.markdown
                    p.state = "pulled"
                    p.detail = "Imported external edits from {p.path}"
                    return .ok(p.path)
                }
                .err(why) => {
                    p.state = "error"
                    p.detail = "Couldn’t read {p.path}: {why}"
                    return .err(p.detail)
                }
            }
        }
        .err(why) => {
            p.state = "error"
            p.detail = "Couldn’t read {p.path}: {why}"
            return .err(p.detail)
        }
    }
}

/// Syncs changes between the document and the linked file, flagging conflicts without
/// overwriting either version when both have changed.
action sync_projection(d: Document, p: Projection) -> Result<Text, Text> uses files (
    icon: .refresh,
    label: "Sync projection",
) {
    require not d.view_only "This document is open to view only"
    let local_changed = p.last_body_snapshot != "" and d.body.markdown != p.last_body_snapshot
    if p.format == "pdf" {
        if local_changed or p.last_file_url == "" {
            return push_projection(d, p)
        } else {
            p.state = "synced"
            p.detail = ""
            return .ok(p.path)
        }
    }
    match File.read(p.path) {
        .ok(bytes) => {
            let current = File.of_bytes(name_of_path(p.path, "{file_name(d)}.{p.format}"), bytes)
            let disk_changed = p.last_file_url != "" and current.url != p.last_file_url
            if local_changed and disk_changed {
                p.state = "conflict"
                p.detail = "Both the document and {p.path} changed — choose Push or Pull"
                return .err(p.detail)
            } else if disk_changed {
                return pull_projection(d, p)
            } else if local_changed or p.last_file_url == "" {
                return push_projection(d, p)
            } else {
                p.state = "synced"
                p.detail = ""
                return .ok(p.path)
            }
        }
        .err(_) => push_projection(d, p),
    }
}

/// Synchronizes every auto-sync projection of `d`.
action sync_all_projections(d: Document) uses files (
    icon: .refresh,
    label: "Sync all projections",
) {
    if d.view_only {
        return
    }
    for p in d.projections.filter(x -> x.auto_sync) {
        let _ = sync_projection(d, p)
    }
}

/// Toggles automatic syncing for projection `p`.
action set_projection_auto_sync(p: Projection, on: Bool) (label: "Auto-sync projection") {
    p.auto_sync = on
}

/// Stops projecting `d` to `p.path` without deleting the file from workspace files.
action remove_projection(d: Document, p: Projection) (icon: .unlink, label: "Stop projecting") {
    d.projections.remove(p)
}

/// Imports a file (.docx, .odt, .rtf, .html, .md or .txt) with optional two-way sync.
action import_from_path(
    d: Document,
    path: Text,
    link_projection: Bool = true,
) -> Result<Text, Text> uses files (icon: .file_plus, label: "Import from file path") {
    require not d.view_only "This document is open to view only"
    require path.trim() != "" "Name the file path to import"
    let clean = path.trim()
    let fmt = extension_of(clean)
    match File.read(clean) {
        .ok(bytes) => {
            let source = File.of_bytes(name_of_path(clean, "Document.{fmt}"), bytes)
            match RichText.from_document(source) {
                .ok(body) => {
                    d.body = body
                    if d.title.trim() == "" {
                        d.title = stem_of(name_of_path(clean, "Untitled Document"))
                    }
                    d.started = "blank"
                    d.format = fmt
                    d.kept = source.url
                    d.brought = brought_of(source)
                    d.record_changes = source.tracks_changes()
                    d.notice = ""
                    if link_projection and fmt != "" {
                        let p = if let existing = d.projections.find(x -> x.path == clean) {
                            existing.format = fmt
                            existing
                        } else {
                            d.projections.insert(
                                Projection(path: clean, format: fmt, auto_sync: true),
                            )
                        }
                        p.last_file_url = source.url
                        p.last_body_snapshot = d.body.markdown
                        p.state = "synced"
                        p.detail = "Linked from {clean}"
                    }
                    return .ok(clean)
                }
                .err(why) => .err("Couldn’t read {clean}: {why}"),
            }
        }
        .err(why) => .err("Couldn’t read {clean}: {why}"),
    }
}

/// `rich` written as a file `name`, of `format`, keeping the parts of the file `source` was read
/// from and recording changes as `source` does: what a conversion writes beside the file it read.
fn converted(name: Text, rich: RichText, format: Text, source: File) -> File {
    File.of_rich_document(name, rich, format, source.url, "", source.tracks_changes())
}

/// Writes the document file at `path` again in another format, beside it, and answers where it
/// wrote: `convert_file("Reports/Plan.docx", "pdf")` writes `Reports/Plan.pdf`. A file another
/// writer sent is read as the page reads one — its comments and tracked changes with it — and
/// written in the format asked for, with the parts it carries that the editor never shows. The
/// page itself is not touched.
action convert_file(path: Text, to: Text) -> Result<Text, Text> uses files (
    icon: .download,
    label: "Convert a file",
) {
    require path != "" "Name the file to convert"
    require to.trim() != "" "Name the format to write"
    let named = to.trim()
    let bare = if named.starts_with(".") { named.slice(1, named.len()) } else { named }
    let as_format = bare.lower()
    let written = "{stem_of(path)}.{as_format}"
    match File.read(path) {
        .ok(bytes) => {
            let source = File.of_bytes(name_of_path(path, "Document"), bytes)
            match RichText.from_document(source) {
                .ok(rich) => {
                    let made = converted(
                        name_of_path(written, "Document.{as_format}"),
                        rich,
                        as_format,
                        source,
                    )
                    match made.bytes() {
                        .ok(bytes) => match File.write(written, bytes) {
                            .ok(_) => .ok(written),
                            .err(why) => .err("Couldn’t write {written}: {why}"),
                        },
                        .err(why) => .err("Couldn’t write the document as .{as_format}: {why}"),
                    }
                }
                .err(why) => .err("Couldn’t read {path}: {why}"),
            }
        }
        .err(why) => .err("Couldn’t read {path}: {why}"),
    }
}

/// The page is the file a save just wrote: Save from now on writes it back there, in the format
/// it was saved as. A save the person closed, or one refused, leaves the page as it was.
action rebound(d: Document, done: host.SaveOutcome (label: "Save result"), format: Text) {
    require not is_preview(d) "This document is open to view only"
    if done.refused != "" {
        d.notice = "Couldn’t save {file_name(d)}: {done.refused}"
    } else if not done.cancelled and done.file != "" {
        // A file saved as the format it was read in holds the same parts, so the page keeps the
        // file it was read from; one saved as another format is written from its words alone.
        if d.format != format {
            d.kept = ""
        }
        d.source = done.file
        d.source_name = name_of_path(done.at, "{file_name(d)}.{format}")
        d.format = format
        d.view_only = false
        d.brought = ""
        d.notice = ""
    }
}

/// The name a path ends in: the file's own name, or `otherwise` when the host names no path.
fn name_of_path(path: Text, otherwise: Text) -> Text {
    let name = path.split("/").last() ?? ""
    if name == "" { otherwise } else { name }
}

/// The name the document's file is written under: the name it was opened from, or its title.
fn saved_name(d: Document) -> Text {
    if d.source_name != "" { d.source_name } else { "{file_name(d)}.{saved_format(d)}" }
}

/// The format the document's file is written in: the one it was opened from, or Markdown for a
/// page that has never been a file.
fn saved_format(d: Document) -> Text {
    if d.format != "" { d.format } else { "md" }
}

/// The kinds of file the page opens, so the person's chooser lists every one of them: what
/// `open_document` says it opens, as the chooser's filter.
fn opened_kinds() -> List<Text> {
    [
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.oasis.opendocument.text",
        "application/rtf",
        "text/html",
        "text/markdown",
        "text/plain",
    ]
}

/// The document as one HTML page: its headings, lists and paragraphs, and its words.
action export_html(d: Document) -> File (icon: .download, label: "Export as HTML") {
    File.of_text("{file_name(d)}.html", html_of(d))
}

/// The document as one page of HTML, its lines as the elements a browser shows of them.
fn html_of(d: Document) -> Text {
    let body = markdown_of(d).split("\n").map(l -> html_line(l)).filter(l -> l != "").join("\n")
    "<!doctype html>\n<html>\n<head><meta charset=\"utf-8\"><title>{file_name(d)}</title></head>\n<body>\n{body}\n</body>\n</html>\n"
}

/// One Markdown line as the HTML a reader shows of it: a heading, a list item, or a paragraph.
/// A table's row is left out: what a caller exports for a page is its words.
fn html_line(line: Text) -> Text {
    let t = line.trim()
    if t.starts_with("#") {
        let level = hashes(t).max(1).min(6)
        "<h{level}>{without_hashes(t)}</h{level}>"
    } else if t.starts_with("- ") {
        "<li>{t.slice(2, t.len())}</li>"
    } else if t.starts_with("|") or t == "" { "" } else { "<p>{t}</p>" }
}

/// How many `#` a heading opens with.
fn hashes(t: Text) -> Int {
    if t.starts_with("#") { 1 + hashes(t.slice(1, t.len())) } else { 0 }
}

/// The words of a heading, its `#` markers and the spaces around them taken off.
fn without_hashes(t: Text) -> Text {
    if t.starts_with("#") { without_hashes(t.slice(1, t.len())) } else { t.trim() }
}

/// What the document is called as a file: its title, or "Document" while it has none.
fn file_name(d: Document) -> Text {
    if d.title.trim() == "" { "Document" } else { safe_name(d.title.trim()) }
}

/// A title as a file's name: the characters a file's name may not hold become a dash.
fn safe_name(title: Text) -> Text {
    title.replace("/", "-").replace("\\", "-").replace(":", "-")
}

/// Reads a file and answers what it says, without touching the document: what an agent reads a
/// document through before it decides what to do with it.
action read_file(d: Document, file: File) -> Text (label: "Read a file") {
    match file.text() {
        .ok(said) => said,
        .err(_) => "",
    }
}
