//! Minimal RFC-4180-ish CSV import/export, and the same for a table whose
//! fields are separated by tabs (TSV).
//!
//! Import maps each field to a raw cell input at `(col, row)` so formulas
//! survive a round-trip if they were written verbatim. Export renders the
//! computed/display values (what the user sees) so the file is useful in
//! other tools.

use std::collections::HashMap;

use crate::model::Addr;

/// A table's cells as typed, its fields parted by `separator` (`','` for CSV, `'\t'` for TSV).
pub fn parse_separated(text: &str, separator: char) -> HashMap<Addr, String> {
    parse(text, separator, false)
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "the counters walk a char vector no longer than memory"
)]
fn parse(text: &str, separator: char, partial: bool) -> HashMap<Addr, String> {
    let mut out = HashMap::new();
    let mut row = 0u32;
    let mut col = 0u32;
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_started = false;
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    let commit_field =
        |field: &mut String, row: u32, col: u32, out: &mut HashMap<Addr, String>, started: bool| {
            let trimmed = field.clone();
            if started && !trimmed.is_empty() {
                out.insert((col, row), trimmed);
            }
            field.clear();
        };

    while let Some(&c) = chars.get(i) {
        if in_quotes {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            field.push(c);
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_quotes = true;
                field_started = true;
            }
            c if c == separator => {
                commit_field(&mut field, row, col, &mut out, field_started);
                col += 1;
                field_started = false;
            }
            '\r' => { /* swallow; handled by \n */ }
            '\n' => {
                commit_field(&mut field, row, col, &mut out, field_started);
                row += 1;
                col = 0;
                field_started = false;
            }
            _ => {
                field.push(c);
                field_started = true;
            }
        }
        i += 1;
    }
    if partial {
        out.retain(|&(_, r), _| r < row);
    } else {
        commit_field(&mut field, row, col, &mut out, field_started);
    }
    out
}

/// A bounded part of a delimited file. Cell values are literal, including formulas.
#[derive(serde::Serialize)]
pub struct TablePreview {
    columns: u32,
    rows: u32,
    cells: Vec<PreviewCell>,
}

#[derive(serde::Serialize)]
struct PreviewCell {
    address: String,
    text: String,
}

/// Read complete records from a file prefix. `partial` means more bytes follow.
///
/// # Errors
///
/// The path does not name a delimited table or the contents are not UTF-8.
pub fn table_preview(path: &str, bytes: &[u8], partial: bool) -> Result<TablePreview, String> {
    let separator = match path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("csv") => ',',
        Some("tsv" | "tab") => '\t',
        _ => return Err("Expected a CSV or TSV file".into()),
    };
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) if partial && e.error_len().is_none() => {
            std::str::from_utf8(bytes.get(..e.valid_up_to()).unwrap_or_default())
                .map_err(|err| err.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    let mut sample = TablePreview {
        columns: 0,
        rows: 0,
        cells: Vec::new(),
    };
    for ((col, row), text) in parse(text.trim_start_matches('\u{feff}'), separator, partial) {
        if col >= 12 || row >= 32 {
            continue;
        }
        sample.columns = sample.columns.max(col.saturating_add(1));
        sample.rows = sample.rows.max(row.saturating_add(1));
        sample.cells.push(PreviewCell {
            address: crate::addr_to_a1(col, row),
            text,
        });
    }
    sample
        .cells
        .sort_unstable_by(|a, b| a.address.cmp(&b.address));
    Ok(sample)
}

fn quote_field(s: &str, separator: char) -> String {
    if s.contains([separator, '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Rows of texts as one table, its fields parted by `separator` (`','` for CSV, `'\t'` for TSV).
pub fn to_separated(rows: &[Vec<String>], separator: char) -> String {
    let mut out = String::new();
    for row in rows {
        let line: Vec<String> = row.iter().map(|f| quote_field(f, separator)).collect();
        out.push_str(&line.join(&separator.to_string()));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_keep_literal_cells_and_discard_an_incomplete_quoted_record() {
        let data = b"Time,Name,Value\r\n12:00,\"Dock,\nwest\",=1+2\r\n13:00,\"Pier\n\xc3";
        let preview = table_preview("North.CSV", data, true).unwrap();
        let cell = |address| {
            preview
                .cells
                .iter()
                .find(|c| c.address == address)
                .map(|c| c.text.as_str())
        };
        assert_eq!((preview.columns, preview.rows), (3, 2));
        assert_eq!(cell("B2"), Some("Dock,\nwest"));
        assert_eq!(cell("C2"), Some("=1+2"));
        assert_eq!(cell("A3"), None);
        let tsv = table_preview("tide.tsv", b"one\t\tthree", false).unwrap();
        assert_eq!((tsv.columns, tsv.rows), (3, 1));
        assert_eq!(tsv.cells.len(), 2);
        assert!(table_preview("tide.zip", data, true).is_err());
    }

    #[test]
    fn csv_parses_quotes_and_round_trips_escapes() {
        {
            let m = parse_separated("a,b,c\n1,2,3", ',');
            assert_eq!(m.get(&(0, 0)).unwrap(), "a");
            assert_eq!(m.get(&(2, 0)).unwrap(), "c");
            assert_eq!(m.get(&(1, 1)).unwrap(), "2");
        }

        {
            let m = parse_separated("\"hello, world\",x", ',');
            assert_eq!(m.get(&(0, 0)).unwrap(), "hello, world");
            assert_eq!(m.get(&(1, 0)).unwrap(), "x");
        }

        {
            let rows = vec![vec!["a".to_string(), "b,c".to_string()]];
            assert_eq!(to_separated(&rows, ','), "a,\"b,c\"\n");
        }

        {
            let m = parse_separated("\"say \"\"hi\"\"\"", ',');
            assert_eq!(m.get(&(0, 0)).unwrap(), "say \"hi\"");
        }
    }
}
