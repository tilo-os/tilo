/// A Typst document with headings, source, and a typeset page.
scenario "a typeset report" {
    let lib = root Library
    let doc = lib.documents.insert(
        Document(
            name: "Quarterly Report.typ",
            source: "= Quarterly Architecture Report\n\n== Summary\nTilo's shared workspace engine reduces sync latency across devices.\n\n== Benchmarks\n- Cold start: 78 ms\n- Incremental layout: 4.2 ms\n",
            typeset: "= Quarterly Architecture Report\n\n== Summary\nTilo's shared workspace engine reduces sync latency across devices.\n\n== Benchmarks\n- Cold start: 78 ms\n- Incremental layout: 4.2 ms\n",
            typesets: true,
            took_ms: 18,
            showing: "split",
        ),
    )
    doc.headings.insert(Heading(title: "Quarterly Architecture Report", line: 1, level: 1))
    doc.headings.insert(Heading(title: "Summary", line: 3, level: 2))
    doc.headings.insert(Heading(title: "Benchmarks", line: 6, level: 2))
    doc.pages.insert(Page(width: 595.0, height: 842.0, look: "page-1"))
    doc.problems.insert(
        Problem(
            severity: .warning,
            message: "Unused binding `draft_banner`",
            line: 2,
            column: 5,
            end_line: 2,
            end_column: 17,
            hints: ["Remove the binding or reference it in the header."],
        ),
    )
    lib.documents.insert(
        Document(
            name: "Field Notes.typ",
            source: "= Field Notes\n\nNotes from the Amsterdam harbor survey.\n",
            typesets: true,
            took_ms: 9,
        ),
    )
}
