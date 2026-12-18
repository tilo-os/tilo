//! The `.ods` (`OpenDocument` Spreadsheet) codec: the ODF package's `content.xml` spreadsheet
//! body read into the [`Workbook`] model (sheets, positional cells, cell types, formulas preserved
//! verbatim), and a complete package written back. Untrusted bytes enter only through the bounded,
//! hardened `ZipPackage` reader.

use crate::format::CodecError;
use crate::sheet_common::{ParsedSheet, ParsedWorkbook, SheetProvider, end_local_name, local_name};
use crate::xml_escape::escape_attr_quotes;
use quick_xml::events::attributes::Attributes;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{
    Namespace,
    ResolveResult::{Bound, Unbound, Unknown},
};
use quick_xml::reader::NsReader;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::rc::Rc;
use tilo_doc::sheet::snapshot::CellType;
use tilo_doc::sheet::{CellInput, CellView, SheetView, Workbook, WorkbookSnapshot};

const MIMETYPE: &str = "application/vnd.oasis.opendocument.spreadsheet";

/// Calc compresses runs of identical cells and rows into one element with a
/// repeat count; expanding a *populated* repeat is capped workbook-wide so a
/// tiny hostile `content.xml` can't claim billions of cells.
const MAX_EXPANDED_REPEATS: usize = 1_000_000;
/// `<text:s text:c="…"/>` space runs stop growing a cell's text past this
/// (a cell holds at most 32767 characters in either office suite), so a few
/// bytes of markup can't claim gigabytes of spaces.
const MAX_SPACE_RUN: usize = 32_767;
const MAX_COL: u32 = 16_384;
const MAX_ROW: u32 = 1_048_576;

pub struct OdsCodec;

impl SheetProvider for OdsCodec {
    fn import(&self, bytes: &[u8], wb: &mut Workbook) -> Result<(), CodecError> {
        let mut dates = DateStyles::default();
        let mut parsed = Self::parse_inner(bytes, &mut dates)?;
        let bindings = dates.bindings(&parsed);
        parsed.preserved.remove(DATE_STYLES);
        if !wb.sheet_ids_in_order().is_empty() {
            parsed
                .properties
                .retain(|name, _| wb.doc_prop(name).is_none());
            parsed
                .preserved
                .retain(|name, _| wb.preserved_part(&format!("ods/part/{name}")).is_none());
            if parsed.preserved.contains_key("styles.xml")
                && wb
                    .materialize()
                    .sheets
                    .iter()
                    .flat_map(|s| &s.cells)
                    .any(|cell| cell.style.is_some())
            {
                parsed.preserved.remove("styles.xml");
            }
        }
        let ids = parsed.apply(wb, "ods");
        if let Some(owner) = ids.first() {
            wb.set_preserved(&format!("ods/formats/{owner}"), &bindings);
            for id in &ids {
                wb.set_preserved(&format!("ods/source/{id}"), owner.as_bytes());
            }
        }
        Ok(())
    }

    fn export(&self, wb: &Workbook) -> Result<Vec<u8>, CodecError> {
        let mut snap = wb.materialize();
        let common = wb.preserved_part("ods/part/styles.xml");
        let formats = ExportStyles::collect(wb, &mut snap, common.as_deref())?;
        serialize(&snap, common, formats.as_deref())
    }
}

impl OdsCodec {
    /// Parses an untrusted `.ods` package — bounded and XXE-hardened like
    /// [`SheetProvider::import`] — without building a CRDT. Repeated populated
    /// cells and rows are expanded (up to a workbook-wide cap).
    ///
    /// # Errors
    /// [`CodecError::Parse`] for a malformed or over-limit package.
    pub fn parse(bytes: &[u8]) -> Result<ParsedWorkbook, CodecError> {
        Self::parse_inner(bytes, &mut DateStyles::default())
    }

    /// Parse once and identify cell style references that format numeric
    /// values as dates, including automatic styles local to content.xml.
    pub fn parse_with_date_styles(
        bytes: &[u8],
    ) -> Result<(ParsedWorkbook, BTreeSet<String>), CodecError> {
        let mut dates = DateStyles::default();
        let parsed = Self::parse_inner(bytes, &mut dates)?;
        let names = dates
            .cells
            .common
            .keys()
            .chain(dates.cells.automatic.keys())
            .cloned()
            .collect::<BTreeSet<_>>();
        Ok((
            parsed,
            names
                .into_iter()
                .filter(|name| {
                    dates
                        .cells
                        .resolve(Some(name.clone()))
                        .is_some_and(|pattern| pattern.kind == "date-style")
                })
                .collect(),
        ))
    }

    fn parse_inner(bytes: &[u8], dates: &mut DateStyles) -> Result<ParsedWorkbook, CodecError> {
        let pkg = crate::package::ZipPackage::read(bytes)?;
        let content = pkg
            .get("content.xml")
            .ok_or_else(|| CodecError::Parse("ods: missing content.xml".into()))?;
        let mut parsed = ParsedWorkbook {
            sheets: parse_content(content, pkg.get("styles.xml"), dates)?,
            ..ParsedWorkbook::default()
        };
        if let Some(meta) = pkg.get("meta.xml") {
            parsed.properties = crate::office_props::element_props(
                meta,
                crate::office_props::odf::prop_for_element,
            );
        }
        for (name, bytes) in &pkg.parts {
            if is_preserved_part(name) && name != DATE_STYLES {
                parsed.preserved.insert(name.clone(), bytes.clone());
            }
        }
        if dates.automatic.cells.is_empty() {
            return Ok(parsed);
        }
        let used = parsed
            .sheets
            .iter()
            .flat_map(|s| &s.cells)
            .filter_map(|(_, c)| c.style.as_deref())
            .collect::<BTreeSet<_>>();
        let xml = dates.automatic.xml(|name| {
            used.contains(name)
                && (dates.cells.common.contains_key(name)
                    || dates.cells.resolve(Some(name.to_string())).is_some())
        });
        if !xml.is_empty() {
            parsed.preserved.insert(
                DATE_STYLES.to_string(),
                styles_part("automatic-styles", &xml),
            );
        }
        Ok(parsed)
    }

    /// Serializes a workbook snapshot (sheets in tab order) as a complete
    /// `.ods` package, without a CRDT. `preserved` holds unmodeled parts by
    /// part name; `styles.xml` (see [`common_styles_part`]) is re-emitted when
    /// present, so `table:style-name` refs can name the styles it declares.
    ///
    /// # Errors
    /// [`CodecError::Export`] if writing the package fails.
    pub fn export_snapshot(
        snap: &WorkbookSnapshot,
        preserved: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Vec<u8>, CodecError> {
        serialize(
            snap,
            preserved.get("styles.xml").cloned(),
            preserved.get(DATE_STYLES).map(Vec::as_slice),
        )
    }
}

fn serialize(
    snap: &WorkbookSnapshot,
    styles: Option<Vec<u8>>,
    dates: Option<&[u8]>,
) -> Result<Vec<u8>, CodecError> {
    let mut pkg = crate::package::ZipPackage { parts: Vec::new() };
    pkg.set("mimetype", MIMETYPE.as_bytes().to_vec());
    pkg.set(
        "content.xml",
        content_xml(snap, styles.as_deref(), dates)?.into_bytes(),
    );
    pkg.set("meta.xml", meta_xml(&snap.properties).into_bytes());
    let has_styles = styles.is_some();
    if let Some(styles) = styles {
        pkg.set("styles.xml", styles);
    }
    pkg.set(
        "META-INF/manifest.xml",
        manifest_xml(has_styles).into_bytes(),
    );
    pkg.write_odf()
}

/// A `styles.xml` declaring `office_styles` — `<style:style>` and
/// `<number:*-style>` elements — as common styles,
/// for [`OdsCodec::export_snapshot`]: a cell's style ref can then name any of them.
pub fn common_styles_part(office_styles: &str) -> Vec<u8> {
    styles_part("styles", office_styles)
}

fn styles_part(group: &str, office_styles: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" office:version="1.2"><office:{group}>{office_styles}</office:{group}></office:document-styles>"#
    )
    .into_bytes()
}

const OFFICE: Namespace<'static> = Namespace(b"urn:oasis:names:tc:opendocument:xmlns:office:1.0");
const STYLE: Namespace<'static> = Namespace(b"urn:oasis:names:tc:opendocument:xmlns:style:1.0");
const TEXT: Namespace<'static> = Namespace(b"urn:oasis:names:tc:opendocument:xmlns:text:1.0");
const TABLE: Namespace<'static> = Namespace(b"urn:oasis:names:tc:opendocument:xmlns:table:1.0");

type Xml<'a> = NsReader<&'a [u8]>;

fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

fn xml_reader(bytes: &[u8]) -> Result<Xml<'_>, CodecError> {
    // Validate the entire part, including comments and unmodeled content.
    let text = std::str::from_utf8(bytes).map_err(|e| CodecError::Parse(e.to_string()))?;
    if !text.chars().all(xml_char) {
        return Err(CodecError::Parse("ods: invalid XML character".into()));
    }
    let mut reader = NsReader::from_str(text);
    reader.config_mut().enable_all_checks(true);
    Ok(reader)
}

// XML 1.0 productions 4 and 4a, excluding the namespace separator.
fn nc_name(name: &[u8]) -> bool {
    let Ok(name) = std::str::from_utf8(name) else {
        return false;
    };
    let start = |c| {
        matches!(c, 'A'..='Z' | 'a'..='z' | '_' | '\u{c0}'..='\u{d6}' |
        '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' |
        '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' |
        '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' |
        '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
    };
    let mut chars = name.chars();
    chars.next().is_some_and(start) && chars.all(|c| start(c) ||
        matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}'))
}

fn check_start(reader: &Xml, e: &BytesStart) -> Result<(), CodecError> {
    let qualified = |name: quick_xml::name::QName| {
        let (local, prefix) = name.decompose();
        nc_name(local.as_ref()) && prefix.is_none_or(|p| nc_name(p.as_ref()))
    };
    if !qualified(e.name()) || matches!(reader.resolver().resolve_element(e.name()).0, Unknown(_)) {
        return Err(CodecError::Parse("ods: invalid XML element name".into()));
    }
    // Attribute syntax is checked lazily by quick-xml. Consume every
    // attribute, even on containers, and detect duplicate expanded names.
    let mut seen = BTreeSet::new();
    for item in e.attributes() {
        let a = item.map_err(|err| CodecError::Parse(format!("ods attribute: {err}")))?;
        let (namespace, local) = reader.resolver().resolve_attribute(a.key);
        let uri = match namespace {
            Bound(ns) => Some(ns.into_inner()),
            Unbound => None,
            Unknown(_) => return Err(CodecError::Parse("ods: undeclared attribute prefix".into())),
        };
        if !qualified(a.key)
            || !seen.insert((uri, local.into_inner()))
            || a.value.contains(&b'<')
            || (a.value.contains(&b'&')
                && !crate::unescape_attr(&a).is_some_and(|s| s.chars().all(xml_char)))
        {
            return Err(CodecError::Parse("ods: invalid XML attribute".into()));
        }
    }
    Ok(())
}

// ODF uses XML 1.0. BytesDecl's individual accessors can skip malformed
// fields, so consume the whole declaration in XML 1.0 §2.8 order.
fn valid_declaration(decl: &[u8], part: &[u8]) -> bool {
    let Ok(raw) = std::str::from_utf8(decl) else {
        return false;
    };
    let mut version = false;
    for (index, field) in Attributes::new(raw, "xml".len()).enumerate() {
        let Ok(field) = field else {
            return false;
        };
        let Ok(name) = std::str::from_utf8(field.key.as_ref()) else {
            return false;
        };
        match (index, name, field.value.as_ref()) {
            (0, "version", b"1.0") => version = true,
            (1, "encoding", label)
                if label.eq_ignore_ascii_case(b"UTF-8")
                    || (label.eq_ignore_ascii_case(b"US-ASCII") && part.is_ascii()) => {}
            (1 | 2, "standalone", b"yes" | b"no") => {}
            _ => return false,
        }
        // quick-xml allows adjacent attributes. Each accepted name is
        // unique and cannot occur in any of the allowed field values.
        if !raw
            .split_once(name)
            .is_some_and(|(prefix, _)| prefix.ends_with([' ', '\t', '\r', '\n']))
        {
            return false;
        }
    }
    version
}

fn next_event<'a>(reader: &mut Xml<'a>) -> Result<Event<'a>, CodecError> {
    let first = reader.buffer_position() == 0;
    let remaining = *reader.get_ref();
    let event = reader
        .read_event()
        .map_err(|e| CodecError::Parse(format!("ods xml: {e}")))?;
    // NsReader tracks open elements with a u16. Reject excessive nesting
    // before another push, and never use rules from an unfinished document.
    let level = reader.resolver().level();
    if level == u16::MAX {
        return Err(CodecError::Parse("ods: XML nesting too deep".into()));
    }
    match &event {
        Event::Start(e) | Event::Empty(e) => check_start(reader, e)?,
        Event::Eof if level != 0 => return Err(CodecError::Parse("ods: truncated XML".into())),
        Event::Decl(decl) if !first || !valid_declaration(decl, remaining) => {
            return Err(CodecError::Parse("ods: invalid XML declaration".into()));
        }
        Event::PI(pi) if pi.target().eq_ignore_ascii_case(b"xml") || !nc_name(pi.target()) => {
            return Err(CodecError::Parse(
                "ods: invalid processing instruction target".into(),
            ));
        }
        Event::Text(text) if level == 0 && !text.iter().all(u8::is_ascii_whitespace) => {
            return Err(CodecError::Parse("ods: text outside XML root".into()));
        }
        Event::CData(_) if level == 0 => {
            return Err(CodecError::Parse("ods: CDATA outside XML root".into()));
        }
        Event::GeneralRef(r)
            if level == 0 || !crate::resolve_general_ref(r).is_some_and(xml_char) =>
        {
            return Err(CodecError::Parse("ods: invalid XML reference".into()));
        }
        _ => {}
    }
    Ok(event)
}

fn element(reader: &Xml, e: &BytesStart, ns: Namespace, local: &[u8]) -> bool {
    local_name(e) == local && reader.resolver().resolve_element(e.name()).0 == Bound(ns)
}

fn attr(
    reader: &Xml,
    e: &BytesStart,
    ns: Namespace,
    local: &[u8],
) -> Result<Option<String>, CodecError> {
    for item in e.attributes() {
        let a = item.map_err(|err| CodecError::Parse(format!("ods attribute: {err}")))?;
        let (namespace, name) = reader.resolver().resolve_attribute(a.key);
        if name.as_ref() == local && namespace == Bound(ns) {
            return Ok(crate::unescape_attr(&a));
        }
    }
    Ok(None)
}

struct StyleRule<V> {
    value: Option<V>,
    parent: Option<String>,
}

#[derive(Default)]
struct StyleFamily<V = bool> {
    common: BTreeMap<String, StyleRule<V>>,
    automatic: BTreeMap<String, StyleRule<V>>,
    default_value: Option<V>,
}

const NUMBER: Namespace<'static> =
    Namespace(b"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0");

// A codec-private fragment in the existing preserved-part map, never a ZIP
// member. Only keep used bindings and their calendar or numeric patterns.
// Common styles stay in styles.xml. Never copy a sheet, table visibility,
// foreign markup or the body of a cell into this fragment.
const DATE_STYLES: &str = "content.xml#date-styles";

#[derive(Default)]
struct AutomaticDates {
    cells: BTreeMap<String, DateBinding>,
    patterns: BTreeMap<String, Rc<NumberPattern>>,
}

struct DateBinding {
    parent: Option<String>,
    data: Option<String>,
}

impl AutomaticDates {
    fn xml(&self, mut include: impl FnMut(&str) -> bool) -> String {
        let mut out = String::new();
        let mut emitted = BTreeSet::new();
        for (name, binding) in &self.cells {
            if !include(name) {
                continue;
            }
            if let Some(data) = &binding.data
                && let Some(pattern) = self.patterns.get(data)
                && emitted.insert(data)
            {
                let _ = write!(
                    out,
                    r#"<number:{} style:name="{}"{}"#,
                    pattern.kind,
                    escape_attr_quotes(data),
                    pattern.xml
                );
            }
            let _ = write!(
                out,
                r#"<style:style style:name="{}" style:family="table-cell""#,
                escape_attr_quotes(name)
            );
            if let Some(parent) = &binding.parent {
                let _ = write!(
                    out,
                    r#" style:parent-style-name="{}""#,
                    escape_attr_quotes(parent)
                );
            }
            if let Some(data) = &binding.data {
                let _ = write!(
                    out,
                    r#" style:data-style-name="{}""#,
                    escape_attr_quotes(data)
                );
            }
            out.push_str("/>");
        }
        out
    }

    fn for_export(xml: Option<&[u8]>, snap: &WorkbookSnapshot) -> Result<String, CodecError> {
        let Some(xml) = xml else {
            return Ok(String::new());
        };
        // A peer can supply preserved bytes. Project them through the same
        // reader again and only emit bindings still referenced by live cells.
        let mut dates = DateStyles::default();
        StyleFamily::from_part(Some(xml), None, Some(&mut dates))
            .map_err(|e| CodecError::Export(e.to_string()))?;
        let used = snap
            .sheets
            .iter()
            .flat_map(|s| &s.cells)
            .filter_map(|c| c.style.as_deref())
            .collect::<BTreeSet<_>>();
        Ok(dates.automatic.xml(|name| used.contains(name)))
    }
}

// Rebind the producer's number namespace locally. The input's prefixes
// may only have been in scope on an ancestor of the format.
fn number_attrs(reader: &Xml, e: &BytesStart, out: &mut String) -> Result<(), CodecError> {
    for item in e.attributes() {
        let a = item.map_err(|err| CodecError::Parse(format!("ods attribute: {err}")))?;
        let (ns, local) = reader.resolver().resolve_attribute(a.key);
        if ns == Bound(NUMBER)
            && let Ok(key) = std::str::from_utf8(local.as_ref())
            && matches!(
                key,
                "language"
                    | "country"
                    | "script"
                    | "calendar"
                    | "style"
                    | "textual"
                    | "possessive-form"
                    | "automatic-order"
                    | "format-source"
                    | "min-integer-digits"
                    | "grouping"
                    | "decimal-replacement"
                    | "display-factor"
                    | "decimal-places"
                    | "truncate-on-overflow"
                    | "transliteration-format"
                    | "transliteration-language"
                    | "transliteration-country"
                    | "transliteration-style"
            )
            && let Some(value) = crate::unescape_attr(&a)
        {
            let _ = write!(out, r#" number:{key}="{}""#, escape_attr_quotes(&value));
        }
    }
    Ok(())
}

struct NumberPattern {
    kind: &'static str,
    automatic: bool,
    has_component: bool,
    name: String,
    xml: String,
    in_text: bool,
}

impl NumberPattern {
    fn observe(&mut self, reader: &Xml, event: &Event) -> Result<(), CodecError> {
        if reader.resolver().level() != 4 {
            return Ok(());
        }
        match event {
            Event::Start(e) | Event::Empty(e) => {
                self.in_text = false;
                let (ns, local) = reader.resolver().resolve_element(e.name());
                if ns != Bound(NUMBER) {
                    return Ok(());
                }
                let name = std::str::from_utf8(local.as_ref()).unwrap_or_default();
                match (self.kind, name) {
                    (
                        "date-style",
                        "year" | "month" | "day" | "day-of-week" | "week-of-year" | "quarter",
                    )
                    | ("number-style", "number") => self.has_component = true,
                    ("date-style", "era" | "hours" | "minutes" | "seconds" | "am-pm")
                    | (_, "text") => {}
                    _ => return Ok(()),
                }
                let _ = write!(self.xml, "<number:{name}");
                number_attrs(reader, e, &mut self.xml)?;
                self.in_text = name == "text" && matches!(event, Event::Start(_));
                self.xml.push_str(if self.in_text { ">" } else { "/>" });
            }
            Event::End(_) if self.in_text => {
                self.xml.push_str("</number:text>");
                self.in_text = false;
            }
            Event::Text(t) if self.in_text => self.xml.push_str(&escape_attr_quotes(
                &t.xml10_content()
                    .map_err(|e| CodecError::Parse(e.to_string()))?,
            )),
            Event::CData(t) if self.in_text => self.xml.push_str(&escape_attr_quotes(
                &t.xml10_content()
                    .map_err(|e| CodecError::Parse(e.to_string()))?,
            )),
            Event::GeneralRef(r) if self.in_text => {
                if let Some(c) = crate::resolve_general_ref(r) {
                    crate::xml_escape::push_text(&mut self.xml, c);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
struct DateStyles {
    cells: StyleFamily<Option<Rc<NumberPattern>>>,
    formats: BTreeMap<String, Option<Rc<NumberPattern>>>,
    group_names: BTreeSet<String>,
    automatic: AutomaticDates,
    current: Option<NumberPattern>,
    references: Vec<(String, String)>,
}

impl DateStyles {
    // ODF 1.2 §§16.27, 19.469.3. A date format must actually show a
    // calendar component. A time-only or empty format is not a date.
    fn observe(&mut self, reader: &Xml, event: &Event, automatic: bool) -> Result<(), CodecError> {
        if let Some(pattern) = &mut self.current {
            pattern.observe(reader, event)?;
        }
        if reader.resolver().level() != 3 {
            return Ok(());
        }
        let (Event::Start(e) | Event::Empty(e)) = event else {
            return Ok(());
        };
        self.finish_pattern();
        let (ns, local) = reader.resolver().resolve_element(e.name());
        if ns == Bound(NUMBER) && local.as_ref().ends_with(b"-style") {
            if let Some(name) = attr(reader, e, STYLE, b"name")?.filter(|n| !n.is_empty()) {
                if !self.group_names.insert(name.clone()) {
                    return Err(CodecError::Parse("ods: duplicate data style".into()));
                }
                self.formats.insert(name.clone(), None);
                let kind = match local.as_ref() {
                    b"date-style" => "date-style",
                    b"number-style" => "number-style",
                    _ => return Ok(()),
                };
                let mut xml = String::new();
                number_attrs(reader, e, &mut xml)?;
                xml.push('>');
                self.current = Some(NumberPattern {
                    kind,
                    automatic,
                    has_component: false,
                    name,
                    xml,
                    in_text: false,
                });
            }
        } else if ns == Bound(STYLE)
            && local.as_ref() == b"style"
            && attr(reader, e, STYLE, b"family")?.as_deref() == Some("table-cell")
            && let Some(name) = attr(reader, e, STYLE, b"name")?.filter(|n| !n.is_empty())
        {
            let data = attr(reader, e, STYLE, b"data-style-name")?;
            let parent = attr(reader, e, STYLE, b"parent-style-name")?;
            if let Some(data) = &data {
                self.references.push((name.clone(), data.clone()));
            }
            if automatic {
                self.automatic.cells.insert(
                    name.clone(),
                    DateBinding {
                        parent: parent.clone(),
                        data,
                    },
                );
            }
            insert_rule(self.cells.group(automatic), name, parent)?;
        }
        Ok(())
    }

    fn finish_pattern(&mut self) {
        if let Some(mut pattern) = self.current.take()
            && pattern.has_component
        {
            let _ = write!(pattern.xml, "</number:{}>", pattern.kind);
            let pattern = Rc::new(pattern);
            if pattern.automatic {
                self.automatic
                    .patterns
                    .insert(pattern.name.clone(), Rc::clone(&pattern));
            }
            self.formats.insert(pattern.name.clone(), Some(pattern));
        }
    }

    // Data styles may follow their references. An explicit non-date
    // format overrides an inherited date.
    fn finish_group(&mut self, automatic: bool) {
        self.finish_pattern();
        let cells = self.cells.group(automatic);
        for (name, data) in self.references.drain(..) {
            if let Some(style) = cells.get_mut(&name) {
                let pattern = self.formats.get(&data).cloned().flatten();
                // Never let a discarded, incomplete local pattern fall
                // through to a same-named calendar in the common styles.
                if automatic
                    && pattern.is_none()
                    && self.group_names.contains(&data)
                    && let Some(binding) = self.automatic.cells.get_mut(&name)
                {
                    binding.data = None;
                    binding.parent = None;
                }
                style.value = Some(pattern);
            }
        }
        self.group_names.clear();
    }
}

// Imported style names are local to a package. Reserve every existing
// reference, including names without definitions, before assigning new ones.
#[derive(Default)]
struct StyleNames {
    taken: BTreeSet<String>,
    next: usize,
}

impl StyleNames {
    fn allocate(&mut self, preferred: &str, prefix: &str) -> String {
        if self.taken.insert(preferred.to_owned()) {
            return preferred.to_owned();
        }
        loop {
            self.next = self.next.saturating_add(1);
            let name = format!("{prefix}{}", self.next);
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }
}

// One filtered format dictionary per import. Each imported sheet points to
// its dictionary using the stable ID minted by Workbook. Independent forks
// therefore never write competing definitions to the same preserved key.
impl DateStyles {
    fn bindings(mut self, parsed: &ParsedWorkbook) -> Vec<u8> {
        let used: BTreeSet<_> = parsed
            .sheets
            .iter()
            .flat_map(|s| &s.cells)
            .filter_map(|(_, cell)| cell.style.as_deref())
            .collect();
        // A later edit can select a named common style. Only automatic
        // styles actually referenced at import may shadow that choice.
        self.cells
            .automatic
            .retain(|name, _| used.contains(name.as_str()));
        let selected: BTreeSet<_> = self
            .cells
            .common
            .keys()
            .chain(self.cells.automatic.keys())
            .cloned()
            .collect();
        let mut scoped = AutomaticDates::default();
        let mut names = StyleNames::default();
        let mut formats = BTreeMap::new();
        for name in selected {
            let Some(pattern) = self.cells.resolve(Some(name.clone())) else {
                continue;
            };
            // Inherited aliases share one pattern. Use short private keys
            // for common formats so a long parent name isn't repeated for
            // every child. The retained Rc keeps each identity live.
            let data = formats.entry(Rc::as_ptr(&pattern)).or_insert_with(|| {
                let preferred = if pattern.automatic {
                    &pattern.name
                } else {
                    "format"
                };
                let id = names.allocate(preferred, "format");
                scoped.patterns.insert(id.clone(), pattern);
                id
            });
            scoped.cells.insert(
                name,
                DateBinding {
                    parent: None,
                    data: Some(data.clone()),
                },
            );
        }
        // An empty dictionary also has an owner. Otherwise a later edit
        // could pick up a different import's common style after a merge.
        styles_part("automatic-styles", &scoped.xml(|_| true))
    }
}

#[derive(Default)]
struct SourceStyles {
    definitions: AutomaticDates,
    cells: BTreeMap<String, String>,
    formats: BTreeMap<String, String>,
}

// Only the exported snapshot needs workbook-wide names. Leave the CRDT's
// cell references unchanged, including those on sheets from older readers.
#[derive(Default)]
struct ExportStyles {
    target: DateStyles,
    cells: StyleNames,
    formats: StyleNames,
}

impl ExportStyles {
    fn map_cell(&mut self, source: &mut SourceStyles, name: &str) -> String {
        if let Some(mapped) = source.cells.get(name) {
            return mapped.clone();
        }
        let mapped = self.cells.allocate(name, "cell");
        source.cells.insert(name.to_owned(), mapped.clone());
        let pattern = source
            .definitions
            .cells
            .get(name)
            .and_then(|binding| binding.data.as_ref())
            .and_then(|key| source.definitions.patterns.get(key));
        let common = self.target.cells.resolve(Some(mapped.clone()));
        match (pattern, common) {
            (None, None) => return mapped,
            (Some(local), Some(existing))
                if local.kind == existing.kind && local.xml == existing.xml =>
            {
                return mapped;
            }
            _ => {}
        }
        let data = pattern.map(|pattern| {
            source
                .formats
                .entry(pattern.name.clone())
                .or_insert_with(|| {
                    let id = self.formats.allocate(&pattern.name, "format");
                    self.target
                        .automatic
                        .patterns
                        .insert(id.clone(), Rc::clone(pattern));
                    id
                })
                .clone()
        });
        self.target
            .automatic
            .cells
            .insert(mapped.clone(), DateBinding { parent: None, data });
        mapped
    }

    fn collect(
        wb: &Workbook,
        snap: &mut WorkbookSnapshot,
        common: Option<&[u8]>,
    ) -> Result<Option<Vec<u8>>, CodecError> {
        let previous = wb.preserved_part(&format!("ods/part/{DATE_STYLES}"));
        let mut export = Self::default();
        let mut sources = BTreeMap::new();
        let mut owners = BTreeMap::new();
        for sheet in &snap.sheets {
            if let Some(owner) = wb.preserved_part(&format!("ods/source/{}", sheet.id)) {
                let owner =
                    String::from_utf8(owner).map_err(|e| CodecError::Export(e.to_string()))?;
                if !sources.contains_key(&owner) {
                    let bytes = wb
                        .preserved_part(&format!("ods/formats/{owner}"))
                        .ok_or_else(|| CodecError::Export("ods: missing cell formats".into()))?;
                    let mut dates = DateStyles::default();
                    StyleFamily::from_part(Some(&bytes), None, Some(&mut dates))
                        .map_err(|e| CodecError::Export(e.to_string()))?;
                    sources.insert(
                        owner.clone(),
                        SourceStyles {
                            definitions: dates.automatic,
                            ..SourceStyles::default()
                        },
                    );
                }
                owners.insert(sheet.id.clone(), owner);
            } else {
                export
                    .cells
                    .taken
                    .extend(sheet.cells.iter().filter_map(|c| c.style.clone()));
            }
        }
        if owners.is_empty() {
            return Ok(previous);
        }
        StyleFamily::from_part(common, Some(&mut export.target), None)
            .map_err(|e| CodecError::Export(e.to_string()))?;
        StyleFamily::from_part(previous.as_deref(), None, Some(&mut export.target))
            .map_err(|e| CodecError::Export(e.to_string()))?;
        export
            .cells
            .taken
            .extend(export.target.automatic.cells.keys().cloned());
        export
            .formats
            .taken
            .extend(export.target.formats.keys().cloned());
        export.formats.taken.extend(
            export
                .target
                .automatic
                .cells
                .values()
                .filter_map(|binding| binding.data.clone()),
        );
        for sheet in &mut snap.sheets {
            let Some(source) = owners.get(&sheet.id).and_then(|id| sources.get_mut(id)) else {
                continue;
            };
            for name in sheet.cells.iter_mut().filter_map(|c| c.style.as_mut()) {
                *name = export.map_cell(source, name);
            }
        }
        let xml = export.target.automatic.xml(|_| true);
        Ok((!xml.is_empty()).then(|| styles_part("automatic-styles", &xml)))
    }
}

fn insert_rule<V>(
    named: &mut BTreeMap<String, StyleRule<V>>,
    name: String,
    parent: Option<String>,
) -> Result<&mut StyleRule<V>, CodecError> {
    let std::collections::btree_map::Entry::Vacant(entry) = named.entry(name) else {
        return Err(CodecError::Parse("ods: duplicate style in family".into()));
    };
    Ok(entry.insert(StyleRule {
        parent,
        value: None,
    }))
}

impl StyleFamily {
    fn from_part(
        xml: Option<&[u8]>,
        mut dates: Option<&mut DateStyles>,
        mut automatic_dates: Option<&mut DateStyles>,
    ) -> Result<Self, CodecError> {
        let mut styles = Self::default();
        let Some(xml) = xml else { return Ok(styles) };
        let mut reader = xml_reader(xml)?;
        let mut root = false;
        loop {
            match next_event(&mut reader)? {
                Event::Start(e) | Event::Empty(e) if reader.resolver().level() == 1 => {
                    if root || !element(&reader, &e, OFFICE, b"document-styles") {
                        return Err(CodecError::Parse("ods: invalid styles.xml root".into()));
                    }
                    root = true;
                }
                Event::Start(e) if reader.resolver().level() == 2 => {
                    if element(&reader, &e, OFFICE, b"styles") {
                        styles.read_group(&mut reader, false, dates.as_deref_mut())?;
                    } else if element(&reader, &e, OFFICE, b"automatic-styles") {
                        styles.read_group(&mut reader, true, automatic_dates.as_deref_mut())?;
                    }
                }
                Event::Eof if !root => {
                    return Err(CodecError::Parse("ods: missing styles root".into()));
                }
                Event::Eof => return Ok(styles),
                _ => {}
            }
        }
    }

    // ODF 1.2 §§19.498, 20.406. Read only direct table styles in this
    // container, and table:display only on their own style:table-properties.
    fn read_group(
        &mut self,
        reader: &mut Xml,
        automatic: bool,
        mut dates: Option<&mut DateStyles>,
    ) -> Result<(), CodecError> {
        let named = if automatic {
            &mut self.automatic
        } else {
            &mut self.common
        };
        let mut current = None;
        loop {
            let event = next_event(reader)?;
            if let Some(dates) = dates.as_deref_mut() {
                dates.observe(reader, &event, automatic)?;
            }
            match (reader.resolver().level(), &event) {
                (2, Event::End(_)) => break,
                (3, Event::Start(e) | Event::Empty(e)) => {
                    current = None;
                    if !element(reader, e, STYLE, b"style")
                        && !element(reader, e, STYLE, b"default-style")
                    {
                        continue;
                    }
                    if attr(reader, e, STYLE, b"family")?.as_deref() != Some("table") {
                        continue;
                    }
                    if local_name(e) == b"default-style" {
                        if !automatic {
                            current = Some(&mut self.default_value);
                        }
                    } else if let Some(name) =
                        attr(reader, e, STYLE, b"name")?.filter(|s| !s.is_empty())
                    {
                        let parent = attr(reader, e, STYLE, b"parent-style-name")?;
                        current = Some(&mut insert_rule(named, name, parent)?.value);
                    }
                }
                (4, Event::Start(e) | Event::Empty(e))
                    if element(reader, e, STYLE, b"table-properties") =>
                {
                    if let Some(hidden) = current.take() {
                        *hidden = match attr(reader, e, TABLE, b"display")?.as_deref() {
                            Some("false" | "0") => Some(true),
                            Some("true" | "1") => Some(false),
                            None => None,
                            Some(_) => {
                                return Err(CodecError::Parse("ods: invalid table:display".into()));
                            }
                        };
                    }
                }
                (_, Event::Eof) => return Err(CodecError::Parse("ods: truncated styles".into())),
                _ => {}
            }
        }
        if let Some(dates) = dates {
            dates.finish_group(automatic);
        }
        Ok(())
    }
}

impl<V: Clone + Default> StyleFamily<V> {
    fn group(&mut self, automatic: bool) -> &mut BTreeMap<String, StyleRule<V>> {
        if automatic {
            &mut self.automatic
        } else {
            &mut self.common
        }
    }

    // Only the initial reference can select an automatic style. All parent
    // lookups use common styles (ODF 1.2 §§16.2, 19.506). Consume parent links
    // to terminate cycles and cache shared chains without recursive descent.
    fn resolve(&mut self, mut name: Option<String>) -> V {
        let mut automatic = name.as_ref().and_then(|key| self.automatic.get_mut(key));
        if let Some(style) = automatic.as_deref_mut() {
            if let Some(result) = style.value.clone() {
                return result;
            }
            name = style.parent.take();
        }
        let mut path = Vec::new();
        let mut result = self.default_value.clone().unwrap_or_default();
        while let Some(key) = name
            && let Some(style) = self.common.get_mut(&key)
        {
            if let Some(value) = style.value.clone() {
                result = value;
                break;
            }
            name = style.parent.take();
            path.push(key);
        }
        for key in path {
            if let Some(style) = self.common.get_mut(&key) {
                style.value = Some(result.clone());
            }
        }
        if let Some(style) = automatic {
            style.value = Some(result.clone());
        }
        result
    }
}

/// Parses the spreadsheet body: `table:table` → `table:table-row` →
/// `table:table-cell`, positional, honouring column/row repeats and formulas.
/// A repeated *populated* cell or row is expanded to every position it
/// covers; empty repeats (Calc pads every table to its full width and height
/// that way) only advance the cursor.
#[allow(
    clippy::too_many_lines,
    reason = "one streaming pass keeps every table/row/cell state transition in a single auditable match"
)]
fn parse_content(
    xml: &[u8],
    styles: Option<&[u8]>,
    dates: &mut DateStyles,
) -> Result<Vec<ParsedSheet>, CodecError> {
    let mut styles = StyleFamily::from_part(styles, Some(dates), None)?;
    let mut reader = xml_reader(xml)?;
    // Automatic styles in styles.xml belong to that file alone.
    styles.automatic.clear();
    let mut root = false;

    let mut sheets: Vec<ParsedSheet> = Vec::new();
    let mut row: u32 = 0; // last-used 1-based row index
    let mut row_repeat: u32 = 1;
    let mut col: u32 = 0; // column cursor within the current row
    let mut row_cells: Vec<(u32, u32, CellInput)> = Vec::new();
    let mut budget = MAX_EXPANDED_REPEATS;

    let mut cur = OdsCell::default();
    let mut in_text_p = false;

    loop {
        match next_event(&mut reader)? {
            Event::Start(e) | Event::Empty(e) if reader.resolver().level() == 1 => {
                if root || !element(&reader, &e, OFFICE, b"document-content") {
                    return Err(CodecError::Parse("ods: invalid content.xml root".into()));
                }
                root = true;
            }
            Event::Start(e)
                if reader.resolver().level() == 2
                    && element(&reader, &e, OFFICE, b"automatic-styles") =>
            {
                styles.read_group(&mut reader, true, Some(dates))?;
            }
            Event::Start(e) | Event::Empty(e) if element(&reader, &e, TABLE, b"table") => {
                let name =
                    attr(&reader, &e, TABLE, b"name")?.unwrap_or_else(|| "Sheet".to_string());
                sheets.push(ParsedSheet {
                    name,
                    cells: Vec::new(),
                    hidden: styles.resolve(attr(&reader, &e, TABLE, b"style-name")?),
                });
                row = 0;
            }
            Event::Start(e) if local_name(&e) == b"table-row" => {
                row_repeat = attr(&reader, &e, TABLE, b"number-rows-repeated")?
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(1)
                    .max(1);
                col = 0;
                row_cells.clear();
            }
            Event::End(e) if end_local_name(&e) == b"table-row" => {
                let _ = &e;
                if let Some(sheet) = sheets.last_mut() {
                    place_row(sheet, &row_cells, row, row_repeat, &mut budget)?;
                }
                row_cells.clear();
                row = row.saturating_add(row_repeat); // repeated (usually empty) rows advance the counter
                row_repeat = 1;
            }
            Event::Empty(e)
                if local_name(&e) == b"table-cell" || local_name(&e) == b"covered-table-cell" =>
            {
                let cell = read_cell_attrs(&reader, &e, col.saturating_add(1))?;
                col = col.saturating_add(cell.repeat);
                if let Some(input) = resolve_cell(&cell) {
                    row_cells.push((cell.col, cell.repeat, input));
                }
            }
            Event::Start(e)
                if local_name(&e) == b"table-cell" || local_name(&e) == b"covered-table-cell" =>
            {
                cur = read_cell_attrs(&reader, &e, col.saturating_add(1))?;
                in_text_p = false;
            }
            Event::End(e)
                if end_local_name(&e) == b"table-cell"
                    || end_local_name(&e) == b"covered-table-cell" =>
            {
                let _ = &e;
                col = col.saturating_add(cur.repeat);
                if let Some(input) = resolve_cell(&cur) {
                    row_cells.push((cur.col, cur.repeat, input));
                }
                cur = OdsCell::default();
            }
            Event::Start(e) if element(&reader, &e, TEXT, b"p") => {
                if !cur.text.is_empty() {
                    cur.text.push('\n');
                }
                in_text_p = true;
            }
            Event::End(e)
                if end_local_name(&e) == b"p"
                    && reader.resolver().resolve_element(e.name()).0 == Bound(TEXT) =>
            {
                in_text_p = false;
            }
            Event::Empty(e) if in_text_p => match local_name(&e) {
                b"s" => {
                    let count = attr(&reader, &e, TEXT, b"c")?
                        .and_then(|c| c.parse::<usize>().ok())
                        .unwrap_or(1)
                        .max(1)
                        .min(MAX_SPACE_RUN.saturating_sub(cur.text.len()));
                    cur.text.extend(std::iter::repeat_n(' ', count));
                }
                b"tab" => cur.text.push('\t'),
                b"line-break" => cur.text.push('\n'),
                _ => {}
            },
            Event::Text(t) => {
                if in_text_p {
                    let txt = t
                        .xml10_content()
                        .map_err(|e| CodecError::Parse(format!("cell text: {e}")))?;
                    cur.text.push_str(&txt);
                }
            }
            Event::CData(t) if in_text_p => {
                let literal = t
                    .xml10_content()
                    .map_err(|e| CodecError::Parse(format!("cell CDATA: {e}")))?;
                cur.text.push_str(&literal);
            }
            Event::GeneralRef(r) if in_text_p => {
                cur.text.extend(crate::resolve_general_ref(&r));
            }
            Event::Eof if !root => {
                return Err(CodecError::Parse("ods: missing content root".into()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(sheets)
}

/// Writes one parsed row's cells into `sheet` at every row it repeats to and
/// every column each cell repeats to, within the grid, charging each copy
/// past the first against `budget`. A style-only cell (Calc formats whole
/// empty columns that way) is recorded once, at its first position.
fn place_row(
    sheet: &mut ParsedSheet,
    cells: &[(u32, u32, CellInput)],
    last_row: u32,
    row_repeat: u32,
    budget: &mut usize,
) -> Result<(), CodecError> {
    for row_offset in 1..=row_repeat {
        let Some(row) = last_row.checked_add(row_offset).filter(|r| *r <= MAX_ROW) else {
            break;
        };
        for (first_col, repeat, input) in cells {
            let populated = !input.value.is_empty() || input.formula.is_some();
            if !populated && row_offset > 1 {
                continue;
            }
            let repeat = if populated { *repeat } else { 1 };
            for col_offset in 0..repeat {
                let Some(col) = first_col.checked_add(col_offset).filter(|c| *c <= MAX_COL) else {
                    break;
                };
                if row_offset > 1 || col_offset > 0 {
                    *budget = budget.checked_sub(1).ok_or_else(|| {
                        CodecError::Parse(format!(
                            "ods: repeated cells expand past {MAX_EXPANDED_REPEATS} cells"
                        ))
                    })?;
                }
                sheet
                    .cells
                    .push((tilo_doc::sheet::a1::make_ref(col, row), input.clone()));
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct OdsCell {
    col: u32,
    repeat: u32,
    value_type: String,
    office_value: Option<String>,
    bool_value: Option<String>,
    date_value: Option<String>,
    string_value: Option<String>,
    formula: Option<String>,
    style: Option<String>,
    text: String,
}

fn read_cell_attrs(reader: &Xml, e: &BytesStart, col: u32) -> Result<OdsCell, CodecError> {
    let repeat = attr(reader, e, TABLE, b"number-columns-repeated")?
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    Ok(OdsCell {
        col,
        repeat,
        value_type: attr(reader, e, OFFICE, b"value-type")?.unwrap_or_default(),
        office_value: attr(reader, e, OFFICE, b"value")?,
        bool_value: attr(reader, e, OFFICE, b"boolean-value")?,
        date_value: attr(reader, e, OFFICE, b"date-value")?.or(attr(
            reader,
            e,
            OFFICE,
            b"time-value",
        )?),
        string_value: attr(reader, e, OFFICE, b"string-value")?,
        formula: attr(reader, e, TABLE, b"formula")?.filter(|f| !f.is_empty()),
        style: attr(reader, e, TABLE, b"style-name")?.filter(|s| !s.is_empty()),
        text: String::new(),
    })
}

fn resolve_cell(cell: &OdsCell) -> Option<CellInput> {
    let (cell_type, value) = match cell.value_type.as_str() {
        "float" | "percentage" | "currency" => (
            CellType::Number,
            cell.office_value
                .clone()
                .unwrap_or_else(|| cell.text.clone()),
        ),
        "boolean" => (
            CellType::Bool,
            match cell.bool_value.as_deref() {
                Some(v) if v.eq_ignore_ascii_case("true") || v == "1" => "true".to_string(),
                Some(_) => "false".to_string(),
                None => cell.text.clone(),
            },
        ),
        "date" | "time" => (
            CellType::Text,
            cell.date_value.clone().unwrap_or_else(|| cell.text.clone()),
        ),
        "string" => (
            CellType::Text,
            cell.string_value
                .clone()
                .unwrap_or_else(|| cell.text.clone()),
        ),
        _ => {
            if let Some(v) = &cell.office_value {
                (CellType::Number, v.clone())
            } else if !cell.text.is_empty() {
                (CellType::Text, cell.text.clone())
            } else {
                (CellType::Empty, String::new())
            }
        }
    };
    if value.is_empty() && cell.formula.is_none() && cell.style.is_none() {
        return None;
    }
    let cell_type = if value.is_empty() && cell.formula.is_none() {
        CellType::Empty
    } else {
        cell_type
    };
    Some(CellInput {
        value,
        cell_type,
        formula: cell.formula.clone(),
        style: cell.style.clone(),
    })
}

const CONTENT_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2" xmlns:calcext="urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0""#;

fn content_xml(
    snap: &WorkbookSnapshot,
    styles: Option<&[u8]>,
    dates: Option<&[u8]>,
) -> Result<String, CodecError> {
    let styles = StyleFamily::from_part(styles, None, None)
        .map_err(|e| CodecError::Export(e.to_string()))?;
    let default_hidden = styles.default_value.unwrap_or(false);
    let mut automatic = AutomaticDates::for_export(dates, snap)?;
    let mut style_attr = String::new();
    // Only sheets differing from the preserved table default need a style.
    if snap
        .sheets
        .iter()
        .any(|sheet| sheet.hidden != default_hidden)
    {
        let mut suffix = 1usize;
        while styles.common.contains_key(&format!("ta{suffix}"))
            || styles.automatic.contains_key(&format!("ta{suffix}"))
        {
            suffix = suffix.saturating_add(1);
        }
        // The override shows sheets for a hidden default, and hides them otherwise.
        let display = default_hidden;
        let _ = write!(
            automatic,
            r#"<style:style style:name="ta{suffix}" style:family="table"><style:table-properties table:display="{display}"/></style:style>"#
        );
        style_attr = format!(r#" table:style-name="ta{suffix}""#);
    }
    if !automatic.is_empty() {
        automatic = format!(
            r#"<office:automatic-styles xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:number="urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0">{automatic}</office:automatic-styles>"#
        );
    }
    let mut tables = String::new();
    for sheet in &snap.sheets {
        let attr = if sheet.hidden == default_hidden {
            ""
        } else {
            &style_attr
        };
        tables.push_str(&table_xml(sheet, attr));
    }
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content {CONTENT_NS}>{automatic}<office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
    ))
}

fn table_xml(sheet: &SheetView, style_attr: &str) -> String {
    let mut by_row: BTreeMap<u32, Vec<&CellView>> = BTreeMap::new();
    let mut max_col = 1u32;
    for c in &sheet.cells {
        by_row.entry(c.row).or_default().push(c);
        max_col = max_col.max(c.col);
    }
    let mut rows_xml = String::new();
    let mut prev_row = 0u32;
    for (&row, cells) in &by_row {
        if row > prev_row.saturating_add(1) {
            let gap = row.saturating_sub(prev_row).saturating_sub(1);
            let _ = write!(
                rows_xml,
                r#"<table:table-row table:number-rows-repeated="{gap}"><table:table-cell/></table:table-row>"#
            );
        }
        rows_xml.push_str("<table:table-row>");
        let mut prev_col = 0u32;
        let mut ordered = cells.clone();
        ordered.sort_by_key(|c| c.col);
        for c in ordered {
            if c.col > prev_col.saturating_add(1) {
                let gap = c.col.saturating_sub(prev_col).saturating_sub(1);
                let _ = write!(
                    rows_xml,
                    r#"<table:table-cell table:number-columns-repeated="{gap}"/>"#
                );
            }
            rows_xml.push_str(&cell_xml(c));
            prev_col = c.col;
        }
        rows_xml.push_str("</table:table-row>");
        prev_row = row;
    }
    format!(
        r#"<table:table table:name="{}"{style_attr}><table:table-column table:number-columns-repeated="{}"/>{}</table:table>"#,
        escape_attr_quotes(&sheet.name),
        max_col,
        rows_xml
    )
}

fn cell_xml(cell: &CellView) -> String {
    let formula_attr = cell
        .formula
        .as_deref()
        .map(|f| format!(r#" table:formula="{}""#, escape_attr_quotes(f)))
        .unwrap_or_default();
    let style_attr = cell
        .style
        .as_deref()
        .map(|s| format!(r#" table:style-name="{}""#, escape_attr_quotes(s)))
        .unwrap_or_default();
    let (value_attrs, body): (String, String) = match cell.cell_type {
        CellType::Number => (
            format!(
                r#" office:value-type="float" office:value="{}""#,
                escape_attr_quotes(&cell.value)
            ),
            format!("<text:p>{}</text:p>", escape_attr_quotes(&cell.value)),
        ),
        CellType::Text => (
            r#" office:value-type="string""#.to_string(),
            format!("<text:p>{}</text:p>", escape_attr_quotes(&cell.value)),
        ),
        CellType::Bool => {
            let b = if cell.value.eq_ignore_ascii_case("true") || cell.value == "1" {
                "true"
            } else {
                "false"
            };
            (
                format!(r#" office:value-type="boolean" office:boolean-value="{b}""#),
                format!("<text:p>{b}</text:p>"),
            )
        }
        CellType::Error => (
            r#" office:value-type="float" calcext:value-type="error""#.to_string(),
            format!("<text:p>{}</text:p>", escape_attr_quotes(&cell.value)),
        ),
        CellType::Empty => (String::new(), String::new()),
    };
    format!(r"<table:table-cell{value_attrs}{formula_attr}{style_attr}>{body}</table:table-cell>")
}

fn meta_xml(props: &BTreeMap<String, String>) -> String {
    let fields = crate::office_props::odf::modeled_children(|key| props.get(key).cloned());
    let ns = crate::office_props::odf::META_NS;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta {ns}><office:meta>{fields}</office:meta></office:document-meta>"#
    )
}

fn manifest_xml(has_styles: bool) -> String {
    let styles_entry = if has_styles {
        r#"<manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>"#
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="{MIMETYPE}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>{styles_entry}</manifest:manifest>"#
    )
}

fn is_preserved_part(name: &str) -> bool {
    !(name == "mimetype"
        || name == "content.xml"
        || name == "meta.xml"
        || name == "META-INF/manifest.xml"
        || name.ends_with('/'))
}
