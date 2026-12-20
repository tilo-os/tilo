//! `LibreOffice` Calc `.ods` import and export, through
//! tilo-doc's [`OdsCodec`]: reading shares the bounded, XXE-hardened package reader and
//! the [`SheetTable`] materialisation of [`crate::xlsx`] (formulas come back
//! from each cell's `table:formula`, normalised to A1). Writing emits a
//! snapshot of the tables — values, live formulas in ODF `of:=SUM([.A1:.A3])`
//! form, and a small set of named styles for currency/percent/date cells,
//! declared in `styles.xml`.

use std::collections::BTreeMap;

use tilo_doc_codecs::OdsCodec;
use tilo_doc_codecs::ods::common_styles_part;

use crate::model::CellFormat;
use crate::xlsx::SheetTable;
use tilo_formats::{Currency, DateStyle};

pub fn parse_ods(bytes: &[u8]) -> anyhow::Result<Vec<SheetTable>> {
    let (parsed, dates) = OdsCodec::parse_with_date_styles(bytes)?;
    let formats = dates
        .into_iter()
        .map(|name| (name, CellFormat::Date(DateStyle::Iso)))
        .collect();
    let mut names = BTreeMap::new();
    for sheet in &parsed.sheets {
        names
            .entry(sheet.name.to_lowercase())
            .and_modify(|name| *name = None)
            .or_insert_with(|| Some(sheet.name.clone()));
    }
    crate::xlsx::tables_from_parsed(parsed.sheets, &formats, &|raw| {
        from_ods_formula(raw, &names)
    })
}

/// Reject unsupported Excel syntax before computing caches or rewriting A1
/// references. In `Stock[A1]`, A1 names a table column and must stay intact.
pub(super) fn export_ods(book: &crate::Book) -> anyhow::Result<Vec<u8>> {
    for (number, sheet) in (1..).zip(&book.sheets) {
        for (address, raw) in &sheet.cells {
            if raw.trim_start().starts_with('=')
                && has_bracket_reference(raw)
                && sheet.format(address) != CellFormat::Text
            {
                anyhow::bail!(
                    "Cannot export ODS because sheet {number}, cell {address} uses an unsupported bracketed reference. Save as XLSX to keep the formula."
                );
            }
        }
    }
    ods_bytes(&crate::tables(book))
}

fn has_bracket_reference(formula: &str) -> bool {
    if !formula.contains(['[', ']']) {
        return false;
    }
    // Only string literals may contain literal brackets. A double quote in
    // a quoted sheet name is part of the name. Doubled quotes toggle twice.
    let mut literal = false;
    let mut sheet = false;
    for ch in formula.chars() {
        match ch {
            '"' if !sheet => literal = !literal,
            '\'' if !literal => sheet = !sheet,
            '[' | ']' if !literal => return true,
            _ => {}
        }
    }
    false
}

fn ods_bytes(tables: &[SheetTable]) -> anyhow::Result<Vec<u8>> {
    // Translate on the private snapshot so an unsupported range can report
    // its cell and stop the entire export before writing the package.
    let mut snap = crate::xlsx::snapshot_of(tables, cell_style, str::to_owned);
    for (number, sheet) in (1..).zip(&mut snap.sheets) {
        for cell in &mut sheet.cells {
            if let Some(formula) = &mut cell.formula {
                let Some(converted) = to_ods_formula(formula) else {
                    anyhow::bail!(
                        "Cannot export ODS because sheet {number}, cell {} references entire rows or columns.",
                        cell.reference
                    );
                };
                *formula = converted;
            }
        }
    }
    let preserved = BTreeMap::from([("styles.xml".to_string(), common_styles_part(NUMBER_STYLES))]);
    Ok(OdsCodec::export_snapshot(&snap, &preserved)?)
}

/// The named cell style (declared in [`NUMBER_STYLES`]) for a numeric cell's
/// format, if it has one.
fn cell_style(cell: &crate::xlsx::ImportedCell) -> Option<String> {
    let name = match cell.format {
        CellFormat::Currency(currency) => currency_cell_style(currency),
        CellFormat::Percent => "coPct",
        CellFormat::Date(_) => "coDate",
        _ => return None,
    };
    Some(name.to_string())
}

const NUMBER_STYLES: &str = r#"<number:currency-style style:name="ceUSD"><number:currency-symbol>$</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceEUR"><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/><number:text> </number:text><number:currency-symbol>€</number:currency-symbol></number:currency-style><number:currency-style style:name="ceGBP"><number:currency-symbol>£</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceJPY"><number:currency-symbol>¥</number:currency-symbol><number:number number:decimal-places="0" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceCNY"><number:currency-symbol>¥</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceCHF"><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/><number:text> CHF</number:text></number:currency-style><number:currency-style style:name="ceINR"><number:currency-symbol>₹</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceCAD"><number:currency-symbol>$</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:currency-style style:name="ceAUD"><number:currency-symbol>$</number:currency-symbol><number:number number:decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:currency-style><number:percentage-style style:name="cePct"><number:number number:decimal-places="2" number:min-integer-digits="1"/><number:text>%</number:text></number:percentage-style><number:date-style style:name="ceDate"><number:year number:style="long"/><number:text>-</number:text><number:month number:style="long"/><number:text>-</number:text><number:day number:style="long"/></number:date-style><style:style style:name="coUSD" style:family="table-cell" style:data-style-name="ceUSD"/><style:style style:name="coEUR" style:family="table-cell" style:data-style-name="ceEUR"/><style:style style:name="coGBP" style:family="table-cell" style:data-style-name="ceGBP"/><style:style style:name="coJPY" style:family="table-cell" style:data-style-name="ceJPY"/><style:style style:name="coCNY" style:family="table-cell" style:data-style-name="ceCNY"/><style:style style:name="coCHF" style:family="table-cell" style:data-style-name="ceCHF"/><style:style style:name="coINR" style:family="table-cell" style:data-style-name="ceINR"/><style:style style:name="coCAD" style:family="table-cell" style:data-style-name="ceCAD"/><style:style style:name="coAUD" style:family="table-cell" style:data-style-name="ceAUD"/><style:style style:name="coPct" style:family="table-cell" style:data-style-name="cePct"/><style:style style:name="coDate" style:family="table-cell" style:data-style-name="ceDate"/>"#;

fn currency_cell_style(currency: Currency) -> &'static str {
    match currency {
        Currency::USD => "coUSD",
        Currency::EUR => "coEUR",
        Currency::GBP => "coGBP",
        Currency::JPY => "coJPY",
        Currency::CNY => "coCNY",
        Currency::CHF => "coCHF",
        Currency::INR => "coINR",
        Currency::CAD => "coCAD",
        Currency::AUD => "coAUD",
    }
}

/// Only the ODS reader translates bracketed references in formula bodies.
fn from_ods_formula(reported: &str, names: &BTreeMap<String, Option<String>>) -> String {
    let formula = reported.trim();
    let body = ["of:", "oooc:", "msoxl:"]
        .into_iter()
        .find_map(|prefix| formula.strip_prefix(prefix))
        .unwrap_or(formula)
        .trim_start();
    let body = body.strip_prefix('=').unwrap_or(body);
    if body.contains(['[', ']']) {
        format!("={}", crate::refs::from_ods(body, names))
    } else {
        format!("={body}")
    }
}

/// Write both ends of a range with their sheet name and cell anchors.
/// The same scanner as copy and rename skips literals and function names.
fn to_ods_formula(app_formula: &str) -> Option<String> {
    use crate::refs::{Moved, Ref, rewrite_refs};
    let mut supported = true;
    let converted = rewrite_refs(app_formula, &mut |sheet, reference| {
        let name = sheet
            .map(crate::refs::formula_sheet_name)
            .unwrap_or_default();
        let address = match reference {
            Ref::Cell(cell) => format!("[{name}.{}]", cell.render(cell.addr)),
            Ref::Range(first, _, last) => format!(
                "[{name}.{}:{name}.{}]",
                first.render(first.addr),
                last.render(last.addr)
            ),
            // Our ODS reader only understands finite rectangles. Clipping
            // to the current extent would change the meaning of future edits.
            Ref::Lines(..) => {
                supported = false;
                return Moved::Kept;
            }
        };
        Moved::Whole(address)
    });
    supported.then(|| format!("of:{converted}"))
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "tests intentionally assert exact values")]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test fixtures"
)]
mod tests {
    use super::*;
    use crate::model::CellValue;
    use crate::xlsx::ImportedCell;
    use std::io::Read;

    fn cell(raw: &str, format: CellFormat) -> ImportedCell {
        ImportedCell::value(raw.into(), format)
    }

    fn sample_table() -> SheetTable {
        SheetTable {
            name: "Budget".into(),
            hidden: false,
            rows: vec![
                vec![
                    Some(cell("Item", CellFormat::Text)),
                    Some(cell("Cost", CellFormat::Text)),
                ],
                vec![
                    Some(cell("Rent", CellFormat::Text)),
                    Some(cell("1200", CellFormat::Currency(Currency::USD))),
                ],
                vec![
                    Some(cell("Tax rate", CellFormat::Text)),
                    Some(cell("0.21", CellFormat::Percent)),
                ],
            ],
        }
    }

    fn written_part(tables: &[SheetTable], part: &str) -> String {
        let bytes = ods_bytes(tables).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = String::new();
        archive
            .by_name(part)
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        out
    }

    #[test]
    fn date_format_preserves_numeric_and_formula_cells() {
        let date = CellFormat::Date(DateStyle::Iso);
        let table = SheetTable {
            name: "Dates".into(),
            hidden: false,
            rows: vec![vec![
                Some(cell("45351", date)),
                Some(ImportedCell {
                    formula: Some("=A1+1".into()),
                    ..cell("45352", date)
                }),
                Some(cell("45351", CellFormat::General)),
                Some(cell("45351", CellFormat::Text)),
            ]],
        };
        let bytes = ods_bytes(std::slice::from_ref(&table)).unwrap();
        let loaded = parse_ods(&bytes).unwrap();
        assert_eq!(loaded[0].rows, table.rows);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "cases merged from separate tests; each case stays self-contained"
    )]
    fn ods_round_trips_values_styles_and_formulas() {
        {
            let back =
                parse_ods(&ods_bytes(std::slice::from_ref(&sample_table())).unwrap()).unwrap();
            assert_eq!(back.len(), 1);
            assert_eq!(back[0].name, "Budget");
            assert_eq!(back[0].rows[0][0].as_ref().unwrap().raw, "Item");
            let rent = back[0].rows[1][1].as_ref().unwrap();
            assert_eq!(rent.raw.parse::<f64>().unwrap(), 1200.0);
            let rate = back[0].rows[2][1].as_ref().unwrap();
            assert!((rate.raw.parse::<f64>().unwrap() - 0.21).abs() < 1e-9);
        }

        {
            for (currency, style) in [
                (Currency::USD, "coUSD"),
                (Currency::EUR, "coEUR"),
                (Currency::GBP, "coGBP"),
                (Currency::JPY, "coJPY"),
                (Currency::CNY, "coCNY"),
                (Currency::CHF, "coCHF"),
                (Currency::INR, "coINR"),
                (Currency::CAD, "coCAD"),
                (Currency::AUD, "coAUD"),
            ] {
                let table = SheetTable {
                    name: "S".into(),
                    hidden: false,
                    rows: vec![vec![Some(cell("12.5", CellFormat::Currency(currency)))]],
                };
                let xml = written_part(std::slice::from_ref(&table), "content.xml");
                assert!(
                    xml.contains(&format!(r#"table:style-name="{style}""#)),
                    "{currency:?} used the wrong ODF style: {xml}"
                );
            }
            let styles = written_part(&[sample_table()], "styles.xml");
            assert!(styles.contains("<number:currency-symbol>€</number:currency-symbol>"));
            assert!(styles.contains("<number:currency-symbol>₹</number:currency-symbol>"));
            assert!(styles.contains(r#"style:name="coPct""#));
        }

        {
            use crate::model::Addr;
            use std::collections::HashMap;

            let mut raw: HashMap<Addr, String> = HashMap::new();
            raw.insert((0, 0), "5".into());
            raw.insert((0, 1), "7".into());
            raw.insert((0, 2), "=SUM(A1:A2)".into()); // 12
            raw.insert((0, 3), "=A3*2".into()); // 24
            let fmt: HashMap<Addr, CellFormat> = HashMap::new();
            let values = crate::calc::recalculate(&raw);
            let table = SheetTable::from_cells(
                "Calc",
                &raw,
                &fmt,
                &values,
                &std::collections::HashSet::new(),
            );

            let back = parse_ods(&ods_bytes(std::slice::from_ref(&table)).unwrap()).unwrap();

            assert_eq!(
                back[0].rows[2][0].as_ref().unwrap().formula.as_deref(),
                Some("=SUM(A1:A2)")
            );
            assert_eq!(
                back[0].rows[3][0].as_ref().unwrap().formula.as_deref(),
                Some("=A3*2")
            );

            let mut reimported: HashMap<Addr, String> = HashMap::new();
            for (r, row) in back[0].rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    if let Some(cell) = cell {
                        let raw = cell.formula.clone().unwrap_or_else(|| cell.raw.clone());
                        if !raw.is_empty() {
                            reimported.insert((c as u32, r as u32), raw);
                        }
                    }
                }
            }
            let recomputed = crate::calc::recalculate(&reimported);
            assert_eq!(recomputed.get(&(0, 2)), Some(&CellValue::Number(12.0)));
            assert_eq!(recomputed.get(&(0, 3)), Some(&CellValue::Number(24.0)));
        }

        {
            let from_ods_formula = |raw: &str| super::from_ods_formula(raw, &BTreeMap::new());
            assert_eq!(from_ods_formula("of:=SUM([.A1:.A3])"), "=SUM(A1:A3)");
            assert_eq!(from_ods_formula("of:=[.B2]+[.C2]"), "=B2+C2");
            assert_eq!(from_ods_formula("of:=[.$A$1]"), "=$A$1");
            assert_eq!(to_ods_formula("=SUM(A1:A3)").unwrap(), "of:=SUM([.A1:.A3])");
            assert_eq!(to_ods_formula("=B2+C2").unwrap(), "of:=[.B2]+[.C2]");
            assert_eq!(to_ods_formula("=A1*2").unwrap(), "of:=[.A1]*2");
        }

        {
            let mut table = sample_table();
            table.name = "Budget <&> \"Q1\"".into();
            table.rows.push(vec![Some(ImportedCell {
                formula: Some("=SUM(A1:A2)".into()),
                ..cell("12", CellFormat::General)
            })]);
            let xml = written_part(std::slice::from_ref(&table), "content.xml");
            assert!(xml.contains("office:spreadsheet"));
            assert!(xml.contains(r#"table:name="Budget &lt;&amp;&gt; &quot;Q1&quot;""#));
            assert!(xml.contains(r#"office:value="1200""#));
            assert!(
                xml.contains(r#"table:formula="of:=SUM([.A1:.A2])""#),
                "missing formula attr in: {xml}"
            );
            assert!(xml.contains(r#"office:value="12""#));
        }
    }
}

#[cfg(test)]
mod reference_tests {
    use super::*;
    use crate::{Book, Format, addr_to_a1, export, import, values};
    use std::fmt::Write as _;
    use std::io::{Cursor, Write};

    // The producer's formula, the Sheets input, the result, and the exported ODF.
    const CASES: &[(&str, &str, &str, &str)] = &[
        ("[.A1]+1", "=A1+1", "3", "[.A1]+1"),
        (
            "[Inventory.A1]+1",
            "=Inventory!A1+1",
            "42",
            "[Inventory.A1]+1",
        ),
        (
            "['Unit costs'.A1] + 1",
            "='Unit costs'!A1 + 1",
            "54",
            "['Unit costs'.A1] + 1",
        ),
        (
            "[$Inventory.$A$1]",
            "=Inventory!$A$1",
            "41",
            "[Inventory.$A$1]",
        ),
        (
            "SUM([Inventory.A1:Inventory.A2])",
            "=SUM(Inventory!A1:A2)",
            "48",
            "SUM([Inventory.A1:Inventory.A2])",
        ),
        (
            "SUM(['Unit costs'.$A1:.$A$2])",
            "=SUM('Unit costs'!$A1:$A$2)",
            "64",
            "SUM(['Unit costs'.$A1:'Unit costs'.$A$2])",
        ),
        ("[.$A$1]", "=$A$1", "2", "[.$A$1]"),
        (
            "SUM([ Inventory.A1 : Inventory.A2 ])",
            "=SUM(Inventory!A1:A2)",
            "48",
            "SUM([Inventory.A1:Inventory.A2])",
        ),
        (
            "['Q1. Pat''s'.$A$1]",
            "='Q1. Pat''s'!$A$1",
            "67",
            "['Q1. Pat''s'.$A$1]",
        ),
        ("[Inventory.invalid]", "=#REF!", "#REF!", "#REF!"),
        ("[Missing.A1]", "=Missing!A1", "#REF!", "[Missing.A1]"),
        (
            "SUM([Inventory.A1:'Unit costs'.A2])",
            "=SUM(#REF!)",
            "#REF!",
            "SUM(#REF!)",
        ),
        (
            "&quot;[Inventory.A1]&quot;",
            "=\"[Inventory.A1]\"",
            "[Inventory.A1]",
            "\"[Inventory.A1]\"",
        ),
    ];

    fn fixture() -> Book {
        fixture_with(CASES.iter().map(|case| case.0))
    }

    fn fixture_with<'a>(formulas: impl Iterator<Item = &'a str>) -> Book {
        let mut cells = String::new();
        for formula in formulas {
            write!(
                cells,
                r#"<t:table-cell t:formula="of:={formula}" o:value-type="float" o:value="999"/>"#
            )
            .unwrap();
        }
        let content = format!(
            r#"<o:document-content xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
             xmlns:t="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
             xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
             xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" o:version="1.2">
          <o:automatic-styles><s:style s:name="private" s:family="table"><s:table-properties t:display="false"/></s:style></o:automatic-styles>
          <o:body><o:spreadsheet>
          <t:table t:name="Totals"><t:table-column t:number-columns-repeated="14"/>
           <t:table-row><t:table-cell o:value-type="float" o:value="2"/>{cells}</t:table-row>
           <t:table-row><t:table-cell o:value-type="float" o:value="3"/></t:table-row></t:table>
          <t:table t:name="Inventory" t:style-name="private"><t:table-column/>
           <t:table-row><t:table-cell o:value-type="float" o:value="41"/></t:table-row>
           <t:table-row><t:table-cell o:value-type="float" o:value="7"/></t:table-row></t:table>
          <t:table t:name="Unit costs"><t:table-column/>
           <t:table-row><t:table-cell o:value-type="float" o:value="53"/></t:table-row>
           <t:table-row><t:table-cell o:value-type="float" o:value="11"/></t:table-row></t:table>
          <t:table t:name="Q1. Pat's"><t:table-column/>
           <t:table-row><t:table-cell o:value-type="float" o:value="67"/></t:table-row></t:table>
          </o:spreadsheet></o:body></o:document-content>"#
        );
        let mut pkg = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
            ("content.xml", content.as_str()),
            (
                "META-INF/manifest.xml",
                r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#,
            ),
        ] {
            pkg.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            pkg.write_all(data.as_bytes()).unwrap();
        }
        book(&pkg.finish().unwrap().into_inner())
    }

    fn book(bytes: &[u8]) -> Book {
        Book {
            sheets: import(bytes, "stock.ods", &crate::notion::Words::default()).unwrap(),
            ..Book::default()
        }
    }

    fn observed(book: &Book) -> Vec<(String, String)> {
        let shown = values(book);
        assert_eq!(book.sheets.len(), 4);
        assert_eq!(book.sheets[1].name, "Inventory");
        assert!(book.sheets[1].hidden);
        assert_eq!(shown[0].cells["A1"].shown, "2");
        assert_eq!(shown[1].cells["A1"].shown, "41");
        (1u32..)
            .zip(CASES)
            .map(|(col, _)| {
                let cell = &shown[0].cells[&addr_to_a1(col, 0)];
                (cell.raw.clone(), cell.shown.clone())
            })
            .collect()
    }

    fn expected() -> Vec<(String, String)> {
        CASES
            .iter()
            .map(|&(_, raw, shown, _)| (raw.into(), shown.into()))
            .collect()
    }

    #[test]
    fn malformed_adjacent_references_cannot_read_a_different_cell() {
        let mut input = fixture_with(["[.A1]2", "A[.A1]", "[.A1][.A2]"].into_iter());
        input.sheets[0].cells.insert("A12".into(), "83".into());
        input.sheets[0].cells.insert("AA1".into(), "97".into());
        let bytes = export(&input, Format::Ods).unwrap();
        for state in [input, book(&bytes)] {
            let shown = values(&state);
            let cells = &shown[0].cells;
            assert_eq!(cells["A12"].shown, "83");
            assert_eq!(cells["AA1"].shown, "97");
            let formulas =
                ["B1", "C1", "D1"].map(|key| (cells[key].raw.as_str(), cells[key].shown.as_str()));
            assert_eq!(formulas, [("=#REF!", "#REF!"); 3]);
        }
    }

    #[test]
    fn reference_boundaries_reject_missing_operators_and_bad_quotes() {
        for body in [
            "[.A1]2",
            "2[.A1]",
            "B[.A1]",
            "[.A1]B",
            "[.A1]$2",
            "$[.A1]",
            "[.A1] 2",
            "[.A1] [.B2]",
            "[.A1][.B2]",
            "[.A1](2)",
            "(2)[.A1]",
            r#""text"[.A1]"#,
            r#"[.A1]"text""#,
            "[.A1]]",
            "[.A1",
            "[.A1:.A2]3",
            "['Unit costs.A1]",
            "['Unit costs'x.A1]",
            "[.A1:.A2:.A3]",
            "[.A1] : [.A2]",
            "[.A1] ! [.B2]",
            "[.A1] .2",
            r#""unterminated [.A1]"#,
            r#""say ""[.A1]2"""#,
            "[.A1]Inventory!B1",
        ] {
            assert_eq!(
                crate::refs::from_ods(body, &BTreeMap::new()),
                "#REF!",
                "{body}"
            );
        }
    }

    #[test]
    fn operators_anchors_and_in_sheet_ranges_remain_live() {
        let formulas = [
            "2*[.A1]+3",
            "[.A2] - 1",
            "SUM([Inventory.A1:INVENTORY.A2])",
            "[$Inventory.A1]",
            "[Inventory.$A1]",
            "[$'Unit costs'.A$1]",
            "SUM([ .A1 : .A2 ])",
            "[.A1]^2",
            "1+[.A1]*2",
            "SUM([inventory.A1:Inventory.A2])",
            "[Inventory.A1]",
            "[$Inventory.$A$1]",
        ];
        let input = fixture_with(formulas.into_iter());
        let bytes = export(&input, Format::Ods).unwrap();
        for state in [input, book(&bytes)] {
            let shown = values(&state);
            let cells = &shown[0].cells;
            assert_eq!(cells["E1"].raw, "=Inventory!A1");
            assert_eq!(cells["E1"].raw, cells["L1"].raw);
            assert_eq!(cells["M1"].raw, "=Inventory!$A$1");
            assert_eq!(cells["K1"].raw, "=SUM(Inventory!A1:A2)");
            assert_eq!(cells["F1"].raw, "=Inventory!$A1");
            assert_eq!(cells["G1"].raw, "='Unit costs'!A$1");
            let results = [
                "B1", "C1", "D1", "E1", "F1", "G1", "H1", "I1", "J1", "K1", "L1", "M1",
            ]
            .map(|key| cells[key].shown.as_str());
            assert_eq!(
                results,
                [
                    "7", "2", "48", "41", "41", "53", "5", "4", "5", "48", "41", "41"
                ]
            );
        }
    }

    #[test]
    fn ambiguous_sheet_names_cannot_bind_to_the_wrong_tab() {
        let names = BTreeMap::from([("stock".into(), None)]);
        assert_eq!(from_ods_formula("of:=[Stock.A1]", &names), "=#REF!");
        assert_eq!(from_ods_formula("of:=[.A1]", &names), "=A1");
    }

    #[test]
    fn whole_lines_cannot_be_lost_on_ods_export() {
        let mut input = fixture_with(std::iter::empty());
        for (raw, shown) in [
            ("=SUM(A:A)", "5"),
            ("=SUM(1:2)", "5"),
            ("=SUM(Inventory!$A:$B)", "48"),
            ("=SUM('Unit costs'!$1:$2)", "64"),
            ("=SUM('Q1. Pat''s'!$A:A)", "67"),
            ("=SUM('Q1. Pat''s'!$A : A)", "#ERROR!"),
            ("=SUM(A1:A2)+SUM($1:2)", "10"),
        ] {
            input.sheets[0].cells.insert("C3".into(), raw.into());
            let before = input.clone();
            assert_eq!(values(&input)[0].cells["C3"].shown, shown, "{raw}");
            let Err(reason) = export(&input, Format::Ods) else {
                panic!("ODS export accepted {raw}");
            };
            assert!(
                reason.contains("sheet 1, cell C3") && reason.contains("ODS"),
                "{reason}"
            );
            assert_eq!(input, before);

            let xlsx = export(&input, Format::Xlsx).unwrap();
            let reopened = Book {
                sheets: import(&xlsx, "lines.xlsx", &crate::notion::Words::default()).unwrap(),
                ..Book::default()
            };
            assert_eq!(reopened.sheets[0].cells["C3"], raw);
            assert!(reopened.sheets[1].hidden);
            assert_eq!(values(&reopened)[0].cells["C3"].shown, shown, "{raw}");
        }
    }

    #[test]
    fn finite_ranges_and_literal_lines_survive_a_later_refusal() {
        let mut input = fixture_with(std::iter::empty());
        let sheet = &mut input.sheets[0];
        let finite = "=SUM('Unit costs'!$A1:A$2)";
        sheet.cells.insert("C3".into(), finite.into());
        sheet
            .cells
            .insert("D3".into(), r#"="say ""A:A"" and 1:2""#.into());
        sheet.cells.insert("E3".into(), "=SUM($A:$B)".into());
        sheet.formats.insert("E3".into(), CellFormat::Text.as_str());
        let prior = export(&input, Format::Ods).unwrap();

        input.sheets[1]
            .cells
            .insert("F4".into(), "=SUM($A:$B)".into());
        let Err(reason) = export(&input, Format::Ods) else {
            panic!("accepted a whole-column formula on a hidden sheet");
        };
        assert!(reason.contains("sheet 2, cell F4"), "{reason}");
        let reopened = book(&prior);
        let shown = values(&reopened);
        let cells = &shown[0].cells;
        assert_eq!(cells["C3"].raw, finite);
        assert_eq!(cells["C3"].shown, "64");
        assert_eq!(cells["D3"].shown, r#"say "A:A" and 1:2"#);
        assert_eq!(cells["E3"].shown, "=SUM($A:$B)");
        assert!(reopened.sheets[1].hidden);
        assert!(!reopened.sheets[1].cells.contains_key("F4"));
    }

    #[test]
    fn quoted_brackets_and_unsupported_lines_are_unambiguous() {
        let literal = r#""say ""[.A1]2"" please""#;
        assert_eq!(crate::refs::from_ods(literal, &BTreeMap::new()), literal);
        assert_eq!(
            to_ods_formula(&format!("={literal}")).unwrap(),
            format!("of:={literal}")
        );
        for body in ["SUM([.A:.A])", "SUM([.1:.2])", "SUM([Inventory.$A:.$B])"] {
            assert_eq!(crate::refs::from_ods(body, &BTreeMap::new()), "#REF!");
        }
        for formula in ["=SUM(A:A)", "=SUM(1:2)", "=SUM(Inventory!$A:$B)"] {
            assert_eq!(to_ods_formula(formula), None);
        }
    }

    #[test]
    fn calculation_resolves_the_named_targets() {
        let mut typed = fixture();
        for (col, &(_, raw, ..)) in (1u32..).zip(CASES) {
            typed.sheets[0].cells.insert(addr_to_a1(col, 0), raw.into());
        }
        assert_eq!(observed(&typed), expected());
    }

    #[test]
    fn a_hidden_target_stays_live_after_reopening() {
        let bytes = export(&fixture(), Format::Ods).unwrap();
        let mut reopened = book(&bytes);
        reopened.sheets[1].cells.insert("A1".into(), "101".into());
        let shown = values(&reopened);
        assert_eq!(shown[0].cells["B1"].shown, "3");
        assert_eq!(shown[0].cells["C1"].shown, "102");
        assert_eq!(shown[0].cells["F1"].shown, "108");
    }

    #[test]
    fn imported_references_keep_their_targets_and_results() {
        let input = fixture();
        let bytes = export(&input, Format::Ods).unwrap();
        let reopened = book(&bytes);
        let ods = OdsCodec::parse(&bytes).unwrap();
        let formulas = ods.sheets[0]
            .cells
            .iter()
            .filter_map(|(_, cell)| cell.formula.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            (observed(&input), formulas, observed(&reopened)),
            (
                expected(),
                CASES
                    .iter()
                    .map(|(_, _, _, odf)| format!("of:={odf}"))
                    .collect(),
                expected()
            )
        );
    }
}

#[cfg(test)]
mod cross_format_tests {
    use super::*;
    use crate::{Book, Format, Sheet, export, import, values};

    fn through_excel(book: &Book) -> Book {
        let bytes = export(book, Format::Xlsx).unwrap();
        Book {
            sheets: import(&bytes, "stock.xlsx", &crate::notion::Words::default()).unwrap(),
            ..Book::default()
        }
    }

    fn workbook(formula: &str) -> Book {
        let mut budget = Sheet {
            name: "Budget".into(),
            ..Sheet::default()
        };
        for (address, raw) in [
            ("A1", "83"),
            ("B1", formula),
            ("C1", "=Inventory!$A$1+1"),
            ("D1", "=Missing!A1"),
            ("E1", "=\"Stock[A1]\""),
            ("F1", "=\"say \"\"Stock[Qty]\"\" now\""),
            ("G1", "=SUM(Stock[A1])"),
        ] {
            budget.cells.insert(address.into(), raw.into());
        }
        budget
            .formats
            .insert("G1".into(), CellFormat::Text.as_str());
        let stock = Sheet {
            name: "Inventory".into(),
            hidden: true,
            cells: BTreeMap::from([("A1".into(), "41".into())]),
            ..Sheet::default()
        };
        through_excel(&Book {
            sheets: vec![budget, stock],
            ..Book::default()
        })
    }

    #[test]
    fn actual_references_and_literal_brackets_survive_ods() {
        let input = workbook("=SUM($A$1)");
        let bytes = export(&input, Format::Ods).unwrap();
        let reopened = Book {
            sheets: import(&bytes, "stock.ods", &crate::notion::Words::default()).unwrap(),
            ..Book::default()
        };
        for state in [&input, &reopened] {
            assert!(state.sheets[1].hidden);
            assert_eq!(state.sheets[1].name, "Inventory");
            let shown = values(state);
            let cells = &shown[0].cells;
            for (address, raw, value) in [
                ("B1", "=SUM($A$1)", "83"),
                ("C1", "=Inventory!$A$1+1", "42"),
                ("D1", "=Missing!A1", "#REF!"),
                ("E1", "=\"Stock[A1]\"", "Stock[A1]"),
                (
                    "F1",
                    "=\"say \"\"Stock[Qty]\"\" now\"",
                    "say \"Stock[Qty]\" now",
                ),
                ("G1", "=SUM(Stock[A1])", "=SUM(Stock[A1])"),
            ] {
                let cell = &cells[address];
                assert_eq!(
                    (cell.raw.as_str(), cell.shown.as_str()),
                    (raw, value),
                    "{address}"
                );
            }
        }
    }

    #[test]
    fn structured_columns_must_not_turn_into_ods_cell_references() {
        for raw in [
            "=SUM(Stock[A1])",
            "=SUM(Stock[Qty])",
            "=\"say \"\"[A1]\"\"\"&SUM(Stock[Qty])",
        ] {
            let input = workbook(raw);
            let before = input.clone();
            assert_eq!(input.sheets[0].cells["B1"], raw);
            let Err(reason) = export(&input, Format::Ods) else {
                panic!("ODS export accepted {raw}");
            };
            assert!(reason.contains("B1") && reason.contains("ODS"), "{reason}");
            assert_eq!(input, before);
            assert_eq!(through_excel(&input), before);
        }
    }
}
