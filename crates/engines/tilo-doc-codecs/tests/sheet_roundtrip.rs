//! Real-path spreadsheet round-trip, security, and performance tests over genuine
//! `.xlsx`/`.ods` packages (built here as complete OOXML/ODF ZIPs — the same bytes
//! Excel/LibreOffice write). Each is parsed into the `qdoc` CRDT [`Workbook`]
//! model, serialized back, and reopened — proving the model is the source of truth
//! and that **formulas are preserved, not flattened to their cached value**.

use std::fmt::Write as _;
use std::io::{Cursor, Read, Write};
use tilo_doc::sheet::snapshot::CellType;
use tilo_doc::{CellInput, CellView, Workbook, WorkbookSnapshot};
use tilo_doc_codecs::{OdsCodec, SheetProvider, XlsxCodec};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        let options = if *name == "mimetype" {
            opts.compression_method(CompressionMethod::Stored)
        } else {
            opts
        };
        zw.start_file(*name, options).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn imp(codec: &dyn SheetProvider, bytes: &[u8]) -> Workbook {
    let mut wb = Workbook::new();
    codec
        .import(bytes, &mut wb)
        .expect("import into workbook model");
    wb
}

fn sample_xlsx() -> Vec<u8> {
    let content_types = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#.to_vec();
    let root_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec();
    let workbook = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/><sheet name="Data" sheetId="2" r:id="rId2"/></sheets></workbook>"#.to_vec();
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#.to_vec();
    let sheet1 = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>10</v></c><c r="B1" t="inlineStr"><is><t>Hello</t></is></c></row><row r="2"><c r="A2"><f>A1*2</f><v>20</v></c></row></sheetData></worksheet>"#.to_vec();
    let sheet2 = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c><c r="C1"><f>B1+1</f><v>43</v></c></row></sheetData></worksheet>"#.to_vec();
    let sst = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1" uniqueCount="1"><si><t>Region</t></si></sst>"#.to_vec();
    zip_of(&[
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", wb_rels),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", sheet2),
        ("xl/sharedStrings.xml", sst),
    ])
}

fn sample_ods() -> Vec<u8> {
    let content = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet><table:table table:name="Budget"><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell office:value-type="float" office:value="10"><text:p>10</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p>Hello</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell office:value-type="float" office:value="20" table:formula="of:=[.A1]*2"><text:p>20</text:p></table:table-cell></table:table-row></table:table><table:table table:name="Data"><table:table-row><table:table-cell office:value-type="string"><text:p>Region</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="42"><text:p>42</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="43" table:formula="of:=[.B1]+1"><text:p>43</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#.to_vec();
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#.to_vec();
    zip_of(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
        ),
        ("content.xml", content),
        ("META-INF/manifest.xml", manifest),
    ])
}

/// The invariant both fixtures encode: two sheets (Budget, Data), a number, an
/// inline/plain string, and TWO formulas whose sources survive verbatim.
fn assert_sample(snap: &WorkbookSnapshot, fmt: &str, a2_formula: &str, formula_c1: &str) {
    let names: Vec<&str> = snap.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["Budget", "Data"],
        "{fmt}: two sheets in tab order"
    );

    let budget = snap.sheet_by_name("Budget").unwrap();
    let a1 = budget
        .cell("A1")
        .unwrap_or_else(|| panic!("{fmt}: Budget!A1 missing"));
    assert_eq!(
        (a1.value.as_str(), a1.cell_type),
        ("10", CellType::Number),
        "{fmt}: A1 number"
    );
    let b1 = budget.cell("B1").unwrap();
    assert_eq!(
        (b1.value.as_str(), b1.cell_type),
        ("Hello", CellType::Text),
        "{fmt}: B1 string"
    );
    let a2 = budget.cell("A2").unwrap();
    assert_eq!(
        a2.formula.as_deref(),
        Some(a2_formula),
        "{fmt}: A2 formula preserved (not flattened)"
    );
    assert_eq!(a2.value, "20", "{fmt}: A2 cached result");

    let data = snap.sheet_by_name("Data").unwrap();
    assert_eq!(
        data.cell("A1").unwrap().value,
        "Region",
        "{fmt}: Data!A1 (shared) string"
    );
    assert_eq!(
        data.cell("B1").unwrap().value,
        "42",
        "{fmt}: Data!B1 number"
    );
    assert_eq!(
        data.cell("C1").unwrap().formula.as_deref(),
        Some(formula_c1),
        "{fmt}: Data!C1 formula preserved"
    );
}

#[allow(
    clippy::too_many_lines,
    reason = "each phase keeps one former test's body verbatim"
)]
fn real_spreadsheets_parse_roundtrip_and_edit_as_crdt() {
    {
        let wb = imp(&XlsxCodec, &sample_xlsx());
        assert_sample(&wb.materialize(), "xlsx", "A1*2", "B1+1");
    }
    {
        let wb = imp(&OdsCodec, &sample_ods());
        assert_sample(&wb.materialize(), "ods", "of:=[.A1]*2", "of:=[.B1]+1");
    }
    {
        let wb = imp(&XlsxCodec, &sample_xlsx());
        let out = XlsxCodec.export(&wb).expect("export xlsx");
        let reopened = imp(&XlsxCodec, &out);
        assert_sample(&reopened.materialize(), "xlsx-reopened", "A1*2", "B1+1");
    }
    {
        let wb = imp(&OdsCodec, &sample_ods());
        let out = OdsCodec.export(&wb).expect("export ods");
        let reopened = imp(&OdsCodec, &out);
        assert_sample(
            &reopened.materialize(),
            "ods-reopened",
            "of:=[.A1]*2",
            "of:=[.B1]+1",
        );
    }
    {
        let mut wb = imp(&XlsxCodec, &sample_xlsx());
        let budget = wb.sheet_ids_in_order()[0].clone();
        wb.set_cell(&budget, "A1", CellInput::number("15"));
        wb.set_cell(
            &budget,
            "C3",
            CellInput::formula("SUM(A1:A2)", "35", CellType::Number),
        );
        let versions_before = wb.versions().len();
        assert!(versions_before > 1, "edits extend the CRDT change history");

        let out = XlsxCodec.export(&wb).unwrap();
        let snap = imp(&XlsxCodec, &out).materialize();
        let b = snap.sheet_by_name("Budget").unwrap();
        assert_eq!(
            b.cell("A1").unwrap().value,
            "15",
            "edited cell survived reopen"
        );
        assert_eq!(
            b.cell("C3").unwrap().formula.as_deref(),
            Some("SUM(A1:A2)"),
            "new formula survived reopen"
        );
        assert_eq!(b.cell("B1").unwrap().value, "Hello");
    }
    {
        let mut entries = Vec::new();
        // Start from a genuine workbook, then add the pair Office uses for
        // theme-coloured style records. The export must retain both the part and
        // the relationship — retaining styles.xml alone changes its appearance.
        let mut source = ZipArchive::new(Cursor::new(sample_xlsx())).unwrap();
        for i in 0..source.len() {
            let mut file = source.by_index(i).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            entries.push((file.name().unwrap().into_owned(), bytes));
        }
        entries.push((
            "xl/styles.xml".into(),
            br#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><color theme="1"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf fontId="0"/></cellXfs></styleSheet>"#.to_vec(),
        ));
        entries.push((
            "xl/theme/theme1.xml".into(),
            br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Brand"><a:themeElements/></a:theme>"#.to_vec(),
        ));
        let refs: Vec<(&str, Vec<u8>)> = entries
            .iter()
            .map(|(n, b)| (n.as_str(), b.clone()))
            .collect();
        let wb = imp(&XlsxCodec, &zip_of(&refs));
        let out = XlsxCodec.export(&wb).unwrap();
        let mut exported = ZipArchive::new(Cursor::new(out)).unwrap();
        assert!(exported.by_name("xl/styles.xml").is_ok());
        assert!(exported.by_name("xl/theme/theme1.xml").is_ok());
        let mut relationships_xml = String::new();
        exported
            .by_name("xl/_rels/workbook.xml.rels")
            .unwrap()
            .read_to_string(&mut relationships_xml)
            .unwrap();
        assert!(relationships_xml.contains("relationships/theme"));
        let mut types = String::new();
        exported
            .by_name("[Content_Types].xml")
            .unwrap()
            .read_to_string(&mut types)
            .unwrap();
        assert!(types.contains("spreadsheetml.styles+xml"));
        assert!(types.contains("officedocument.theme+xml"));
    }
    {
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>R&amp;D &lt;1&gt;</t></is></c><c r="B1" t="str"><f>IF(A2&gt;1,&quot;a&amp;b&quot;,&#39;x&#39;)</f><v>a&amp;b</v></c></row></sheetData></worksheet>"#;
        let parsed = XlsxCodec::parse(&xlsx_with(sheet, None)).unwrap();
        let cells = &parsed.sheets[0].cells;
        assert_eq!(cells[0].1.value, "R&D <1>");
        assert_eq!(cells[1].1.formula.as_deref(), Some(r#"IF(A2>1,"a&b",'x')"#));
        assert_eq!(cells[1].1.value, "a&b");

        let table = r#"<table:table table:name="S"><table:table-row><table:table-cell office:value-type="string"><text:p>Fish &amp; chips<text:s text:c="3"/>&#x263A;<text:tab/>end</text:p></table:table-cell></table:table-row></table:table>"#;
        let parsed = OdsCodec::parse(&ods_with(table)).unwrap();
        assert_eq!(
            parsed.sheets[0].cells[0].1.value,
            "Fish & chips   \u{263A}\tend"
        );
    }
}

#[test]
fn hostile_spreadsheet_inputs_are_rejected() {
    {
        // A DTD in a modeled XML part is rejected outright (defence in depth vs XXE /
        // billion-laughs), via the same codecs/safety.rs guard the doc codecs use.
        let evil_wb = br#"<?xml version="1.0"?><!DOCTYPE workbook [<!ENTITY x "boom">]><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec();
        let xlsx = zip_of(&[
            ("[Content_Types].xml", b"<Types/>".to_vec()),
            ("xl/workbook.xml", evil_wb),
        ]);
        let mut wb = Workbook::new();
        let err = XlsxCodec
            .import(&xlsx, &mut wb)
            .expect_err("xlsx XXE must be rejected");
        assert!(
            format!("{err}").contains("DTD"),
            "xlsx: expected a DTD rejection, got: {err}"
        );

        let evil_content = br#"<?xml version="1.0"?><!DOCTYPE office:document-content [<!ENTITY x "boom">]><office:document-content/>"#.to_vec();
        let ods = zip_of(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
            ),
            ("content.xml", evil_content),
        ]);
        let mut wb2 = Workbook::new();
        let err2 = OdsCodec
            .import(&ods, &mut wb2)
            .expect_err("ods XXE must be rejected");
        assert!(
            format!("{err2}").contains("DTD"),
            "ods: expected a DTD rejection, got: {err2}"
        );
    }
    {
        // An entry-count amplification bomb (a few KB → thousands of parts, each read
        // into memory) is rejected fast by the bounded reader, before any part is
        // modeled — the same ZipLimits cap the doc codecs enforce.
        let many: Vec<(String, Vec<u8>)> = (0..9000)
            .map(|i| (format!("p{i}.xml"), b"<x/>".to_vec()))
            .collect();
        let refs: Vec<(&str, Vec<u8>)> =
            many.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let bomb = zip_of(&refs);

        let mut wb = Workbook::new();
        let err = XlsxCodec
            .import(&bomb, &mut wb)
            .expect_err("xlsx zip bomb must be rejected");
        assert!(
            format!("{err}").contains("limit") || format!("{err}").contains("bomb"),
            "xlsx: expected a bounded rejection, got: {err}"
        );

        let mut wb2 = Workbook::new();
        let err2 = OdsCodec
            .import(&bomb, &mut wb2)
            .expect_err("ods zip bomb must be rejected");
        assert!(
            format!("{err2}").contains("limit") || format!("{err2}").contains("bomb"),
            "ods: expected a bounded rejection, got: {err2}"
        );
    }
    {
        let mut wb = Workbook::new();
        assert!(XlsxCodec.import(b"not a zip at all", &mut wb).is_err());
        assert!(OdsCodec.import(&[0xff, 0x00, 0x13, 0x37], &mut wb).is_err());
    }
    {
        let table = r#"<table:table table:name="S"><table:table-row table:number-rows-repeated="1048576"><table:table-cell office:value-type="float" office:value="1" table:number-columns-repeated="16384"><text:p>1</text:p></table:table-cell></table:table-row></table:table>"#;
        let err = OdsCodec::parse(&ods_with(table)).unwrap_err();
        assert!(format!("{err}").contains("repeated cells"), "got {err}");
    }
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "a test's counters, which the lint passes over in a #[test] function"
)]
fn large_workbook_parse_and_serialize_keeps_every_cell() {
    use std::time::Instant;

    const SHEETS: usize = 4;
    const ROWS: u32 = 50;
    let mut wb = Workbook::new();
    for s in 0..SHEETS {
        let id = wb.add_sheet(&format!("Sheet{s}"));
        for r in 1..=ROWS {
            let reference = format!("A{r}");
            // Every cell is a formula whose source must survive.
            wb.set_cell(
                &id,
                &reference,
                CellInput::formula(format!("B{r}+{r}"), format!("{}", r + 1), CellType::Number),
            );
        }
    }
    let total = SHEETS.saturating_mul(usize::try_from(ROWS).unwrap_or(usize::MAX));
    assert_eq!(
        wb.materialize()
            .sheets
            .iter()
            .map(|s| s.cells.len())
            .sum::<usize>(),
        total,
        "built all cells"
    );

    let mut report = String::new();
    for (name, codec) in [
        ("xlsx", &XlsxCodec as &dyn SheetProvider),
        ("ods", &OdsCodec as &dyn SheetProvider),
    ] {
        let t0 = Instant::now();
        let bytes = codec.export(&wb).expect("export large workbook");
        let export_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let round = imp(codec, &bytes);
        let import_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let snap = round.materialize();
        assert_eq!(snap.sheets.len(), SHEETS, "{name}: sheet count preserved");
        assert_eq!(
            snap.sheets.iter().map(|s| s.cells.len()).sum::<usize>(),
            total,
            "{name}: cell count preserved"
        );
        let last = snap
            .sheets
            .last()
            .unwrap()
            .cell(&format!("A{ROWS}"))
            .unwrap();
        assert_eq!(
            last.formula.as_deref(),
            Some(format!("B{ROWS}+{ROWS}").as_str()),
            "{name}: formula preserved end-to-end"
        );

        // Display-only byte count; a test workbook is nowhere near f64's exact-integer range.
        #[allow(
            clippy::cast_precision_loss,
            reason = "display-only byte count, far inside f64's exact-integer range"
        )]
        let kib = bytes.len() as f64 / 1024.0;
        let _ = writeln!(
            report,
            "  {name:>4}: export {export_ms:8.1} ms, reimport {import_ms:8.1} ms, {kib:8.1} KiB"
        );
    }
    eprintln!("large_workbook_parse_and_serialize ({total} cells):\n{report}");
}

fn xlsx_with(sheet_xml: &str, styles_xml: Option<&str>) -> Vec<u8> {
    let workbook = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec();
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec();
    let mut entries = vec![
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", wb_rels),
        ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes().to_vec()),
    ];
    if let Some(styles) = styles_xml {
        entries.push(("xl/styles.xml", styles.as_bytes().to_vec()));
    }
    zip_of(&entries)
}

#[allow(
    clippy::too_many_lines,
    reason = "each phase keeps one former test's body verbatim"
)]
fn spreadsheet_formulas_formats_and_repeats_expand_and_export() {
    {
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
    <row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B3" si="0">A1*$A$1+SUM(A$1:A1)</f><v>2</v></c></row>
    <row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>5</v></c></row>
    <row r="3"><c r="A3"><v>3</v></c><c r="B3"><f t="shared" si="0"></f><v>9</v></c><c r="C3"><f t="shared" si="7"/><v>4</v></c></row>
    </sheetData></worksheet>"#;
        let parsed = XlsxCodec::parse(&xlsx_with(sheet, None)).unwrap();
        let cells: std::collections::HashMap<&str, &CellInput> = parsed.sheets[0]
            .cells
            .iter()
            .map(|(r, c)| (r.as_str(), c))
            .collect();
        assert_eq!(cells["B1"].formula.as_deref(), Some("A1*$A$1+SUM(A$1:A1)"));
        assert_eq!(cells["B2"].formula.as_deref(), Some("A2*$A$1+SUM(A$1:A2)"));
        assert_eq!(cells["B3"].formula.as_deref(), Some("A3*$A$1+SUM(A$1:A3)"));
        assert_eq!(cells["B3"].value, "9");
        // A dependent whose anchor never appears keeps only its cached value.
        assert_eq!(cells["C3"].formula, None);
        assert_eq!(cells["C3"].value, "4");

        let wb = imp(&XlsxCodec, &xlsx_with(sheet, None));
        let back = imp(&XlsxCodec, &XlsxCodec.export(&wb).unwrap()).materialize();
        assert_eq!(
            back.sheets[0].cell("B3").unwrap().formula.as_deref(),
            Some("A3*$A$1+SUM(A$1:A3)")
        );
    }
    {
        let styles = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="4"><numFmt numFmtId="164" formatCode="yyyy\-mm\-dd;@"/><numFmt numFmtId="165" formatCode="&quot;$&quot;#,##0.00"/><numFmt numFmtId="166" formatCode="[h]:mm:ss"/><numFmt numFmtId="167" formatCode="[Red]0.00;&quot;day&quot;"/></numFmts><cellStyleXfs count="1"><xf numFmtId="14"/></cellStyleXfs><cellXfs count="8"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"></xf><xf numFmtId="165"/><xf numFmtId="10"/><xf numFmtId="166"/><xf numFmtId="167"/><xf numFmtId="46"/></cellXfs></styleSheet>"#;
        let refs = tilo_doc_codecs::xlsx::date_style_refs(styles.as_bytes());
        let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
        assert_eq!(refs, ["1", "2", "5", "7"]);
    }
    {
        use tilo_doc_codecs::xlsx::{date_style_refs, number_format_styles};
        let styles = number_format_styles(&["yyyy-mm-dd", "#,##0.00 \"CHF\""]);
        assert_eq!(
            date_style_refs(&styles).into_iter().collect::<Vec<_>>(),
            ["1"]
        );
        let snap = snapshot_of(vec![
            (
                "Q1/Q2",
                vec![
                    number_cell("A1", "45000", Some("1")),
                    number_cell("B1", "12.5", Some("2")),
                ],
            ),
            ("q1?q2", vec![]),
            ("", vec![]),
        ]);
        let preserved = std::collections::BTreeMap::from([("xl/styles.xml".to_string(), styles)]);
        let bytes = XlsxCodec::export_snapshot(&snap, &preserved).unwrap();
        let parsed = XlsxCodec::parse(&bytes).unwrap();
        let names: Vec<&str> = parsed.sheets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Q1_Q2", "q1_q2 (2)", "Sheet"]);
        let a1 = &parsed.sheets[0].cells[0].1;
        assert_eq!(
            (a1.value.as_str(), a1.style.as_deref()),
            ("45000", Some("1"))
        );
        let dates = date_style_refs(&parsed.preserved["xl/styles.xml"]);
        assert!(dates.contains("1") && !dates.contains("2"));
    }
    {
        let table = r#"<table:table table:name="S">
    <table:table-row><table:table-cell office:value-type="float" office:value="0" table:number-columns-repeated="3"><text:p>0</text:p></table:table-cell><table:table-cell table:style-name="ce1" table:number-columns-repeated="1000"/></table:table-row>
    <table:table-row table:number-rows-repeated="2"><table:table-cell office:value-type="string"><text:p>x</text:p></table:table-cell></table:table-row>
    <table:table-row table:number-rows-repeated="1048570"><table:table-cell table:style-name="ce2" table:number-columns-repeated="1024"/></table:table-row>
    </table:table>"#;
        let parsed = OdsCodec::parse(&ods_with(table)).unwrap();
        let refs: Vec<&str> = parsed.sheets[0]
            .cells
            .iter()
            .map(|(r, _)| r.as_str())
            .collect();
        // Style-only runs are recorded once; populated runs fill every position.
        assert_eq!(refs, ["A1", "B1", "C1", "D1", "A2", "A3", "A4"]);
        assert_eq!(parsed.sheets[0].cells[4].1.value, "x");
        assert_eq!(parsed.sheets[0].cells[4].1, parsed.sheets[0].cells[5].1);
    }
    {
        let styles = tilo_doc_codecs::ods::common_styles_part(
            r#"<number:percentage-style style:name="pct"><number:number number:decimal-places="2"/><number:text>%</number:text></number:percentage-style><style:style style:name="coPct" style:family="table-cell" style:data-style-name="pct"/>"#,
        );
        let mut cell = number_cell("A1", "0.25", Some("coPct"));
        cell.formula = Some("of:=[.B1]/4".into());
        let snap = snapshot_of(vec![("S", vec![cell])]);
        let preserved =
            std::collections::BTreeMap::from([("styles.xml".to_string(), styles.clone())]);
        let bytes = OdsCodec::export_snapshot(&snap, &preserved).unwrap();
        let parsed = OdsCodec::parse(&bytes).unwrap();
        assert_eq!(parsed.preserved["styles.xml"], styles);
        let a1 = &parsed.sheets[0].cells[0].1;
        assert_eq!(a1.style.as_deref(), Some("coPct"));
        assert_eq!(a1.formula.as_deref(), Some("of:=[.B1]/4"));
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut manifest = String::new();
        archive
            .by_name("META-INF/manifest.xml")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        assert!(manifest.contains(r#"manifest:full-path="styles.xml""#));
    }
}

#[test]
fn spreadsheets_roundtrip_edit_and_expand_at_any_size() {
    let cases: [(&str, fn()); 3] = [
        (
            "real spreadsheets parse roundtrip and edit as crdt",
            real_spreadsheets_parse_roundtrip_and_edit_as_crdt,
        ),
        (
            "large workbook parse and serialize keeps every cell",
            large_workbook_parse_and_serialize_keeps_every_cell,
        ),
        (
            "spreadsheet formulas formats and repeats expand and export",
            spreadsheet_formulas_formats_and_repeats_expand_and_export,
        ),
    ];
    for (case, run) in cases {
        eprintln!("case: {case}");
        run();
    }
}

fn number_cell(reference: &str, value: &str, style: Option<&str>) -> CellView {
    let (col, row) = tilo_doc::sheet::a1::parse_ref(reference).unwrap();
    CellView {
        reference: reference.to_string(),
        col,
        row,
        value: value.to_string(),
        cell_type: CellType::Number,
        formula: None,
        style: style.map(str::to_string),
    }
}

fn snapshot_of(sheets: Vec<(&str, Vec<CellView>)>) -> WorkbookSnapshot {
    WorkbookSnapshot {
        schema: String::new(),
        schema_version: 1,
        sheets: sheets
            .into_iter()
            .map(|(name, cells)| tilo_doc::SheetView {
                id: name.to_string(),
                name: name.to_string(),
                cells,
                hidden: false,
            })
            .collect(),
        properties: std::collections::BTreeMap::new(),
    }
}

fn ods_with(table_xml: &str) -> Vec<u8> {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet>{table_xml}</office:spreadsheet></office:body></office:document-content>"#
    );
    zip_of(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
        ),
        ("content.xml", content.into_bytes()),
    ])
}

#[test]
fn ods_table_styles_control_sheet_visibility() {
    // Independent ODF package, including an automatic style derived from a common one.
    let content = br#"<office:document-content office:version="1.2"
        xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
        xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2">
      <office:automatic-styles>
        <style:style style:name="ta2" style:family="table"><style:table-properties table:display="false"/></style:style>
        <style:style style:name="ta3" style:family="table" style:parent-style-name="ta1"/>
        <style:style style:name="ta4" style:family="table" style:parent-style-name="ta1"><style:table-properties table:display="true"/></style:style>
      </office:automatic-styles>
      <office:body><office:spreadsheet>
        <table:table table:name="First"><table:table-column/><table:table-row><table:table-cell/></table:table-row></table:table>
        <table:table table:name="A &amp; B" table:style-name="ta2"><table:table-column/><table:table-row>
          <table:table-cell table:style-name="amount" table:formula="of:=3*7" office:value-type="float" office:value="21"/>
        </table:table-row></table:table>
        <table:table table:name="Inherited" table:style-name="ta3"><table:table-column/><table:table-row><table:table-cell/></table:table-row></table:table>
        <table:table table:name="Last" table:style-name="ta4"><table:table-column/><table:table-row><table:table-cell/></table:table-row></table:table>
      </office:spreadsheet></office:body>
    </office:document-content>"#;
    let styles = br##"<office:document-styles office:version="1.2"
        xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
        xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0">
      <office:styles>
        <style:style style:name="ta1" style:family="table"><style:table-properties table:display="false"/></style:style>
        <style:style style:name="amount" style:family="table-cell"><style:table-cell-properties fo:background-color="#ff9900"/></style:style>
      </office:styles>
    </office:document-styles>"##;
    let bytes = styled_ods(content, styles);
    let parsed = OdsCodec::parse(&bytes).unwrap();
    assert_eq!(
        parsed
            .sheets
            .iter()
            .map(|s| (s.name.as_str(), s.hidden))
            .collect::<Vec<_>>(),
        [
            ("First", false),
            ("A & B", true),
            ("Inherited", true),
            ("Last", false)
        ]
    );
    assert_eq!(parsed.preserved["styles.xml"], styles);
    let amount = &parsed.sheets[1].cells[0].1;
    assert_eq!(amount.style.as_deref(), Some("amount"));
    assert_eq!(amount.formula.as_deref(), Some("of:=3*7"));
    assert_eq!(amount.value, "21");
    let mut cell = number_cell("A1", "21", Some("amount"));
    cell.formula = Some("of:=3*7".into());
    let mut snap = snapshot_of(vec![
        ("First", vec![]),
        ("A & B", vec![cell]),
        ("Inherited", vec![]),
        ("Last", vec![]),
    ]);
    snap.sheets[1].hidden = true;
    snap.sheets[2].hidden = true;
    let out = OdsCodec::export_snapshot(&snap, &parsed.preserved).unwrap();
    assert_eq!(OdsCodec::parse(&out).unwrap(), parsed);
}

#[test]
fn ods_unstyled_and_default_table_visibility() {
    let legacy = OdsCodec::parse(&sample_ods()).unwrap();
    assert!(legacy.sheets.iter().all(|sheet| !sheet.hidden));

    let mut snap = snapshot_of(vec![("Shown", vec![]), ("Hidden", vec![])]);
    snap.sheets[1].hidden = true;
    let styles = tilo_doc_codecs::ods::common_styles_part(
        r#"<style:default-style style:family="table"><style:table-properties table:display="false"/></style:default-style>"#,
    );
    for preserved in [
        std::collections::BTreeMap::new(),
        std::collections::BTreeMap::from([("styles.xml".to_owned(), styles)]),
    ] {
        let bytes = OdsCodec::export_snapshot(&snap, &preserved).unwrap();
        let parsed = OdsCodec::parse(&bytes).unwrap();
        assert!(!parsed.sheets[0].hidden);
        assert!(parsed.sheets[1].hidden);
        assert_eq!(parsed.preserved, preserved);
    }
}

fn styled_ods(content: &[u8], styles: &[u8]) -> Vec<u8> {
    let manifest = br#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2">
      <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
      <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
      <manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>
    </manifest:manifest>"#;
    zip_of(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".to_vec(),
        ),
        ("content.xml", content.to_vec()),
        ("styles.xml", styles.to_vec()),
        ("META-INF/manifest.xml", manifest.to_vec()),
    ])
}

const HIDE: &str = r#"<style:style style:name="Base" style:family="table"><style:table-properties table:display="false"/></style:style>"#;
const SHOW: &str = r#"<style:style style:name="Base" style:family="table"><style:table-properties table:display="true"/></style:style>"#;
const CHILD: &str =
    r#"<style:style style:name="Local" style:family="table" style:parent-style-name="Base"/>"#;

fn visibility_parts(
    common: &str,
    auxiliary: &str,
    automatic: &str,
    reference: &str,
) -> (String, String) {
    let ns = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
        xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
        xmlns:t="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
        xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:x="urn:example:custom" office:version="1.2""#;
    let styles = format!(
        "<office:document-styles {ns}><office:styles>{common}</office:styles>
        <office:automatic-styles>{auxiliary}</office:automatic-styles></office:document-styles>"
    );
    let content = format!(
        r#"<office:document-content {ns}><office:automatic-styles>{automatic}</office:automatic-styles>
        <office:body><office:spreadsheet>
        <table:table table:name="Inventory"><table:table-column/><table:table-row><table:table-cell office:value-type="string"><text:p>Apples</text:p></table:table-cell></table:table-row></table:table>
        <table:table table:name="Notes" table:style-name="{reference}"><table:table-column/><table:table-row><table:table-cell office:value-type="string"><text:p>Rates</text:p></table:table-cell></table:table-row></table:table>
        </office:spreadsheet></office:body></office:document-content>"#
    );
    (content, styles)
}

fn check_visibility((content, styles): (String, String), hidden: bool) {
    let parsed = OdsCodec::parse(&styled_ods(content.as_bytes(), styles.as_bytes())).unwrap();
    assert_eq!(parsed.sheets.len(), 2);
    assert!(!parsed.sheets[0].hidden);
    assert_eq!(parsed.sheets[0].cells[0].1.value, "Apples");
    assert_eq!(parsed.sheets[1].name, "Notes");
    assert_eq!(parsed.sheets[1].cells[0].1.value, "Rates");
    assert_eq!(parsed.sheets[1].hidden, hidden);
}

#[test]
fn ods_visibility_content_automatic_cannot_shadow_parent() {
    check_visibility(
        visibility_parts(HIDE, "", &format!("{SHOW}{CHILD}"), "Local"),
        true,
    );
    check_visibility(visibility_parts(HIDE, "", SHOW, "Base"), false);
}

#[test]
fn ods_visibility_styles_automatic_cannot_shadow_parent() {
    check_visibility(visibility_parts(HIDE, SHOW, CHILD, "Local"), true);
    check_visibility(visibility_parts(HIDE, SHOW, "", "Base"), true);
}

#[test]
fn ods_visibility_automatic_only_parent_is_ignored() {
    check_visibility(
        visibility_parts("", "", &format!("{HIDE}{CHILD}"), "Local"),
        false,
    );
    check_visibility(visibility_parts("", HIDE, "", "Base"), false);
}

#[test]
fn ods_visibility_namespaces_and_attribute_order() {
    let foreign = HIDE.replace("table:display", r#"x:display="true" t:display"#);
    check_visibility(visibility_parts("", "", &foreign, "Base"), true);
    for attrs in [
        r#"x:display="true" t:display="false""#,
        r#"t:display="false" x:display="true""#,
    ] {
        let automatic = format!(
            r#"<s:style x:name="Other" s:name="Base" x:family="chart" s:family="table">
            <s:table-properties {attrs}/></s:style>"#
        );
        let (content, styles) = visibility_parts("", "", &automatic, "Base");
        let content = content
            .replace("table:style-name", r#"x:style-name="Other" t:style-name"#)
            .replace("table:name=", r#"x:name="Other" t:name="#);
        check_visibility((content, styles), true);
    }
    for foreign in [
        HIDE.replace("table:display", "x:display"),
        HIDE.replace("style:table-properties", "x:table-properties"),
        HIDE.replace("style:style", "x:style"),
        HIDE.replace("table:display", "display"),
    ] {
        check_visibility(visibility_parts("", "", &foreign, "Base"), false);
    }
}

#[test]
fn ods_visibility_rejects_truncated_styles() {
    let (content, styles) = visibility_parts(HIDE, "", "", "Base");
    let (unfinished, _) = styles.split_once("</office:styles>").unwrap();
    assert!(OdsCodec::parse(&styled_ods(content.as_bytes(), unfinished.as_bytes())).is_err());
    let (unfinished, _) = content.split_once("</office:automatic-styles>").unwrap();
    assert!(OdsCodec::parse(&styled_ods(unfinished.as_bytes(), styles.as_bytes())).is_err());
}

#[test]
fn ods_visibility_inheritance_is_scoped_and_cycle_safe() {
    let parent = r#"<s:style s:family="table" s:name="Mid" s:parent-style-name="Base"/>"#;
    let child = CHILD.replace("Base", "Mid");
    let common = format!("{parent}{HIDE}");
    check_visibility(visibility_parts(&common, "", &child, "Local"), true);
    let cycle = parent.replace("Base", "Local");
    check_visibility(
        visibility_parts(&format!("{cycle}{child}"), "", "", "Local"),
        false,
    );
    let other_family = SHOW.replace(r#"family="table""#, r#"family="table-cell""#);
    check_visibility(
        visibility_parts(&format!("{HIDE}{other_family}"), "", CHILD, "Local"),
        true,
    );
    let (content, styles) = visibility_parts("", "", HIDE, "Base");
    check_visibility(
        (
            content.replace("office:automatic-styles", "x:automatic-styles"),
            styles,
        ),
        false,
    );
    let (content, styles) = visibility_parts("", "", HIDE, "Base");
    check_visibility(
        (
            content.replace(
                "table:display",
                r#"xmlns:table="urn:example:custom" table:display"#,
            ),
            styles,
        ),
        false,
    );
}

#[test]
fn ods_visibility_rejects_ambiguous_or_incomplete_rules() {
    for invalid in [
        format!("{HIDE}{SHOW}"),
        HIDE.replace("table:display", r#"t:display="true" table:display"#),
        HIDE.replace("table:display", "broken table:display"),
        HIDE.replace("false", "maybe"),
        HIDE.replace("</style:style>", "</style:other>"),
    ] {
        let (content, styles) = visibility_parts(&invalid, "", "", "Base");
        assert!(OdsCodec::parse(&styled_ods(content.as_bytes(), styles.as_bytes())).is_err());
    }
    let (content, styles) = visibility_parts("", "", HIDE, "Base");
    let (unfinished, _) = content.split_once("</office:document-content>").unwrap();
    assert!(OdsCodec::parse(&styled_ods(unfinished.as_bytes(), styles.as_bytes())).is_err());
    let (content, styles) = visibility_parts("", "", &"<x:n>".repeat(65_536), "Base");
    assert!(OdsCodec::parse(&styled_ods(content.as_bytes(), styles.as_bytes())).is_err());
}

#[test]
fn ods_visibility_and_xlsx_survive_workbook_import_reload_and_export() {
    let mut snap = snapshot_of(vec![
        ("Inventory", vec![number_cell("A1", "12", None)]),
        ("Notes", vec![number_cell("A1", "7", None)]),
    ]);
    snap.sheets[1].hidden = true;
    let preserved = std::collections::BTreeMap::new();
    let mut hidden = Vec::new();
    for (codec, bytes) in [
        (
            &XlsxCodec as &dyn SheetProvider,
            XlsxCodec::export_snapshot(&snap, &preserved).unwrap(),
        ),
        (
            &OdsCodec as &dyn SheetProvider,
            OdsCodec::export_snapshot(&snap, &preserved).unwrap(),
        ),
    ] {
        let mut imported = imp(codec, &bytes);
        let loaded = Workbook::load(&imported.save()).unwrap();
        let reopened = imp(codec, &codec.export(&loaded).unwrap());
        for wb in [&imported, &loaded, &reopened] {
            let view = wb.materialize();
            assert_eq!(view.sheets.len(), 2);
            for (sheet, expected) in view.sheets.iter().zip(&snap.sheets) {
                assert_eq!(sheet.name, expected.name);
                assert_eq!(sheet.cells, expected.cells);
                hidden.push(sheet.hidden);
            }
        }
    }
    assert_eq!(hidden, [false, true].repeat(6));
}

#[test]
fn sheet_visibility_merges_with_cell_edits_without_replacing_the_sheet() {
    let mut wb = Workbook::new();
    let id = wb.add_sheet("Notes");
    assert!(wb.set_cell(&id, "A1", CellInput::number("7")));
    let mut wb = Workbook::load(&wb.save()).unwrap();
    let before = wb.materialize();
    assert!(!before.sheets[0].hidden);
    let versions = wb.versions().len();
    assert!(!wb.set_sheet_hidden("missing", true));
    assert!(wb.set_sheet_hidden(&id, false));
    assert_eq!(wb.versions().len(), versions);

    let mut peer = wb.fork();
    assert!(wb.set_sheet_hidden(&id, true));
    assert!(wb.set_sheet_hidden(&id, true));
    assert_eq!(wb.versions().len(), versions.saturating_add(1));
    let diff = tilo_doc::diff_workbooks(&before, &wb.materialize());
    assert_eq!(diff.changed_sheets().count(), 1);
    assert_eq!(diff.summary.cells_changed, 0);
    assert!(peer.set_cell(&id, "B1", CellInput::text("Rates")));
    wb.merge(&mut peer);
    peer.merge(&mut wb);
    assert_eq!(wb.materialize(), peer.materialize());
    assert!(peer.materialize().sheets[0].hidden);
    assert!(peer.set_sheet_hidden(&id, false));
    wb.merge(&mut peer);
    let reopened = Workbook::load(&wb.save()).unwrap();
    assert!(!reopened.materialize().sheets[0].hidden);
    assert_eq!(reopened.cell(&id, "A1").unwrap().value, "7");
    assert_eq!(reopened.cell(&id, "B1").unwrap().value, "Rates");
}

#[test]
fn ods_date_styles_use_cell_family_and_explicit_format_overrides() {
    let common = r#"<s:style s:name="Base" s:family="table-cell" s:data-style-name="calendar"/>
        <n:date-style s:name="calendar"><n:month/><n:text>/</n:text><n:day/><n:text>/</n:text><n:year/></n:date-style>"#;
    let automatic = r#"<s:style s:name="Short" s:family="table-cell" s:parent-style-name="Base"/>
        <s:style s:name="Base" s:family="table-cell" s:data-style-name="plain"/>
        <s:style s:name="Numeric" s:family="table-cell" s:parent-style-name="Base" s:data-style-name="plain"/>
        <s:style s:name="Missing" s:family="table-cell" s:data-style-name="unknown"/>
        <s:style s:name="Empty" s:family="table-cell" s:data-style-name="empty"/>
        <s:style s:name="Time" s:family="table-cell" s:data-style-name="clock"/>
        <s:style s:name="Local" s:family="table-cell" x:data-style-name="plain" s:data-style-name="local"/>
        <s:style s:name="Table" s:family="table" s:data-style-name="local"/>
        <n:number-style s:name="plain"><n:number/></n:number-style>
        <n:date-style s:name="empty"><x:year/></n:date-style>
        <n:date-style s:name="clock"><n:hours/></n:date-style>
        <n:date-style s:name="local"><n:year/><n:month/><n:day/></n:date-style>"#;
    let (content, styles) = visibility_parts(common, "", automatic, "Table");
    let ns = r#"xmlns:n="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0" office:version"#;
    let styles = styles.replace("office:version", ns);
    let content = content.replace("office:version", ns).replace(
        r#"office:value-type="string"><text:p>Rates</text:p>"#,
        r#"x:style-name="Numeric" t:style-name="Short" office:value-type="float" office:value="45000" table:formula="of:=44999+1">"#);
    let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
    let (parsed, dates) = OdsCodec::parse_with_date_styles(&bytes).unwrap();
    assert_eq!(dates.into_iter().collect::<Vec<_>>(), ["Local", "Short"]);
    assert_eq!(parsed, OdsCodec::parse(&bytes).unwrap());
    let cell = &parsed.sheets[1].cells[0].1;
    assert_eq!(cell.style.as_deref(), Some("Short"));
    assert_eq!(cell.formula.as_deref(), Some("of:=44999+1"));
    assert_eq!(cell.cell_type, CellType::Number);
    assert_eq!(cell.value, "45000");
}

#[test]
fn malformed_ods_parts_never_apply_partial_visibility_or_cells() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let mut invalid_utf8 = styles.as_bytes().to_vec();
    invalid_utf8.extend_from_slice(b"<!--\xff-->");
    let mut wb = Workbook::new();
    let id = wb.add_sheet("Existing");
    assert!(wb.set_cell(&id, "D5", CellInput::number("8")));
    let before = wb.materialize();
    let versions = wb.versions().len();
    for invalid in [
        format!("{styles}invalid trailer").into_bytes(),
        styles
            .replace("<office:styles>", "<office:styles broken>")
            .into_bytes(),
        invalid_utf8,
        format!("text{styles}").into_bytes(),
        format!("{styles}<![CDATA[extra]]>").into_bytes(),
        format!("{styles}<!--bad--comment-->").into_bytes(),
        styles
            .replace("<office:styles>", "<office:styles x:a='&missing;'>")
            .into_bytes(),
        styles
            .replace("<office:styles>", "<office:styles t:a='1' table:a='2'>")
            .into_bytes(),
        styles
            .replace("<office:styles>", "<office:styles undeclared:a='1'>")
            .into_bytes(),
        styles
            .replace("<office:styles>", "<office:styles 3bad='1'>")
            .into_bytes(),
    ] {
        let bytes = styled_ods(content.as_bytes(), &invalid);
        assert!(OdsCodec::parse_with_date_styles(&bytes).is_err());
        assert!(OdsCodec.import(&bytes, &mut wb).is_err());
        assert_eq!(wb.materialize(), before);
        assert_eq!(wb.versions().len(), versions);
    }
    let invalid = format!("{content}after");
    assert!(
        OdsCodec
            .import(&styled_ods(invalid.as_bytes(), styles.as_bytes()), &mut wb)
            .is_err()
    );
    assert_eq!(wb.materialize(), before);
    assert_eq!(wb.versions().len(), versions);
}

#[test]
fn large_ods_styles_accept_unicode_and_legal_xml_miscellany() {
    let mut common = String::new();
    for index in 0..10_000 {
        write!(common, r#"<s:style s:family="table" s:name="表{index}"/>"#).unwrap();
    }
    common.push_str(&HIDE.replace("Base", "非表示"));
    let (content, styles) =
        visibility_parts(&common, "", &CHILD.replace("Base", "非表示"), "Local");
    let styles = styles
        .replace("xmlns:t=", "xmlns:別名=")
        .replace("table:display", "別名:display");
    let styles = format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n<!-- avant -->{styles}\n<?note fin?><!-- 後 -->\n"
    );
    check_visibility((content, styles), true);
}

#[test]
fn ods_declarations_allow_xml_whitespace_bom_and_compatible_encodings() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    for prefix in [
        "\u{feff}",
        "<?xml version='1.0'?>",
        "<?xml version='1.0' standalone='yes'?>",
        "<?xml version='1.0' encoding='us-ASCII' standalone='no'?>",
        "\u{feff}<?xml\nversion \t= \"1.0\"\r\nencoding= 'uTf-8'\tstandalone ='yes'  ?>\n<!-- 雪 -->",
        "<?xml-stylesheet type='text/xsl' href='local.xsl'?>",
    ] {
        check_visibility(
            (format!("{prefix}{content}"), format!("{prefix}{styles}")),
            true,
        );
    }
}

#[test]
fn ods_invalid_declarations_reject_either_part_before_workbook_changes() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let mut wb = Workbook::new();
    let id = wb.add_sheet("Existing");
    assert!(wb.set_cell(&id, "D5", CellInput::number("8")));
    let before = wb.materialize();
    let versions = wb.versions().len();
    for prefix in [
        "<?xml?>",
        "<?XML version='1.0'?>",
        "<?xml encoding='UTF-8'?>",
        "<?xml version='1.1'?>",
        "<?xml version='1.0' broken?>",
        "<?xml version='1.0' extra='yes'?>",
        "<?xml version='1.0' standalone='maybe'?>",
        "<?xml version='1.0' standalone='YES'?>",
        "<?xml version='1.0' encoding='UTF-16'?>",
        "<?xml version='1.0' encoding='ISO-8859-1'?>",
        "<?xml version='1.0' encoding='US-ASCII'?><!-- 雪 -->",
        "\u{feff}<?xml version='1.0' encoding='US-ASCII'?>",
        "<?xml version='1.0' version='1.0'?>",
        "<?xml version='1.0' encoding='UTF-8' encoding='UTF-8'?>",
        "<?xml version='1.0' standalone='yes' standalone='no'?>",
        "<?xml encoding='UTF-8' version='1.0'?>",
        "<?xml version='1.0' standalone='no' encoding='UTF-8'?>",
        "<?xml version='1.0'encoding='UTF-8'?>",
        "<?xml version='1.0' encoding='UTF-8'standalone='no'?>",
        " <?xml version='1.0'?>",
        "<?xml version='1.0'?><?xml version='1.0'?>",
    ] {
        for bytes in [
            styled_ods(format!("{prefix}{content}").as_bytes(), styles.as_bytes()),
            styled_ods(content.as_bytes(), format!("{prefix}{styles}").as_bytes()),
        ] {
            assert!(
                OdsCodec::parse_with_date_styles(&bytes).is_err(),
                "{prefix}"
            );
            assert!(OdsCodec.import(&bytes, &mut wb).is_err(), "{prefix}");
            assert_eq!(wb.materialize(), before);
            assert_eq!(wb.versions().len(), versions);
        }
    }
}

#[test]
fn ods_calendar_formats_survive_workbook_edits_and_standard_exports() {
    // Independent calendar package. The format's namespace is scoped to
    // automatic-styles, and the two date columns share the same number style.
    let common = r#"<s:style s:name="Standard" s:family="table-cell"/>
        <s:style s:name="Local" s:family="table-cell" s:data-style-name="normal"/>
        <n:number-style s:name="normal"><n:number n:min-integer-digits="1"/></n:number-style>
        <s:style s:name="Holiday" s:family="table-cell" s:data-style-name="short"/>
        <n:date-style s:name="short"><n:month/><n:text>/</n:text><n:day/></n:date-style>"#;
    let automatic = r#"<s:style s:name="Local" s:family="table-cell" s:parent-style-name="Standard" s:data-style-name="Année"/>
        <s:style s:name="Next" s:family="table-cell" s:data-style-name="Année"/>
        <s:style s:name="Inherited" s:family="table-cell" s:parent-style-name="Holiday"/>
        <n:date-style s:name="Année" n:language="fr" n:country="FR" x:country="discard-me"><n:day n:style="long"/><n:text> &amp; </n:text><n:month n:textual="true"/><n:text> </n:text><n:year n:style="long"/></n:date-style>
        <n:date-style s:name="Unused"><n:text>unused-pattern</n:text><n:year/></n:date-style>
        <s:style s:name="UnusedCell" s:family="table-cell" s:data-style-name="Unused"/>"#;
    let (content, styles) = visibility_parts(&format!("{HIDE}{common}"), "", automatic, "Base");
    let ns = r#"xmlns:n="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0""#;
    let styles = styles.replace("office:version", &format!("{ns} office:version"));
    let content = content
        .replace("<office:automatic-styles>", &format!("<office:automatic-styles {ns}>"))
        .replace("office:version", r#"xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" office:version"#)
        .replace("<table:table-column/>", r#"<table:table-column table:number-columns-repeated="2"/>"#)
        .replace(r#"office:value-type="string"><text:p>Apples</text:p>"#, r#"t:style-name="Local" office:value-type="float" office:value="45351"><text:p>29 &amp; févr. 2024</text:p></table:table-cell><table:table-cell table:style-name="Inherited" office:value-type="float" office:value="45351">"#)
        .replace(r#"office:value-type="string"><text:p>Rates</text:p>"#, r#"table:style-name="Next" office:value-type="float" office:value="45352" table:formula="of:=[Inventory.A1]+1"><text:p>01 &amp; mars 2024</text:p>"#);
    let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
    let (parsed, dates) = OdsCodec::parse_with_date_styles(&bytes).unwrap();
    let fragment = std::str::from_utf8(&parsed.preserved["content.xml#date-styles"]).unwrap();
    for unrelated in [
        "Unused",
        "table:display",
        "office:body",
        "45351",
        "discard-me",
    ] {
        assert!(!fragment.contains(unrelated));
    }
    for name in ["Local", "Next", "Inherited", "Holiday"] {
        assert!(dates.contains(name));
    }
    let mut wb = imp(&OdsCodec, &bytes);
    let mut wb = Workbook::load(&wb.save()).unwrap();
    let ids = wb.sheet_ids_in_order();
    let mut stale = wb.fork();
    assert!(wb.set_cell(&ids[1], "B1", CellInput::number("7")));
    assert!(stale.set_cell(&ids[0], "C1", CellInput::text("reviewed")));
    wb.merge(&mut stale);
    stale.merge(&mut wb);
    assert_eq!(wb.materialize(), stale.materialize());
    let loaded = Workbook::load(&wb.save()).unwrap();
    for out in [
        OdsCodec.export(&loaded).unwrap(),
        OdsCodec.export(&stale).unwrap(),
        OdsCodec::export_snapshot(&loaded.materialize(), &parsed.preserved).unwrap(),
    ] {
        let (back, dates) = OdsCodec::parse_with_date_styles(&out).unwrap();
        assert_eq!(back.preserved["styles.xml"], styles.as_bytes());
        assert!(!back.sheets[0].hidden);
        assert!(back.sheets[1].hidden);
        assert_eq!(back.sheets[0].cells[..2], parsed.sheets[0].cells);
        assert_eq!(back.sheets[1].cells[0], parsed.sheets[1].cells[0]);
        assert_eq!(back.sheets[0].cells[2].1.value, "reviewed");
        assert_eq!(back.sheets[1].cells[1].1.value, "7");
        assert_eq!(
            back.sheets[1].cells[0].1.formula.as_deref(),
            Some("of:=[Inventory.A1]+1")
        );
        assert_eq!(
            dates.into_iter().collect::<Vec<_>>(),
            ["Holiday", "Inherited", "Local", "Next"]
        );
        let mut archive = ZipArchive::new(Cursor::new(out)).unwrap();
        let mut xml = String::new();
        archive
            .by_name("content.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert_eq!(xml.matches("<office:automatic-styles").count(), 1);
        assert_eq!(xml.matches(" &amp; ").count(), 1);
        assert!(xml.contains(r#":textual="true""#));
        assert!(xml.contains(r#":country="FR""#));
        assert!(!xml.contains("Unused"));
    }

    assert!(stale.set_sheet_hidden(&ids[1], false));
    assert!(stale.set_cell(&ids[1], "A1", CellInput::number("9")));
    let (edited, dates) =
        OdsCodec::parse_with_date_styles(&OdsCodec.export(&stale).unwrap()).unwrap();
    assert!(!edited.sheets[1].hidden);
    assert_eq!(edited.sheets[1].cells[0].1, CellInput::number("9"));
    assert!(!dates.contains("Next"));
    assert!(dates.contains("Local"));
}

#[test]
fn ods_cell_cdata_keeps_literal_text_in_order() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let content = content
        .replace("Apples", "<![CDATA[税 <1> &amp;]]>")
        .replace(
            "Rates",
            "A&amp;<![CDATA[B\r\nC]]><text:span><![CDATA[<D>]]></text:span>E",
        );
    let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
    let wb = imp(&OdsCodec, &bytes);
    for package in [bytes, OdsCodec.export(&wb).unwrap()] {
        let parsed = OdsCodec::parse(&package).unwrap();
        assert_eq!(parsed.sheets[0].cells[0].1.value, "税 <1> &amp;");
        assert_eq!(parsed.sheets[1].cells[0].1.value, "A&B\nC<D>E");
        assert!(parsed.sheets[1].hidden);
    }
}

#[test]
fn ods_foreign_cell_attributes_cannot_shadow_values_or_formulas() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let content = content.replace("office:version", r#"xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" office:version"#);
    for attrs in [
        r#"x:value="99" x:formula="of:=99" o:value="7" t:formula="of:=3+4""#,
        r#"o:value="7" t:formula="of:=3+4" x:value="99" x:formula="of:=99""#,
    ] {
        let content = content.replace(r#"office:value-type="string"><text:p>Rates</text:p>"#, &format!(r#"{attrs} o:value-type="float">"#))
            .replace(r#"office:value-type="string"><text:p>Apples"#, r#"x:value-type="float" x:value="1" x:string-value="discard" x:formula="of:=1" office:value-type="string"><text:p>Apples"#);
        let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
        let wb = imp(&OdsCodec, &bytes);
        for package in [bytes, OdsCodec.export(&wb).unwrap()] {
            let parsed = OdsCodec::parse(&package).unwrap();
            let cell = &parsed.sheets[1].cells[0].1;
            assert_eq!(cell.value, "7");
            assert_eq!(cell.formula.as_deref(), Some("of:=3+4"));
            assert_eq!(parsed.sheets[0].cells[0].1, CellInput::text("Apples"));
        }
    }
}

#[test]
fn ods_typed_attributes_use_the_office_namespace() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let content = content.replace("<table:table-column/>", r#"<table:table-column t:number-columns-repeated="4"/>"#)
        .replace(r#"<table:table-cell office:value-type="string"><text:p>Rates</text:p></table:table-cell>"#,
            r#"<table:table-cell x:number-columns-repeated="4" office:value-type="boolean" x:boolean-value="false" office:boolean-value="true"/>
            <table:table-cell office:value-type="date" x:date-value="invalid" office:date-value="2024-02-29"/>
            <table:table-cell office:value-type="time" x:time-value="invalid" office:time-value="PT1H"/>
            <table:table-cell office:value-type="string" x:string-value="wrong" office:string-value="right"/>"#);
    let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
    let parsed = OdsCodec::parse(&bytes).unwrap();
    let values: Vec<_> = parsed.sheets[1]
        .cells
        .iter()
        .map(|(addr, cell)| (addr.as_str(), cell.value.as_str()))
        .collect();
    assert_eq!(
        values,
        [
            ("A1", "true"),
            ("B1", "2024-02-29"),
            ("C1", "PT1H"),
            ("D1", "right")
        ]
    );
}

#[test]
fn ods_foreign_paragraphs_never_supply_cell_text() {
    let (content, styles) = visibility_parts(HIDE, "", CHILD, "Local");
    let content = content.replace(
        "<text:p>Apples</text:p>",
        r#"<x:p><![CDATA[foreign]]></x:p><p:p xmlns:p="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><![CDATA[été & 李]]></p:p><x:p>foreign</x:p>"#,
    );
    let bytes = styled_ods(content.as_bytes(), styles.as_bytes());
    let wb = imp(&OdsCodec, &bytes);
    for package in [bytes, OdsCodec.export(&wb).unwrap()] {
        let parsed = OdsCodec::parse(&package).unwrap();
        assert_eq!(parsed.sheets[0].cells[0].1, CellInput::text("été & 李"));
    }
}

const CALENDAR: &str = r#"<n:date-style s:name="D"><n:year/><n:month/><n:day/></n:date-style>
    <s:style s:name="ce1" s:family="table-cell" s:data-style-name="D"/>"#;
const QUANTITY: &str = r#"<n:number-style s:name="N"><n:number n:min-integer-digits="1"/></n:number-style>
    <s:style s:name="ce1" s:family="table-cell" s:data-style-name="N"/>"#;

// Independent ODF packages, each with its own names and optional common styles.
fn append_package(sheet: &str, common: &str, automatic: &str) -> Vec<u8> {
    package_with_reference(sheet, common, automatic, "ce1")
}

fn package_with_reference(sheet: &str, common: &str, automatic: &str, reference: &str) -> Vec<u8> {
    let ns = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
        xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
        xmlns:n="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0"
        xmlns:t="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
        xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" office:version="1.2""#;
    let content = format!(
        r#"<office:document-content {ns}><office:automatic-styles>{automatic}</office:automatic-styles>
        <office:body><office:spreadsheet><t:table t:name="{sheet}"><t:table-column t:number-columns-repeated="3"/>
        <t:table-row><t:table-cell t:style-name="{reference}" office:value-type="float" office:value="45351" t:number-columns-repeated="2"/>
        <t:table-cell t:style-name="{reference}" office:value-type="float" office:value="45352" t:formula="of:=[.A1]+1"/></t:table-row>
        </t:table></office:spreadsheet></office:body></office:document-content>"#
    );
    if !common.is_empty() {
        let styles = format!(
            "<office:document-styles {ns}><office:styles>{common}</office:styles></office:document-styles>"
        );
        return styled_ods(content.as_bytes(), styles.as_bytes());
    }
    zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.spreadsheet".to_vec()),
        ("content.xml", content.into_bytes()),
        ("META-INF/manifest.xml", br#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#.to_vec()),
    ])
}

fn check_appended_formats(inputs: &[(&str, &str, &str, bool)]) {
    let mut wb = Workbook::new();
    for (index, &(name, common, automatic, _)) in inputs.iter().enumerate() {
        let before = wb.materialize();
        OdsCodec
            .import(&append_package(name, common, automatic), &mut wb)
            .unwrap();
        wb = Workbook::load(&wb.save()).unwrap();
        assert_eq!(wb.materialize().sheets[..index], before.sheets);
        let out = OdsCodec.export(&wb).unwrap();
        let (back, dates) = OdsCodec::parse_with_date_styles(&out).unwrap();
        assert_eq!(back.sheets.len(), index.saturating_add(1));
        for (sheet, &(expected, _, _, date)) in back.sheets.iter().zip(inputs) {
            assert_eq!(sheet.name, expected);
            assert_eq!(sheet.cells.len(), 3);
            let style = sheet.cells[0].1.style.as_deref().unwrap();
            assert_eq!(dates.contains(style), date, "{expected} on append {name}");
            for (_, cell) in &sheet.cells {
                assert_eq!(cell.cell_type, CellType::Number);
                assert_eq!(cell.style.as_deref(), Some(style));
                assert_eq!(
                    cell.value,
                    if cell.formula.is_some() {
                        "45352"
                    } else {
                        "45351"
                    }
                );
            }
            assert_eq!(sheet.cells[2].1.formula.as_deref(), Some("of:=[.A1]+1"));
        }
    }
}

#[test]
fn ods_append_day_then_quantity() {
    check_appended_formats(&[("Day", "", CALENDAR, true), ("Qty", "", QUANTITY, false)]);
}

#[test]
fn ods_append_quantity_then_day() {
    check_appended_formats(&[("Qty", "", QUANTITY, false), ("Day", "", CALENDAR, true)]);
}

#[test]
fn ods_append_resolves_common_parents_and_automatic_overrides_per_package() {
    let parent = CALENDAR.replace("ce1", "Parent");
    let child = r#"<s:style s:name="ce1" s:family="table-cell" s:parent-style-name="Parent"/>"#;
    let numeric = QUANTITY.replace("\"N\"", "\"D\"");
    let inherited = format!(
        r#"{child}<n:number-style s:name="D"><n:number n:min-integer-digits="1"/></n:number-style>"#
    );
    let missing = r#"<s:style s:name="ce1" s:family="table-cell" s:data-style-name="D"/>"#;
    let cases = [
        ("Overridden", CALENDAR, numeric.as_str(), false),
        ("Local", numeric.as_str(), CALENDAR, true),
        ("Child", parent.as_str(), inherited.as_str(), true),
        ("CommonQty", numeric.as_str(), "", false),
        ("CommonDate", CALENDAR, "", true),
        ("Missing", "", missing, false),
        ("Again", "", CALENDAR, true),
    ];
    check_appended_formats(&cases);
    let mut reversed = cases;
    reversed.reverse();
    check_appended_formats(&reversed);
}

#[test]
fn ods_append_keeps_destination_bindings_and_distinct_calendar_patterns() {
    let mut wb = imp(&OdsCodec, &append_package("First", CALENDAR, ""));
    let common = wb.preserved_part("ods/part/styles.xml").unwrap();
    let id = wb.sheet_ids_in_order()[0].clone();
    assert!(wb.set_cell(&id, "D1", CellInput::number("45351").with_style("cell1")));
    assert!(wb.set_sheet_hidden(&id, true));
    wb.set_prop("title", "Original");
    let mut peer = wb.fork();
    assert!(peer.set_cell(&id, "E1", CellInput::text("peer edit")));
    let other = CALENDAR.replace("<n:year/>", "<n:year/><n:text> / </n:text>");
    OdsCodec
        .import(&append_package("Other", QUANTITY, &other), &mut wb)
        .unwrap();
    wb.merge(&mut peer);
    peer.merge(&mut wb);
    assert_eq!(wb.materialize(), peer.materialize());
    let loaded = Workbook::load(&wb.save()).unwrap();
    assert_eq!(
        loaded.preserved_part("ods/part/styles.xml").unwrap(),
        common
    );
    assert_eq!(loaded.doc_prop("title").as_deref(), Some("Original"));
    let out = OdsCodec.export(&loaded).unwrap();
    let (back, dates) = OdsCodec::parse_with_date_styles(&out).unwrap();
    assert_eq!(back.preserved["styles.xml"], common);
    let first = &back.sheets[0];
    assert!(first.hidden);
    assert_eq!(first.cells[0].1.style.as_deref(), Some("ce1"));
    assert_eq!(
        first.cells[3].1,
        CellInput::number("45351").with_style("cell1")
    );
    assert_eq!(first.cells[4].1, CellInput::text("peer edit"));
    assert!(!dates.contains("cell1"));
    assert!(dates.contains("ce1"));
    let other_style = back.sheets[1].cells[0].1.style.as_deref().unwrap();
    assert_ne!(other_style, "ce1");
    assert!(dates.contains(other_style));
    let mut archive = ZipArchive::new(Cursor::new(&out)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("content.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert_eq!(xml.matches(" / ").count(), 1);
    assert!(!xml.contains(r#"style:data-style-name="D""#));
    let reopened = imp(&OdsCodec, &out);
    let again = OdsCodec.export(&reopened).unwrap();
    assert_eq!(
        OdsCodec::parse_with_date_styles(&again).unwrap(),
        (back, dates)
    );
}

#[test]
fn ods_append_rejects_ambiguous_or_incomplete_inputs_before_changes() {
    let mut wb = imp(&OdsCodec, &append_package("Original", "", CALENDAR));
    let before = wb.materialize();
    let exported = OdsCodec.export(&wb).unwrap();
    let history = wb.versions().len();
    for invalid in [
        format!("{CALENDAR}{QUANTITY}"),
        format!(r#"{CALENDAR}<n:number-style s:name="D"><n:number/></n:number-style>"#),
        format!(r#"{CALENDAR}<s:style s:family="table-cell" s:name="ce1">"#),
    ] {
        assert!(
            OdsCodec
                .import(&append_package("Collision", "", &invalid), &mut wb)
                .is_err()
        );
        assert_eq!(wb.materialize(), before);
        assert_eq!(wb.versions().len(), history);
        assert_eq!(OdsCodec.export(&wb).unwrap(), exported);
    }
}

#[test]
fn ods_append_incomplete_override_never_exposes_common_calendar() {
    let incomplete = r#"<n:date-style s:name="D"/><s:style s:name="ce1" s:family="table-cell" s:data-style-name="D"/>"#;
    check_appended_formats(&[
        ("Incomplete", CALENDAR, incomplete, false),
        ("Day", "", CALENDAR, true),
    ]);
}

fn merged_imports(other: &str, definition: &str, reference: &str, other_is_date: bool) {
    let mut base = Workbook::new();
    let seed = base.add_sheet("Existing");
    assert!(base.set_cell(&seed, "A1", CellInput::text("kept")));
    let mut peer = base.fork();
    assert_ne!(base.actor_hex(), peer.actor_hex());
    OdsCodec
        .import(&append_package("Day", "", CALENDAR), &mut base)
        .unwrap();
    OdsCodec
        .import(
            &package_with_reference(other, "", definition, reference),
            &mut peer,
        )
        .unwrap();
    let day = base.sheet_ids_in_order()[1].clone();
    let second = peer.sheet_ids_in_order()[1].clone();
    assert_ne!(day, second);
    for (wb, id, style, date) in [
        (&base, &day, "ce1", true),
        (&peer, &second, reference, other_is_date),
    ] {
        assert_eq!(wb.cell(id, "A1").unwrap().style.as_deref(), Some(style));
        let (opened, dates) =
            OdsCodec::parse_with_date_styles(&OdsCodec.export(wb).unwrap()).unwrap();
        assert_eq!(opened.sheets[1].cells[0].1.style.as_deref(), Some(style));
        assert_eq!(dates.contains(style), date);
    }
    let left = base.save();
    let right = peer.save();
    let mut outputs = Vec::new();
    for (a, b) in [(&left, &right), (&right, &left)] {
        let mut merged = Workbook::load(a).unwrap();
        merged.merge(&mut Workbook::load(b).unwrap());
        let mut loaded = Workbook::load(&merged.save()).unwrap();
        let export = OdsCodec.export(&loaded).unwrap();
        outputs.push(export.clone());
        assert!(loaded.set_cell(&seed, "B1", CellInput::text("after merge")));
        let mut edited = Workbook::load(&loaded.save()).unwrap();
        assert_eq!(edited.cell(&seed, "B1").unwrap().value, "after merge");
        for out in [export, OdsCodec.export(&edited).unwrap()] {
            let (back, dates) = OdsCodec::parse_with_date_styles(&out).unwrap();
            assert_eq!(back.sheets.len(), 3);
            assert_eq!(back.sheets[0].cells[0].1.value, "kept");
            for (name, date) in [("Day", true), (other, other_is_date)] {
                let sheet = back.sheets.iter().find(|s| s.name == name).unwrap();
                assert_eq!(sheet.cells[0].1.value, "45351");
                assert_eq!(sheet.cells[1].1.value, "45351");
                assert_eq!(sheet.cells[2].1.formula.as_deref(), Some("of:=[.A1]+1"));
                for (_, cell) in &sheet.cells {
                    assert_eq!(dates.contains(cell.style.as_ref().unwrap()), date, "{name}");
                }
            }
        }
        assert!(edited.set_cell(&day, "A1", CellInput::number("9")));
        edited.clear_cell(&day, "B1");
        edited.clear_cell(&day, "C1");
        let loaded = Workbook::load(&edited.save()).unwrap();
        let out = OdsCodec.export(&loaded).unwrap();
        let (back, dates) = OdsCodec::parse_with_date_styles(&out).unwrap();
        let changed = back.sheets.iter().find(|s| s.name == "Day").unwrap();
        assert_eq!(changed.cells, [("A1".into(), CellInput::number("9"))]);
        assert_eq!(dates.len(), usize::from(other_is_date));
        let untouched = back.sheets.iter().find(|s| s.name == other).unwrap();
        assert_eq!(
            dates.contains(untouched.cells[0].1.style.as_ref().unwrap()),
            other_is_date
        );
        assert_eq!(loaded.cell(&second, "A1").unwrap().value, "45351");
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn ods_merged_imports_keep_same_named_dates_and_quantities_separate() {
    merged_imports("Qty", QUANTITY, "ce1", false);
}

#[test]
fn ods_merged_imports_retain_both_distinct_calendars() {
    let other = CALENDAR
        .replace("ce1", "OtherStyle")
        .replace("\"D\"", "\"Day2\"");
    merged_imports("Other", &other, "OtherStyle", true);
}

fn edit_common_style(common: &str, automatic: &str, address: &str) {
    let input = append_package("Budget", common, automatic);
    let (parsed, initial) = OdsCodec::parse_with_date_styles(&input).unwrap();
    assert!(initial.contains("Holiday"));
    assert!(!initial.contains("ce1"));
    let mut wb = imp(&OdsCodec, &input);
    let id = wb.sheet_ids_in_order()[0].clone();
    let value = CellInput::number("45351").with_style("Holiday");
    assert!(wb.set_cell(&id, address, value.clone()));
    let loaded = Workbook::load(&wb.save()).unwrap();
    let bytes = OdsCodec.export(&loaded).unwrap();
    let (back, dates) = OdsCodec::parse_with_date_styles(&bytes).unwrap();
    assert_eq!(back.preserved["styles.xml"], parsed.preserved["styles.xml"]);
    let cells = &back.sheets[0].cells;
    assert_eq!(cells.iter().find(|(r, _)| r == address).unwrap().1, value);
    assert!(
        dates.contains("Holiday"),
        "{address} calendar styles {dates:?}"
    );
    assert!(!dates.contains("ce1"));
    assert_eq!(cells[1..3], parsed.sheets[0].cells[1..3]);
}

#[test]
fn ods_later_common_style_on_new_cell() {
    edit_common_style(&CALENDAR.replace("ce1", "Holiday"), QUANTITY, "D1");
}

#[test]
fn ods_later_common_style_replaces_existing_number_format() {
    let holiday = CALENDAR.replace("ce1", "Holiday");
    edit_common_style(&format!("{QUANTITY}{holiday}"), "", "A1");
}

#[test]
fn ods_later_common_style_independent_of_data_style_name() {
    let holiday = CALENDAR
        .replace("ce1", "Holiday")
        .replace("\"D\"", "\"OtherDate\"");
    edit_common_style(&holiday, QUANTITY, "A1");
}

#[test]
fn ods_later_common_style_ignores_unused_automatic_shadows() {
    let common = CALENDAR.replace("ce1", "Parent");
    let common = format!(
        r#"{common}<s:style s:name="Holiday" s:family="table-cell" s:parent-style-name="Parent"/>"#
    );
    let automatic = format!(
        r#"{QUANTITY}<s:style s:name="Holiday" s:family="table-cell" s:data-style-name="N"/>{}"#,
        CALENDAR.replace("ce1", "Discarded")
    );
    let mut wb = imp(&OdsCodec, &append_package("Budget", &common, &automatic));
    let id = wb.sheet_ids_in_order()[0].clone();
    assert!(wb.set_cell(&id, "D1", CellInput::number("45351").with_style("Holiday")));
    assert!(wb.set_cell(
        &id,
        "E1",
        CellInput::number("45351").with_style("Discarded")
    ));
    let loaded = Workbook::load(&wb.save()).unwrap();
    let (back, dates) =
        OdsCodec::parse_with_date_styles(&OdsCodec.export(&loaded).unwrap()).unwrap();
    assert_eq!(back.sheets[0].cells[3].1.style.as_deref(), Some("Holiday"));
    assert!(dates.contains("Holiday"));
    assert_eq!(
        back.sheets[0].cells[4].1.style.as_deref(),
        Some("Discarded")
    );
    assert!(!dates.contains("Discarded"));
}

#[test]
fn ods_later_common_style_keeps_each_merged_source_scope() {
    let mut base = Workbook::new();
    let id = base.add_sheet("Existing");
    assert!(base.set_cell(&id, "A1", CellInput::text("kept")));
    let mut peer = base.fork();
    let days = CALENDAR.replace("ce1", "Holiday");
    let counts = QUANTITY.replace("ce1", "Holiday").replace("\"N\"", "\"D\"");
    OdsCodec
        .import(&append_package("Days", &days, QUANTITY), &mut base)
        .unwrap();
    OdsCodec
        .import(&append_package("Counts", &counts, QUANTITY), &mut peer)
        .unwrap();
    let day = base.sheet_ids_in_order()[1].clone();
    let count = peer.sheet_ids_in_order()[1].clone();
    let a = base.save();
    let b = peer.save();
    let mut outputs = Vec::new();
    for (left, right) in [(&a, &b), (&b, &a)] {
        let mut wb = Workbook::load(left).unwrap();
        wb.merge(&mut Workbook::load(right).unwrap());
        for sheet in [&day, &count] {
            assert!(wb.set_cell(
                sheet,
                "D1",
                CellInput::number("45351").with_style("Holiday")
            ));
        }
        let loaded = Workbook::load(&wb.save()).unwrap();
        let bytes = OdsCodec.export(&loaded).unwrap();
        let (back, dates) = OdsCodec::parse_with_date_styles(&bytes).unwrap();
        assert_eq!(back.sheets[0].cells[0].1.value, "kept");
        for (name, expected) in [("Days", true), ("Counts", false)] {
            let sheet = back.sheets.iter().find(|s| s.name == name).unwrap();
            let cell = &sheet.cells[3].1;
            assert_eq!(cell.value, "45351");
            assert_eq!(cell.cell_type, CellType::Number);
            assert_eq!(
                dates.contains(cell.style.as_ref().unwrap()),
                expected,
                "{name}"
            );
            assert!(!dates.contains(sheet.cells[0].1.style.as_ref().unwrap()));
        }
        outputs.push(bytes);
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn ods_initially_unstyled_import_cannot_borrow_another_sources_calendar() {
    let days = CALENDAR.replace("ce1", "Holiday");
    let mut wb = imp(&OdsCodec, &append_package("Days", &days, QUANTITY));
    let (content, styles) = visibility_parts(HIDE, "", "", "Base");
    OdsCodec
        .import(&styled_ods(content.as_bytes(), styles.as_bytes()), &mut wb)
        .unwrap();
    let ids = wb.sheet_ids_in_order();
    for sheet in &ids {
        assert!(wb.set_cell(
            sheet,
            "D1",
            CellInput::number("45351").with_style("Holiday")
        ));
    }
    let loaded = Workbook::load(&wb.save()).unwrap();
    let (back, dates) =
        OdsCodec::parse_with_date_styles(&OdsCodec.export(&loaded).unwrap()).unwrap();
    assert_eq!(back.sheets.len(), 3);
    assert!(back.sheets[2].hidden);
    for sheet in &back.sheets {
        let cell = &sheet
            .cells
            .iter()
            .find(|(address, _)| address == "D1")
            .unwrap()
            .1;
        assert_eq!(cell.value, "45351");
        assert_eq!(
            dates.contains(cell.style.as_ref().unwrap()),
            sheet.name == "Days",
            "{}",
            sheet.name
        );
    }
}
