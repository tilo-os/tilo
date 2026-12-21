/// The document's window: the page a person writes on, the toolbar over it, the map of its
/// headings beside it and the panels that set it up. Its history, its search and its undo are
/// the window's, as every window's are.
view writer(d: Document) {
    // The formatting the person last asked of the editor, and how many asks there were: each ask
    // is told apart from the one before, so asking for bold twice is two commands.
    state asked: Int = 0
    state format_ask: Option<Text> = .none
    // Which panel stands beside the page: the page's setup, the review of proposed changes, or
    // none.
    state panel: Text = ""
    state ruler: Bool = false
    state outline: Bool = false
    // The tracked changes the document holds, by id and kind (0 inserted, 1 deleted), so the
    // review panel takes or rejects one at a time.
    state change_ids: List<Text> = []
    state change_kinds: List<Int> = []
    // The words each of those changes covers, in the order the changes are reported, so the
    // review panel quotes a change rather than only naming who made it.
    state change_words: List<Text> = []
    // How the page shows its recorded changes: all of them in their own colours, the simple
    // markup in the text's ink, or none — the words as accepting every change leaves them. The
    // person reading chooses; the document keeps every change either way.
    state markup: Text = "all"
    // The headings the editor reports, and the one a person chose in the map of them.
    state heading_lines: List<Text> = []
    state heading_levels: List<Int> = []
    state reveal: Option<Text> = .none
    // The words the window's search holds, and what they are replaced with: the page's search
    // finds, and the app writes the replacement over what was found.
    state found: Text = ""
    state replacement: Text = ""
    // How much larger the page reads than its own size, and how many sheets it fills at the width
    // it is laid out at: the editor reports the count as the width and the words change.
    state zoom: Float = 1.0
    state page_count: Int = 0
    // The sheet the caret stands on, or the one the view's top shows: the "N" of "Page N of M".
    state page_shown: Int = 0
    // Where the person's caret or selection stands, as the editor reports it: the block it
    // starts in, and where it starts and ends there. What a comment written now is anchored to.
    state comment_at: Text = ""
    state comment_start: Int = 0
    state comment_end: Int = 0
    // The remark being written in the thread beside the page, and the comment whose marker in
    // the margin the person pressed to read it.
    state comment_draft: RichText = RichText("")
    state comment_open: Text = ""
    // The hyperlink dialog state.
    state link_open: Bool = false
    state link_url: Text = ""
    state link_text: Text = ""
    // Whether the template starter strip on a blank document was dismissed.
    state hide_templates: Bool = false
    // The panel beside the page opens as a sheet in a window too narrow to dock it, so a person
    // on a phone sees the panel they asked for, and the sheet leaves when they close it.
    ui.NavShell(content_kind: .document, title: meta(d).title, inspector_open: .some(panel != "")) {
        // What a person types in the window's search shows the paragraph holding it: the page
        // moves there and the caret stands at its start.
        on search(words: Text): set(reveal, words_place(d, words, asked))
            .then(set(asked, asked + 1))
            .then(set(found, words))
        actions: {
            if is_preview(d) {
                ui.Toolbar {
                    ui.ToolbarButton("Comment", icon: .message_square) {
                        on press: set(panel, "comments")
                    }
                }
            } else {
                toolbar(
                    d,
                    format_ask,
                    asked,
                    panel,
                    ruler,
                    outline,
                    zoom,
                    link_open,
                    change_ids.len(),
                )
            }
            spacer()
            file_menu(d, panel)
        }
        sidebar: {
            if outline {
                stack(gap: .related, fill: 1.0) {
                    std.headings("Outline", heading_lines, heading_levels, reveal)
                    if not heading_lines.is_empty() {
                        row(padding: .related) {
                            ui.Button(
                                "Insert Table of Contents",
                                icon: .list_tree,
                                size: .small,
                                role: .plain,
                            ) {
                                on press: generate_toc(d)
                            }
                        }
                    }
                }
            }
        }
        inspector: {
            if panel != "" and (not is_preview(d) or panel == "comments") {
                side_panel(
                    d,
                    format_ask,
                    asked,
                    panel,
                    change_ids,
                    change_kinds,
                    change_words,
                    markup,
                    comment_draft,
                    comment_open,
                    comment_at,
                    comment_start,
                    comment_end,
                )
            }
        }
        content: {
            stack(fill: 1.0) {
                if not d.view_only and d.projections.any(p -> p.auto_sync) {
                    every 5s: sync_all_projections(d)
                }
                if ruler and not is_preview(d) {
                    ruler_band(d, format_ask, asked)
                }
                if found.trim() != "" {
                    find_and_replace(d, found, replacement)
                }
                if d.view_only {
                    ui.Banner(
                        "This document is open to view only",
                        message: if is_preview(d) {
                            "Text preview only. Comment positions refer to the original paragraphs. This file cannot be saved here."
                        } else {
                            "Save a copy with Save as to write in it."
                        },
                        kind: .warning,
                    )
                }
                if d.notice != "" {
                    ui.Banner(
                        if d.notice.starts_with("Couldn’t save") {
                            "The document could not be saved"
                        } else { "The document could not be opened" },
                        message: d.notice,
                        kind: .warning,
                        icon: .triangle_alert,
                        action: if d.notice.starts_with("Couldn’t save") and d.source != "" {
                            "Retry save"
                        } else { "Save a copy…" },
                    ) {
                        on act: if d.notice.starts_with("Couldn’t save") and d.source != "" {
                            save(d)
                        } else {
                            file.save(
                                export_document(d, saved_format(d)),
                                name: saved_name(d),
                                then: saved -> rebound(d, saved, saved_format(d)),
                            )
                        }
                        on dismiss: dismiss_notice(d)
                    }
                }
                if d.body.text.trim() == "" and d.title.trim() == "" and not hide_templates {
                    row(gap: .tight, align: .center, padding: .related, wrap: true) {
                        text("Start from a template", role: .caption, secondary: true)
                        ui.Chip("Letter") {
                            on press: new_document(d, "letter")
                        }
                        ui.Chip("Report") {
                            on press: new_document(d, "report")
                        }
                        ui.Chip("Résumé") {
                            on press: new_document(d, "resume")
                        }
                        ui.Chip("Meeting notes") {
                            on press: new_document(d, "meeting-notes")
                        }
                        ui.Chip("Proposal") {
                            on press: new_document(d, "proposal")
                        }
                        spacer()
                        ui.Button(
                            "Dismiss",
                            icon: .x,
                            icon_only: true,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: set(hide_templates, true)
                        }
                    }
                }
                ui.Scroll(fill_height: true) {
                    stack(gap: .none) {
                        if d.record_changes {
                            ui.Banner(
                                "Recording changes",
                                message: if change_ids.is_empty() {
                                    "Edits are tracked as suggestions until accepted or rejected."
                                } else {
                                    "{change_ids.len()} tracked changes waiting for review."
                                },
                                kind: .info,
                                icon: .message_square,
                                action: "Review",
                            ) {
                                on act: set(panel, "review")
                            }
                        }
                        page {
                            stack(gap: .related) {
                                row(gap: .tight, align: .center) {
                                    if is_preview(d) {
                                        text(d.title, role: .heading)
                                        spacer()
                                    } else {
                                        ui.TextInput(
                                            bind: d.title,
                                            title: true,
                                            placeholder: "Untitled Document",
                                        )
                                    }
                                    if d.reactions.keys().is_empty() {
                                        ui.Reactions(reactions: d.reactions) {
                                            on toggle(e): react(d, e)
                                        }
                                    }
                                }
                                if not d.reactions.keys().is_empty() {
                                    ui.Reactions(reactions: d.reactions) {
                                        on toggle(e): react(d, e)
                                    }
                                }
                                stack(gap: .related) {
                                    ui.BlockEditor(
                                        bind: d.body,
                                        placeholder: "Start writing",
                                        reveal: reveal,
                                        format: format_ask,
                                        page: d.paper,
                                        header: if d.header == "" { d.title } else { d.header },
                                        footer: d.footer,
                                        margin_top: d.margin_top,
                                        margin_right: d.margin_right,
                                        margin_bottom: d.margin_bottom,
                                        margin_left: d.margin_left,
                                        zoom: zoom,
                                        read_only: d.view_only,
                                        spellcheck: d.spelling,
                                        spell_language: if d.spell_language == "" {
                                            .none
                                        } else { .some(d.spell_language) },
                                        record_changes: d.record_changes,
                                        markup: .some(markup),
                                        insert: if d.chosen == "" {
                                            .none
                                        } else { .some("{d.chosen}:{d.chosen_count}") },
                                        slash: ["image"],
                                    ) {
                                        on headings(words, levels): set(heading_lines, words)
                                            .then(
                                                set(heading_levels, levels),
                                            )
                                        on changes(ids, kinds): set(change_ids, ids)
                                            .then(
                                                set(change_kinds, kinds),
                                            )
                                        on change_words(words): set(change_words, words)
                                        on selection(block, range): set(comment_at, block)
                                            .then(
                                                set(comment_start, range.at(0) ?? 0),
                                            )
                                            .then(
                                                set(comment_end, range.at(1) ?? 0),
                                            )
                                        on comment(id): set(comment_open, id)
                                            .then(
                                                set(panel, "comments"),
                                            )
                                        on page_count(count): set(page_count, count)
                                        on page_shown(sheet): set(page_shown, sheet)
                                        on slash_image: file.choose(
                                            place_image(d),
                                            accept: ["image/png", "image/jpeg", "image/webp"],
                                        )
                                    }
                                    std.linked(d, compact: true)
                                }
                            }
                        }
                    }
                }
            }
        }
        // What the document says about itself stands across the window's foot, where the shell
        // measures it at the window's width and keeps the page above it: words and sheets a
        // person reads a line of at any size, never a line the page pushes past its edge.
        band: {
            status_band(d, page_shown, page_count, zoom, change_ids.len(), panel)
        }
    }
    ui.ModalDialog(
        title: "Insert hyperlink",
        open: link_open,
        primary: "Insert",
        secondary: "Cancel",
        icon: .link,
    ) {
        on act_primary: set_hyperlink(d, link_url, link_text)
            .then(set(link_url, ""))
            .then(set(link_text, ""))
            .then(set(link_open, false))
        on act_secondary: set(link_open, false)
        on dismiss: set(link_open, false)
        stack(gap: .related) {
            ui.TextInput(bind: link_url, placeholder: "https://example.com", autofocus: true)
            ui.TextInput(bind: link_text, placeholder: "Link text (optional)")
        }
    }
}

/// The line under the title while the window's search holds words: the words the page was
/// searched for, and what a person may write over them. The search is the window's, as every
/// window's is; replacing is the app's, and it is one action, taken back as one change.
template view find_and_replace(d: Document, found: State<Text>, replacement: State<Text>) {
    row(gap: .related, align: .center, padding: .related) {
        text("Replace {found} with", role: .caption, secondary: true)
        ui.TextInput(bind: replacement, placeholder: "The replacement", fill)
        ui.Button("Replace", icon: .arrow_right) {
            on press: replace_text(d, found, replacement)
        }
        ui.Button("Replace all", icon: .chevrons_right) {
            on press: replace_text(d, found, replacement, all: true)
        }
        ui.Button("Close", icon: .x, icon_only: true, role: .plain) {
            on press: set(found, "")
        }
    }
}

/// The toolbar over the page: the words' formatting, what is inserted, and the panels.
template view toolbar(
    d: Document,
    format_ask: State<Option<Text>>,
    asked: State<Int>,
    panel: State<Text>,
    ruler: State<Bool>,
    outline: State<Bool>,
    zoom: State<Float>,
    link_open: State<Bool>,
    pending_changes: Int,
) {
    ui.Toolbar {
        ui.ToolbarButton("Style", icon: .type, priority: 26) {
            menu: {
                for name in d.body.style_names() {
                    ui.MenuItem(name) {
                        on choose: set(asked, asked + 1)
                            .then(
                                set(format_ask, "style:{name}:{asked + 1}"),
                            )
                    }
                }
            }
        }
        ui.ToolbarButton("Bold", icon: .bold, priority: 25) {
            on press: set(asked, asked + 1).then(set(format_ask, "bold:{asked + 1}"))
        }
        ui.ToolbarButton("Italic", icon: .italic, priority: 24) {
            on press: set(asked, asked + 1).then(set(format_ask, "italic:{asked + 1}"))
        }
        ui.ToolbarButton("Underline", icon: .underline, priority: 23) {
            on press: set(asked, asked + 1).then(set(format_ask, "underline:{asked + 1}"))
        }
        ui.ToolbarButton("Strikethrough", icon: .strikethrough, priority: 22) {
            on press: set(asked, asked + 1).then(set(format_ask, "strike:{asked + 1}"))
        }
        ui.ToolbarButton("Superscript", icon: .superscript, priority: 21) {
            on press: set(asked, asked + 1).then(set(format_ask, "super:{asked + 1}"))
        }
        ui.ToolbarButton("Subscript", icon: .subscript, priority: 20) {
            on press: set(asked, asked + 1).then(set(format_ask, "sub:{asked + 1}"))
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Bulleted list", icon: .list, priority: 19) {
            on press: set(asked, asked + 1).then(set(format_ask, "bullets:{asked + 1}"))
        }
        ui.ToolbarButton("Numbered list", icon: .list_ordered, priority: 18) {
            on press: set(asked, asked + 1).then(set(format_ask, "numbers:{asked + 1}"))
        }
        ui.ToolbarButton("Heading 1", icon: .heading_1, priority: 17) {
            on press: set(asked, asked + 1).then(set(format_ask, "heading:1:{asked + 1}"))
        }
        ui.ToolbarButton("Heading 2", icon: .heading_2, priority: 16) {
            on press: set(asked, asked + 1).then(set(format_ask, "heading:2:{asked + 1}"))
        }
        ui.ToolbarButton("Heading 3", priority: 4) {
            on press: set(asked, asked + 1).then(set(format_ask, "heading:3:{asked + 1}"))
        }
        ui.ToolbarButton("Body text", icon: .text_cursor, priority: 14) {
            on press: set(asked, asked + 1).then(set(format_ask, "heading:0:{asked + 1}"))
        }
        ui.ToolbarButton("Text", icon: .palette, toggled: panel == "format", priority: 13) {
            on press: set(panel, if panel == "format" { "" } else { "format" })
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Insert table", icon: .table, priority: 12) {
            on press: insert_table(d)
        }
        ui.ToolbarButton("Insert image", icon: .image, priority: 11) {
            on press: file.choose(place_image(d), accept: ["image/png", "image/jpeg", "image/webp"])
        }
        ui.ToolbarButton("Insert hyperlink", icon: .link, priority: 10) {
            on press: set(link_open, true)
        }
        ui.ToolbarButton("Insert page break", icon: .minus, priority: 10) {
            on press: insert_page_break(d)
        }
        ui.ToolbarButton("Table of contents", icon: .list_tree, priority: 9) {
            on press: generate_toc(d)
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Styles", icon: .panel_right, toggled: panel == "styles", priority: 7) {
            on press: set(panel, if panel == "styles" { "" } else { "styles" })
        }
        // A comment on the words the person has selected: the thread beside the page says what
        // is said about the document, and what is written there is anchored where they are.
        ui.ToolbarButton(
            "Comment",
            icon: .message_square_plus,
            toggled: panel == "comments",
            priority: 8,
        ) {
            on press: set(panel, if panel == "comments" { "" } else { "comments" })
        }
        ui.ToolbarButton(
            "Review",
            icon: .message_square,
            toggled: panel == "review",
            dot: pending_changes > 0,
            priority: 6,
        ) {
            on press: set(panel, if panel == "review" { "" } else { "review" })
        }
        ui.ToolbarButton(
            "Projections",
            icon: .refresh,
            toggled: panel == "projections",
            dot: not d.projections.is_empty(),
            priority: 6,
        ) {
            on press: set(panel, if panel == "projections" { "" } else { "projections" })
        }
        ui.ToolbarButton("Ruler", icon: .ruler, toggled: ruler, priority: 5) {
            on press: set(ruler, not ruler)
        }
        ui.ToolbarButton("Outline", icon: .list_tree, toggled: outline, priority: 4) {
            on press: set(outline, not outline)
        }
        ui.ToolbarSeparator()
        // The page's size: smaller, larger, or the size its menu names.
        ui.ToolbarButton("Zoom out", icon: .zoom_out, priority: 3) {
            on press: set(zoom, (zoom * 0.8).clamp(0.4, 3.0))
        }
        ui.ToolbarButton("{zoom_percent(zoom)}%", priority: 2) {
            menu: {
                for step in zoom_steps() {
                    ui.MenuItem("{zoom_percent(step)}%", checked: zoom == step) {
                        on choose: set(zoom, step)
                    }
                }
            }
        }
        ui.ToolbarButton("Zoom in", icon: .zoom_in, priority: 1) {
            on press: set(zoom, (zoom * 1.25).clamp(0.4, 3.0))
        }
        ui.ToolbarSpacer()
    }
}

/// The File menu: a new page from a template, a file opened into the document, the document
/// saved back to the file it was opened from, and what it is written out as — Markdown, plain
/// text, HTML, Word, OpenDocument, rich text, EPUB or a PDF.
view file_menu(d: Document, panel: State<Text>) {
    state pending_template: Text = ""
    // A bar's action cell is a small control's square: the File menu keeps its glyph there and
    // its words as what a reader hears.
    ui.MenuButton("File", icon: .file_plus, role: .bar, size: .small) {
        ui.MenuItem("Open…", icon: .folder, key: "Ctrl+O") {
            on choose: file.choose(open_document(d), accept: opened_kinds(), edit: true)
        }
        if not is_preview(d) {
            // Save writes the document back to the file it was opened from, in that file's format; a
            // page that has never been a file asks where it goes, as Markdown, and is that file from
            // then on.
            ui.MenuItem("Save", icon: .hard_drive, key: "Ctrl+S") {
                on choose: if d.source == "" {
                    file.save(
                        export_document(d, saved_format(d)),
                        name: saved_name(d),
                        then: saved -> rebound(d, saved, saved_format(d)),
                    )
                } else { save(d) }
            }
            ui.MenuSeparator()
            ui.MenuItem("File projections…", icon: .link) {
                on choose: set(panel, "projections")
            }
            ui.MenuItem("Project as Word (.docx)", icon: .file_text) {
                on choose: project_to(d, "{file_name(d)}.docx").then(set(panel, "projections"))
            }
            ui.MenuItem("Project as OpenDocument (.odt)", icon: .file_text) {
                on choose: project_to(d, "{file_name(d)}.odt").then(set(panel, "projections"))
            }
            ui.MenuSeparator()
            ui.MenuItem("Save as Markdown…", icon: .download) {
                on choose: file.save(
                    export_content(d),
                    name: "{file_name(d)}.md",
                    then: saved -> rebound(d, saved, "md"),
                )
            }
            ui.MenuItem("Save as plain text…", icon: .download) {
                on choose: file.save(
                    export_text(d),
                    name: "{file_name(d)}.txt",
                    then: saved -> rebound(d, saved, "txt"),
                )
            }
            ui.MenuItem("Export as HTML…", icon: .download) {
                on choose: file.save(
                    export_html(d),
                    name: "{file_name(d)}.html",
                    then: saved -> rebound(d, saved, "html"),
                )
            }
            ui.MenuItem("Save as Word (.docx)…", icon: .download) {
                on choose: file.save(
                    export_document(d, "docx"),
                    name: "{file_name(d)}.docx",
                    then: saved -> rebound(d, saved, "docx"),
                )
            }
            ui.MenuItem("Save as OpenDocument (.odt)…", icon: .download) {
                on choose: file.save(
                    export_document(d, "odt"),
                    name: "{file_name(d)}.odt",
                    then: saved -> rebound(d, saved, "odt"),
                )
            }
            ui.MenuItem("Save as rich text (.rtf)…", icon: .download) {
                on choose: file.save(
                    export_document(d, "rtf"),
                    name: "{file_name(d)}.rtf",
                    then: saved -> rebound(d, saved, "rtf"),
                )
            }
            ui.MenuItem("Save as EPUB…", icon: .download) {
                on choose: file.save(export_document(d, "epub"), name: "{file_name(d)}.epub")
            }
            ui.MenuItem("Export as PDF…", icon: .download) {
                on choose: file.save(export_document(d, "pdf"), name: "{file_name(d)}.pdf")
            }
            ui.MenuSeparator()
        }
        ui.MenuItem("Start from a letter", icon: .file_text) {
            on choose: if d.body.text.trim() == "" {
                new_document(d, "letter")
            } else { set(pending_template, "letter") }
        }
        ui.MenuItem("Start from a report", icon: .file_text) {
            on choose: if d.body.text.trim() == "" {
                new_document(d, "report")
            } else { set(pending_template, "report") }
        }
        ui.MenuItem("Start from a résumé", icon: .file_text) {
            on choose: if d.body.text.trim() == "" {
                new_document(d, "resume")
            } else { set(pending_template, "resume") }
        }
        ui.MenuItem("Start from meeting notes", icon: .file_text) {
            on choose: if d.body.text.trim() == "" {
                new_document(d, "meeting-notes")
            } else { set(pending_template, "meeting-notes") }
        }
        ui.MenuItem("Start from a proposal", icon: .file_text) {
            on choose: if d.body.text.trim() == "" {
                new_document(d, "proposal")
            } else { set(pending_template, "proposal") }
        }
    }
    if pending_template != "" {
        ui.ModalDialog(
            title: "Replace this document?",
            open: true,
            primary: "Replace",
            secondary: "Cancel",
            icon: .file_text,
        ) {
            on act_primary: new_document(d, pending_template).then(set(pending_template, ""))
            on act_secondary: set(pending_template, "")
            on dismiss: set(pending_template, "")
            text("Undo brings the current document back.", role: .caption, secondary: true)
        }
    }
}

/// The band over the page while the ruler is on: the margins the page writes between, each set
/// where it stands, and the page's paper.
template view ruler_band(d: Document, format_ask: State<Option<Text>>, asked: State<Int>) {
    let page_width = paper_width_pt(d.paper)
    let text_width = (page_width - d.margin_left - d.margin_right).max(72.0).round()
    stack(gap: .related, padding: .related) {
        row(gap: .group, align: .center, wrap: true) {
            row(gap: .tight, align: .center, wrap: true) {
                text("Margins (pt)", role: .caption, secondary: true)
                ui.NumberInput(bind: d.margin_left, label: "Left", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_top, label: "Top", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_right, label: "Right", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_bottom, label: "Bottom", min: 0.0, max: 288.0)
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Presets", role: .caption, secondary: true)
                ui.Chip("Narrow", selected: d.margin_left == 36.0 and d.margin_right == 36.0) {
                    on press: set_page_margins(d, 36.0, 36.0, 36.0, 36.0)
                }
                ui.Chip("Normal", selected: d.margin_left == 72.0 and d.margin_right == 72.0) {
                    on press: set_page_margins(d, 72.0, 72.0, 72.0, 72.0)
                }
                ui.Chip("Wide", selected: d.margin_left == 108.0 and d.margin_right == 108.0) {
                    on press: set_page_margins(d, 72.0, 108.0, 72.0, 108.0)
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Paper", role: .caption, secondary: true)
                ui.Chip("A4", selected: d.paper == "A4") {
                    on press: set_paper(d, "A4")
                }
                ui.Chip("Letter", selected: d.paper == "Letter") {
                    on press: set_paper(d, "Letter")
                }
                ui.Chip("Legal", selected: d.paper == "Legal") {
                    on press: set_paper(d, "Legal")
                }
                text("{page_width.round()} pt", role: .caption, secondary: true)
                text("{text_width} pt text", role: .caption, secondary: true)
            }
        }
        row(gap: .group, align: .center, wrap: true) {
            row(gap: .tight, align: .center, wrap: true) {
                text("Paragraph", role: .caption, secondary: true)
                ui.Chip("Body") {
                    on press: set(asked, asked + 1).then(set(format_ask, "heading:0:{asked + 1}"))
                }
                ui.Chip("Heading 1") {
                    on press: set(asked, asked + 1).then(set(format_ask, "heading:1:{asked + 1}"))
                }
                ui.Chip("Heading 2") {
                    on press: set(asked, asked + 1).then(set(format_ask, "heading:2:{asked + 1}"))
                }
                ui.Chip("Heading 3") {
                    on press: set(asked, asked + 1).then(set(format_ask, "heading:3:{asked + 1}"))
                }
                ui.Chip("Bulleted") {
                    on press: set(asked, asked + 1).then(set(format_ask, "bullets:{asked + 1}"))
                }
                ui.Chip("Numbered") {
                    on press: set(asked, asked + 1).then(set(format_ask, "numbers:{asked + 1}"))
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Align", role: .caption, secondary: true)
                ui.Chip("Left") {
                    on press: set(asked, asked + 1).then(set(format_ask, "align:left:{asked + 1}"))
                }
                ui.Chip("Centre") {
                    on press: set(asked, asked + 1)
                        .then(set(format_ask, "align:center:{asked + 1}"))
                }
                ui.Chip("Right") {
                    on press: set(asked, asked + 1).then(set(format_ask, "align:right:{asked + 1}"))
                }
                ui.Chip("Justified") {
                    on press: set(asked, asked + 1)
                        .then(set(format_ask, "align:justify:{asked + 1}"))
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Indent", role: .caption, secondary: true)
                for step in indent_steps() {
                    ui.Chip("{step}") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "indent:{step}:{asked + 1}"),
                            )
                    }
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Spacing", role: .caption, secondary: true)
                for step in line_spacings() {
                    ui.Chip("{step}×") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "spacing:{step}:{asked + 1}"),
                            )
                    }
                }
            }
        }
    }
}

/// Paper width in PostScript points for the ruler readout.
fn paper_width_pt(paper: Text) -> Float {
    if paper == "Letter" or paper == "Legal" { 612.0 } else { 595.0 }
}

/// Indent stops offered on the ruler, in points.
fn indent_steps() -> List<Int> {
    [0, 12, 24, 36, 48, 72]
}

/// One recorded change's stamp, as the mark that carries it says: who made the change and when.
type ChangeStamp {
    author: Text
    date: Text
}

/// What one recorded change did, read by its place among the ids the changes were reported with.
fn change_kind(ids: List<Text>, kinds: List<Int>, id: Text) -> Text {
    let at = ids.index_of(id) ?? 0
    if (kinds.at(at) ?? 0) == 1 { "Deleted" } else { "Inserted" }
}

/// The words one recorded change covers, quoted: read by its place among the ids the changes
/// were reported with.
fn change_quote(ids: List<Text>, words: List<Text>, id: Text) -> Text {
    words.at(ids.index_of(id) ?? 0) ?? ""
}

/// Who made one recorded change, as its stamp names them: empty for a change whose stamp names
/// nobody, or one no stamp is found for.
fn change_author(id: Text) -> Text {
    match json.decode<ChangeStamp>(id) {
        .ok(stamp) => stamp.author,
        .err(_) => "",
    }
}

/// How the page shows its recorded changes, as the review panel names the choice.
fn markup_name(markup: Text) -> Text {
    if markup == "none" {
        "No markup"
    } else if markup == "simple" { "Simple markup" } else { "All markup" }
}

/// The ways the page shows its recorded changes, as the review panel offers them.
fn markup_choices() -> List<Text> {
    ["all", "simple", "none"]
}

/// The steps a paragraph's indent and spacing are set in, in points: none, then the widths a
/// writer moves text by.
fn steps() -> List<Int> {
    [0, 6, 12, 18, 24]
}

/// The line spacings a paragraph is set to, as the panel names them: the document's own, then
/// the multiples of it a writer sets rows apart by.
fn line_spacings() -> List<Text> {
    ["1", "1.15", "1.5", "2"]
}

/// The panel beside the page: the page's setup, the words' own look, or the review of what
/// others proposed.
template view side_panel(
    d: Document,
    format_ask: State<Option<Text>>,
    asked: State<Int>,
    panel: State<Text>,
    change_ids: List<Text>,
    change_kinds: List<Int>,
    change_words: List<Text>,
    markup: State<Text>,
    comment_draft: State<RichText>,
    comment_open: Text,
    comment_at: Text,
    comment_start: Int,
    comment_end: Int,
) {
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .related) {
            row(gap: .tight, align: .center) {
                text(panel_name(panel), role: .heading)
                spacer()
                ui.Button("Close", icon: .x, icon_only: true, role: .plain) {
                    on press: set(panel, "")
                }
            }
            if panel == "styles" {
                page_setup(d, format_ask, asked)
            } else if panel == "format" {
                text_format(format_ask, asked)
            } else if panel == "comments" {
                if not brought_comments(d).is_empty() {
                    section("From the file") {
                        for c in brought_comments(d) {
                            stack(gap: .tight) {
                                text("{c.author} · {c.date}", role: .caption, secondary: true)
                                text(c.text, role: .body)
                            }
                        }
                    }
                }
                if not is_preview(d) {
                    discussion.thread_where(
                        d,
                        comment_draft,
                        comment_on(d, comment_draft, comment_at, comment_start, comment_end),
                        open: comment_open,
                    )
                }
            } else if panel == "projections" {
                projections_panel(d)
            } else {
                review_panel(d, change_ids, change_kinds, change_words, markup)
            }
        }
    }
}

/// What the panel beside the page is called.
fn panel_name(panel: Text) -> Text {
    if panel == "styles" {
        "Page setup"
    } else if panel == "format" {
        "Text"
    } else if panel == "comments" {
        "Comments"
    } else if panel == "projections" { "File projections" } else { "Review" }
}

/// Manages live bidirectional `.docx` / `.odt` file projections for `d`.
view projections_panel(d: Document) {
    state new_path: Text = ""
    state import_path: Text = ""
    stack(gap: .group) {
        text(
            "Keep this document projected as a live .docx or .odt file in your workspace. Edits here push to the file, and external edits in Word or LibreOffice pull back with full history.",
            role: .caption,
            secondary: true,
        )
        section("Add projection") {
            stack(gap: .related) {
                ui.TextInput(bind: new_path, placeholder: "{file_name(d)}.docx") {
                    on submit(typed: Text): project_to(d, typed).then(set(new_path, ""))
                }
                row(gap: .tight, wrap: true) {
                    ui.Button("Project .docx", icon: .link, role: .primary, size: .small) {
                        on press: project_to(
                                d,
                                if new_path.trim() == "" {
                                    "{file_name(d)}.docx"
                                } else { new_path.trim() },
                            )
                            .then(set(new_path, ""))
                    }
                    ui.Button("Project .odt", icon: .link, size: .small) {
                        on press: project_to(
                                d,
                                if new_path.trim() == "" {
                                    "{file_name(d)}.odt"
                                } else { new_path.trim() },
                            )
                            .then(set(new_path, ""))
                    }
                }
            }
        }
        section("Active projections") {
            if d.projections.is_empty() {
                ui.EmptyState(
                    "No active projections",
                    message: "Project this document as .docx or .odt above.",
                    icon: .link,
                    inline: true,
                )
            } else {
                stack(gap: .related) {
                    for p in d.projections {
                        ui.Card(title: p.path) {
                            stack(gap: .tight) {
                                row(gap: .tight, align: .center, wrap: true) {
                                    ui.Badge(p.format.upper(), tone: .neutral)
                                    ui.Badge(
                                        if p.state == "conflict" {
                                            "Conflict"
                                        } else if p.state == "error" {
                                            "Error"
                                        } else if p.state == "pulled" {
                                            "Pulled"
                                        } else { "Synced" },
                                        tone: if p.state == "conflict" {
                                            .warning
                                        } else if p.state == "error" { .danger } else { .success },
                                    )
                                }
                                if p.detail != "" {
                                    text(p.detail, role: .caption, secondary: true)
                                }
                                ui.Toggle(shown: p.auto_sync, label: "Auto-sync") {
                                    on check(on): set_projection_auto_sync(p, on)
                                }
                                row(gap: .tight, wrap: true) {
                                    ui.Button("Sync", icon: .refresh, size: .small) {
                                        on press: sync_projection(d, p)
                                    }
                                    ui.Button("Push", icon: .upload, size: .small, role: .plain) {
                                        on press: push_projection(d, p)
                                    }
                                    if p.format != "pdf" {
                                        ui.Button(
                                            "Pull",
                                            icon: .download,
                                            size: .small,
                                            role: .plain,
                                        ) {
                                            on press: pull_projection(d, p)
                                        }
                                    }
                                    ui.Button("Stop", icon: .unlink, size: .small, role: .plain) {
                                        on press: remove_projection(d, p)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        section("Import and link file") {
            stack(gap: .related) {
                ui.TextInput(bind: import_path, placeholder: "Path to .docx or .odt in workspace") {
                    on submit(typed: Text): import_from_path(d, typed, link_projection: true)
                        .then(set(import_path, ""))
                }
                ui.Button("Import & link", icon: .file_plus, size: .small) {
                    on press: import_from_path(d, import_path, link_projection: true)
                        .then(set(import_path, ""))
                }
            }
        }
    }
}

/// The words' own look, as the toolbar's commands set it: the face, the size, the ink and the
/// band behind it. A person selects words and presses one; with nothing selected it is the look
/// the words they type next take.
view text_format(format_ask: State<Option<Text>>, asked: State<Int>) {
    stack(gap: .group) {
        section("Face") {
            row(gap: .tight, wrap: true) {
                ui.Chip("Sans") {
                    on press: set(asked, asked + 1).then(set(format_ask, "font:sans:{asked + 1}"))
                }
                ui.Chip("Serif") {
                    on press: set(asked, asked + 1).then(set(format_ask, "font:serif:{asked + 1}"))
                }
                ui.Chip("Mono") {
                    on press: set(asked, asked + 1).then(set(format_ask, "font:mono:{asked + 1}"))
                }
            }
        }
        section("Size") {
            row(gap: .tight, wrap: true) {
                for size in sizes() {
                    ui.Chip("{size}") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "size:{size}:{asked + 1}"),
                            )
                    }
                }
            }
        }
        section("Text colour") {
            ui.ColorSwatchPicker(swatches: text_colors(), columns: 6, label: "Text colour") {
                on change(index): set(asked, asked + 1)
                    .then(
                        set(format_ask, "color:{color_at(text_colors(), index)}:{asked + 1}"),
                    )
            }
        }
        section("Highlight") {
            ui.ColorSwatchPicker(swatches: highlight_colors(), columns: 6, label: "Highlight") {
                on change(index): set(asked, asked + 1)
                    .then(
                        set(
                            format_ask,
                            "highlight:{color_at(highlight_colors(), index)}:{asked + 1}",
                        ),
                    )
            }
        }
        // A picture the caret stands in: its size, which way it faces, how much of it shows and
        // how it sits among the words.
        section("Picture") {
            text("With the caret in a picture, these change it.", role: .caption, secondary: true)
            row(gap: .tight, wrap: true) {
                ui.Chip("Smaller") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:size:down:{asked + 1}"),
                        )
                }
                ui.Chip("Larger") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:size:up:{asked + 1}"),
                        )
                }
                ui.Chip("Flip horizontally") {
                    on press: set(asked, asked + 1)
                        .then(set(format_ask, "picture:flip:h:{asked + 1}"))
                }
                ui.Chip("Flip vertically") {
                    on press: set(asked, asked + 1)
                        .then(set(format_ask, "picture:flip:v:{asked + 1}"))
                }
            }
            row(gap: .tight, wrap: true) {
                ui.Chip("Crop") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:crop:in:{asked + 1}"),
                        )
                }
                ui.Chip("Show it all again") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:crop:reset:{asked + 1}"),
                        )
                }
            }
            row(gap: .tight, wrap: true) {
                text("Placement", role: .caption, secondary: true)
                ui.Chip("In line") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:place:inline:{asked + 1}"),
                        )
                }
                ui.Chip("Free") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:place:free:{asked + 1}"),
                        )
                }
            }
            row(gap: .tight, wrap: true) {
                text("Text wraps", role: .caption, secondary: true)
                ui.Chip("None") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:wrap:none:{asked + 1}"),
                        )
                }
                ui.Chip("Left") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:wrap:left:{asked + 1}"),
                        )
                }
                ui.Chip("Right") {
                    on press: set(asked, asked + 1)
                        .then(
                            set(format_ask, "picture:wrap:right:{asked + 1}"),
                        )
                }
            }
        }
    }
}

/// The sizes a person sets a run to, in points.
fn sizes() -> List<Int> {
    [8, 9, 10, 11, 12, 14, 16, 18, 24, 36, 48]
}

/// The inks a person sets words to: the page's own black and greys, then the colours that read
/// as a note, a link, a correction and a mark. A style's ink is one of the same.
fn text_colors() -> List<Text> {
    style_inks()
}

/// The bands a person marks words with, pale enough that the words still read.
fn highlight_colors() -> List<Text> {
    ["#fff8c5", "#ddf4ff", "#dafbe1", "#ffebe9", "#fbefff", "#ffe0c2", "#e6e6e6", "#ffffff"]
}

/// The colour at `index` of `colors`, and the page's ink when there is none.
fn color_at(colors: List<Text>, index: Int) -> Text {
    colors.at(index) ?? "#1f2328"
}

/// How the page is set up: its paper, its margins, the paragraph styles a person may give a
/// block, and what the document was started as.
view page_setup(d: Document, format_ask: State<Option<Text>>, asked: State<Int>) {
    stack(gap: .group) {
        section("Paper") {
            row(gap: .tight, wrap: true) {
                ui.Chip("A4", selected: d.paper == "A4") {
                    on press: set_paper(d, "A4")
                }
                ui.Chip("Letter", selected: d.paper == "Letter") {
                    on press: set_paper(d, "Letter")
                }
                ui.Chip("Legal", selected: d.paper == "Legal") {
                    on press: set_paper(d, "Legal")
                }
            }
        }
        section("Margins") {
            stack(gap: .tight) {
                ui.NumberInput(bind: d.margin_top, label: "Top", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_right, label: "Right", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_bottom, label: "Bottom", min: 0.0, max: 288.0)
                ui.NumberInput(bind: d.margin_left, label: "Left", min: 0.0, max: 288.0)
            }
        }
        section("Spelling") {
            row(gap: .related, align: .center) {
                text("Check spelling in this document", role: .body)
                spacer()
                ui.Toggle(bind: d.spelling, accessible_name: "Check spelling in this document")
            }
            row(gap: .related, align: .center) {
                text("Dictionary", role: .caption, secondary: true)
                ui.MenuButton(dictionary_name(d.spell_language), icon: .spell_check) {
                    ui.MenuItem("Your own language", checked: d.spell_language == "") {
                        on choose: set_proofing(d, language: "")
                    }
                    for name in dictionaries() {
                        ui.MenuItem(name, checked: d.spell_language == name) {
                            on choose: set_proofing(d, language: name)
                        }
                    }
                }
            }
        }
        section("Header and footer") {
            stack(gap: .tight) {
                ui.TextInput(bind: d.header, placeholder: "Header: the document's title")
                ui.TextInput(bind: d.footer, placeholder: "Footer, before the page number")
                text(
                    "Each page's top margin carries the header, and its foot the footer and the page number.",
                    role: .caption,
                    secondary: true,
                )
            }
        }
        section("Paragraph") {
            row(gap: .tight, wrap: true) {
                text("Before", role: .caption, secondary: true)
                for step in steps() {
                    ui.Chip("{step}") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "before:{step}:{asked + 1}"),
                            )
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                text("After", role: .caption, secondary: true)
                for step in steps() {
                    ui.Chip("{step}") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "after:{step}:{asked + 1}"),
                            )
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                text("Line spacing", role: .caption, secondary: true)
                for step in line_spacings() {
                    ui.Chip("{step}") {
                        on press: set(asked, asked + 1)
                            .then(
                                set(format_ask, "spacing:{step}:{asked + 1}"),
                            )
                    }
                }
            }
        }
        style_sheet(d, format_ask, asked)
        section("Set up") {
            text("Started as a {d.started} page.", role: .caption, secondary: true)
            text(
                "The page's margins and paper are the document's own, on every device.",
                role: .caption,
                secondary: true,
            )
        }
    }
}

/// The document's named styles: pressing one sets the paragraph the caret is in in it and chooses
/// it here, where its face, size, weight, ink, alignment and spacing are set, and every paragraph
/// set in it follows. A new style starts from the one chosen; one the document made can be
/// duplicated and deleted.
view style_sheet(d: Document, format_ask: State<Option<Text>>, asked: State<Int>) {
    state chosen: Text = "Body"
    state draft: Text = ""
    section("Styles") {
        stack(gap: .tight) {
            row(gap: .tight, wrap: true) {
                for name in d.body.style_names() {
                    ui.Chip(name, selected: name == chosen) {
                        on press: set(chosen, name)
                            .then(set(asked, asked + 1))
                            .then(
                                set(format_ask, "style:{name}:{asked + 1}"),
                            )
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                text("Face", role: .caption, secondary: true)
                for face in ["sans", "serif", "mono"] {
                    ui.Chip(
                        face_name(face),
                        selected: d.body.style_look(style: chosen, key: "font") == face,
                    ) {
                        on press: set_style_look(d, chosen, font: .some(face))
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                text("Size", role: .caption, secondary: true)
                for size in style_sizes() {
                    ui.Chip(
                        "{size.round()} pt",
                        selected: d.body.style_look(style: chosen, key: "size")
                            == "{size.round()}",
                    ) {
                        on press: set_style_look(d, chosen, size: .some(size))
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                ui.Chip("Bold", selected: d.body.style_look(style: chosen, key: "bold") == "true") {
                    on press: set_style_look(
                        d,
                        chosen,
                        bold: .some(d.body.style_look(style: chosen, key: "bold") != "true"),
                    )
                }
                ui.Chip(
                    "Italic",
                    selected: d.body.style_look(style: chosen, key: "italic") == "true",
                ) {
                    on press: set_style_look(
                        d,
                        chosen,
                        italic: .some(d.body.style_look(style: chosen, key: "italic") != "true"),
                    )
                }
                for side in ["left", "center", "right", "justify"] {
                    ui.Chip(
                        align_name(side),
                        selected: d.body.style_look(style: chosen, key: "align") == side,
                    ) {
                        on press: set_style_look(d, chosen, align: .some(side))
                    }
                }
            }
            ui.ColorSwatchPicker(
                swatches: text_colors(),
                columns: 8,
                selected: text_colors().index_of(d.body.style_look(style: chosen, key: "color")),
                label: "Style colour",
            ) {
                on change(index): set_style_ink(d, chosen, index)
            }
            row(gap: .tight, wrap: true) {
                text("After", role: .caption, secondary: true)
                for step in steps() {
                    ui.Chip("{step}") {
                        on press: set_style_look(d, chosen, after: .some(step.to_float()))
                    }
                }
            }
            row(gap: .tight, align: .center) {
                ui.TextInput(bind: draft, placeholder: "A new style's name", fill)
                ui.Button("New style", icon: .plus) {
                    on press: new_style(d, draft, chosen)
                        .then(set(chosen, draft.trim()))
                        .then(set(draft, ""))
                }
            }
            row(gap: .tight, wrap: true) {
                ui.Button("Duplicate", icon: .copy, role: .plain) {
                    on press: duplicate_style(d, chosen).then(set(chosen, "{chosen} copy"))
                }
                if not built_in_styles().contains(chosen) {
                    ui.Button("Delete", icon: .trash, role: .destructive) {
                        on press: delete_style(d, chosen).then(set(chosen, "Body"))
                    }
                }
            }
        }
    }
}

/// The dictionary a document is checked against, as its page names it: the language tag, or the
/// person's own language when it names none.
fn dictionary_name(language: Text) -> Text {
    if language == "" { "Your own language" } else { language }
}

/// A face as the style panel names it.
fn face_name(face: Text) -> Text {
    if face == "serif" { "Serif" } else if face == "mono" { "Mono" } else { "Sans" }
}

/// An alignment as the style panel names it.
fn align_name(side: Text) -> Text {
    if side == "center" {
        "Centre"
    } else if side == "right" { "Right" } else if side == "justify" { "Justified" } else { "Left" }
}

/// The sizes a style is set to, in points.
fn style_sizes() -> List<Float> {
    [10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0, 32.0]
}

/// What others suggested for the document: every recorded change a person accepts or rejects, the
/// choice of how the page shows them, and whether the page goes on recording.
view review_panel(
    d: Document,
    change_ids: List<Text>,
    change_kinds: List<Int>,
    change_words: List<Text>,
    markup: State<Text>,
) {
    stack(gap: .group) {
        section("Tracked changes") {
            ui.Toggle(shown: d.record_changes, label: "Record changes") {
                on check(on): set_recording(d, on)
            }
            row(gap: .related, align: .center) {
                text("Show", role: .caption, secondary: true)
                spacer()
                ui.MenuButton(markup_name(markup), icon: .eye) {
                    for choice in markup_choices() {
                        ui.MenuItem(markup_name(choice), checked: markup == choice) {
                            on choose: set(markup, choice)
                        }
                    }
                }
            }
            if change_ids.is_empty() {
                text("No changes stand in the words.", role: .caption, secondary: true)
            }
            // One change to a row: who made it and what it did, then its answers. The answers
            // keep together on their own line, so a long quote never leaves one of the pair behind.
            for id in change_ids {
                stack(gap: .tight) {
                    row(gap: .tight, wrap: true) {
                        if change_author(id) != "" {
                            text(change_author(id), role: .caption)
                        }
                        text(
                            "{change_kind(change_ids, change_kinds, id)} {std.quote(change_quote(change_ids, change_words, id))}",
                            role: .caption,
                            secondary: true,
                        )
                    }
                    row(gap: .tight) {
                        spacer()
                        ui.Button("Accept", role: .plain, size: .small) {
                            on press: accept_change(d, id)
                        }
                        ui.Button("Reject", role: .plain, size: .small) {
                            on press: reject_change(d, id)
                        }
                    }
                }
            }
            if not change_ids.is_empty() {
                row(gap: .tight, wrap: true) {
                    ui.Button("Accept all changes", icon: .check) {
                        on press: accept_change(d)
                    }
                    ui.Button("Reject all changes", icon: .x) {
                        on press: reject_change(d)
                    }
                }
            }
        }
        std.suggestions(d)
        text(
            "A person or agent that suggests a change to the words leaves it here until you answer it.",
            role: .caption,
            secondary: true,
        )
    }
}

/// What stands under the page: how much the document says, estimated reading time, which sheet
/// of how many the person is on, active review status, paper size, and interactive zoom control.
view status_band(
    d: Document,
    page_shown: Int,
    page_count: Int,
    zoom: State<Float>,
    pending_changes: Int,
    panel: State<Text>,
) {
    let words = d.body.text.words()
    let read_mins = if words <= 0 { 0 } else { (words + 199) / 200 }
    row(gap: .related, align: .center, padding: .related, wrap: true) {
        text("{words} words", role: .caption, secondary: true)
        if not space.compact {
            text("·", role: .caption, secondary: true)
            text("{d.body.text.len()} characters", role: .caption, secondary: true)
            if words > 0 {
                text("·", role: .caption, secondary: true)
                text(
                    if words < 200 { "< 1 min read" } else { "{read_mins} min read" },
                    role: .caption,
                    secondary: true,
                )
            }
        }
        if page_count > 0 {
            text("·", role: .caption, secondary: true)
            if page_shown > 0 {
                text("Page {page_shown} of {page_count}", role: .caption, secondary: true)
            } else {
                text("{page_count} pages", role: .caption, secondary: true)
            }
        }
        if pending_changes > 0 {
            text("·", role: .caption, secondary: true)
            text("{pending_changes} changes", role: .caption, secondary: true)
        }
        if not space.compact {
            text("·", role: .caption, secondary: true)
            text(d.paper, role: .caption, secondary: true)
        }
        if not space.compact and not d.projections.is_empty() {
            text("·", role: .caption, secondary: true)
            ui.Button(
                if d.projections.len() == 1 {
                    "Projected: {d.projections.first()?.format ?? "file"}"
                } else { "{d.projections.len()} projections" },
                icon: .link,
                role: .plain,
                size: .small,
            ) {
                on press: set(panel, if panel == "projections" { "" } else { "projections" })
            }
        }
        spacer()
        row(gap: .tight, align: .center) {
            ui.Button("Zoom out", icon: .zoom_out, icon_only: true, role: .plain, size: .small) {
                on press: set(zoom, (zoom * 0.8).clamp(0.4, 3.0))
            }
            text("{zoom_percent(zoom)}%", role: .caption, secondary: true)
            ui.Button("Zoom in", icon: .zoom_in, icon_only: true, role: .plain, size: .small) {
                on press: set(zoom, (zoom * 1.25).clamp(0.4, 3.0))
            }
        }
    }
}

/// A zoom as the person reads it, in percent.
fn zoom_percent(zoom: Float) -> Int {
    (zoom * 100.0).round()
}

/// The zooms the page's menu offers, the size it is set at counted once.
fn zoom_steps() -> List<Float> {
    [0.5, 0.75, 1.0, 1.25, 1.5, 2.0]
}

/// Where `words` stand in the document, as the page asks it to show them: the place of the
/// paragraph holding them, counted from the top at 0, then a count that changes with each ask,
/// so the same words asked for again show again. Nothing when the document holds no such words.
fn words_place(d: Document, words: Text, asked: Int) -> Option<Text> {
    if words.trim() == "" {
        .none
    } else {
        let lines = markdown_of(d).split("\n")
        if let line = lines.find(l -> l.lower().contains(words.lower())) {
            .some("¶{lines.index_of(line) ?? 0}:{asked + 1}")
        } else { .none }
    }
}
