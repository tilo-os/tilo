//! The `RichText` imports: `RichText(...)` (with a time as a part, `rich_time`),
//! `RichText.from_markdown(text)`, and the members `r.excerpt`, `r.text`, `r.markdown`,
//! `r.references`, `r.people`, `r.relinked(...)`, `r.appended(other)` and `r.is_empty()` (see
//! [`crate::rich`]).
//!
//! `r.excerpt`, `r.text` and `r.markdown` are the text as the person running the code reads
//! it: each reference to a resource they hold by its title now, one they cannot read as only
//! being there ([`Core::read_rich`]), never the title the text was written with. `r.markdown`
//! is the document as Markdown, each picture written where its bytes are
//! (`![](tilo-blob://…)`).

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::abi::Imp;
use crate::core::{Args, Core, HResult, ret_i32, trap};
use crate::engine::Wasm;
use crate::ids::Actor;
use crate::rich::{Reference, RichValue};
use crate::value::{RefValue, ResourceRef, Value};

/// `r.excerpt`: the first line with text.
pub const PART_EXCERPT: i32 = 0;
/// `r.text`: the whole text, a line per paragraph.
pub const PART_TEXT: i32 = 1;
/// `r.references`: the resources it refers to, as `host.Resource`s.
pub const PART_REFERENCES: i32 = 2;
/// `r.people`: the people it mentions.
pub const PART_PEOPLE: i32 = 3;
/// `r.markdown`: the document as Markdown.
pub const PART_MARKDOWN: i32 = 4;
/// The sources this document's pictures name, in the order they stand: one a host kept is an
/// address of the workspace's content, one a sender wrote is the address it names, which nothing
/// is read from until a person asks.
pub const PART_IMAGES: i32 = 5;
/// `r.links`: the addresses the document's links name, in the order they stand, each once: a page
/// of a bundle (`#page-…`), a resource (`tilo://open#…`), or one outside (`https://…`).
pub const PART_LINKS: i32 = 6;
/// `r.checkboxes`: one state per checklist item, in reading order.
pub const PART_CHECKBOXES: i32 = 7;

fn checkbox_states(blocks: &[tilo_doc::snapshot::BlockView], out: &mut Vec<Value>) {
    for block in blocks {
        if block.kind == "list_item"
            && let Some(done) = block.bool_attr("checked")
        {
            out.push(Value::Bool(done));
        }
        if !block.children.is_empty() {
            checkbox_states(&block.children, out);
        }
    }
}

// Document find reports bytes. Reading, selection and RichText edits count characters.
// Advance through each block once, even when a short word occurs thousands of times.
fn match_ranges(rich: &RichValue, query: &str) -> Value {
    let mut hits = Vec::new();
    if !query.is_empty() {
        for (index, block) in rich.blocks.iter().enumerate() {
            let mut byte = 0;
            let mut character = 0usize;
            for (start, end) in
                tilo_doc::find::ranges(&block.text, query, tilo_doc::find::FindOptions::default())
            {
                let Some((before, matched)) =
                    block.text.get(byte..start).zip(block.text.get(start..end))
                else {
                    continue;
                };
                let first = character.saturating_add(before.chars().count());
                character = first.saturating_add(matched.chars().count());
                byte = end;
                hits.push(Value::List(
                    [index, first, character]
                        .into_iter()
                        .map(|n| Value::Int(i64::try_from(n).unwrap_or(i64::MAX)))
                        .collect(),
                ));
            }
        }
    }
    Value::List(hits)
}

impl Core {
    /// `r.part`: one of a text's parts ([`PART_EXCERPT`] … [`PART_CHECKBOXES`]).
    fn rich_part(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let which = a.h(1)?;
        if which == PART_CHECKBOXES {
            // Read just the block attributes in place, even on a long page
            // with pictures and references. No prose needs resolving here.
            let states = self.with_val(a.h(0)?, |value| {
                let Value::Rich(r) = value else {
                    return trap(format!("expected rich text, got {}", value.kind_name()));
                };
                let mut states = Vec::new();
                checkbox_states(&r.blocks, &mut states);
                Ok(states)
            })?;
            return self.ret_h(Value::List(states));
        }
        let r = self.rich_arg(a.h(0)?)?;
        let part = match which {
            PART_EXCERPT => Value::Text(self.read_rich(&r, true)),
            PART_TEXT => Value::Text(self.read_rich(&r, false)),
            PART_MARKDOWN => Value::Text(tilo_doc_codecs::rich::markdown_of_blocks(&r.blocks)),
            PART_REFERENCES => Value::List(self.referenced(&r)?),
            PART_IMAGES => Value::List(r.images().into_iter().map(Value::text).collect()),
            PART_LINKS => Value::List(r.links().into_iter().map(Value::text).collect()),
            PART_PEOPLE => Value::List(
                r.references()
                    .into_iter()
                    .filter_map(|r| match r {
                        Reference::Member(member) => Some(Value::Actor(Actor::Member(member))),
                        Reference::Resource(_) => None,
                    })
                    .collect(),
            ),
            other => return trap(format!("rich_part: no part {other}")),
        };
        self.ret_h(part)
    }

    pub(crate) fn rich_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::RichNew => {
                let parts = match self.val(a.h(0)?)? {
                    Value::List(parts) => parts,
                    other => {
                        return trap(format!(
                            "rich_new: expected a list, got {}",
                            other.kind_name()
                        ));
                    }
                };
                let mut out = RichValue::default();
                for part in parts {
                    self.push_part(&mut out, part)?;
                }
                self.ret_h(Value::Rich(out))
            }
            Imp::RichPart => self.rich_part(a),
            Imp::RichMatchRanges => {
                let query = self.text(a.h(1)?)?;
                let matches = self.with_val(a.h(0)?, |value| match value {
                    Value::Rich(rich) => Ok(match_ranges(rich, &query)),
                    other => trap(format!("expected rich text, got {}", other.kind_name())),
                })?;
                self.ret_h(matches)
            }
            Imp::RichEmpty => ret_i32(i32::from(self.rich_arg(a.h(0)?)?.is_empty())),
            Imp::RichAppended => self.rich_appended(a),
            Imp::RichRelinked => self.rich_relinked(a),
            Imp::RichFromMarkdown | Imp::RichFromHtml | Imp::RichFromDocument => {
                self.rich_from_text(imp, a)
            }
            Imp::RichMarked
            | Imp::RichTableEdited
            | Imp::RichCellWritten
            | Imp::RichReplaced
            | Imp::RichResolved => self.rich_edit(imp, a),
            Imp::RichStyleNames
            | Imp::RichStyleLook
            | Imp::RichStyleSet
            | Imp::RichStyleCopied
            | Imp::RichStyleRemoved => self.rich_style(imp, a),
            // `r.markdown(links: pages, from: folder)`: the document as Markdown, each reference
            // to a page of the bundle written as the link to that page — the path from the
            // folder this one is written in, so a reader of the file follows it to the note.
            Imp::RichMarkdown => {
                let r = self.rich_arg(a.h(0)?)?;
                let pages = self.text_map(a.h(1)?)?;
                let from = self.text(a.h(2)?)?;
                let linked = pages_written(&r.blocks, &pages, &from);
                self.ret_h(Value::Text(tilo_doc_codecs::rich::markdown_of_blocks(
                    &linked,
                )))
            }
            // `RichText.embed(r)`: the text whose one paragraph projects `r`, which is what a
            // card of it shows where the text is drawn.
            Imp::RichEmbed => {
                let referred = match self.val(a.h(0)?)? {
                    Value::Ref(referred) => referred,
                    other => {
                        return trap(format!(
                            "rich_embed: expected a resource, got {}",
                            other.kind_name()
                        ));
                    }
                };
                let (title, reference) = self.reference_of(&referred)?;
                let mut out = RichValue::default();
                out.push_projection(&title, &reference);
                self.ret_h(Value::Rich(out))
            }
            Imp::RichTime => {
                let at = match self.val(a.h(0)?)? {
                    Value::Text(at) => at,
                    other => {
                        return trap(format!(
                            "rich_time: expected a time, got {}",
                            other.kind_name()
                        ));
                    }
                };
                let mut out = RichValue::default();
                out.push_time(&at);
                self.ret_h(Value::Rich(out))
            }
            _ => trap("not a rich text import"),
        }
    }

    /// `RichText.from_document(file)`: a Word, `OpenDocument`, RTF, HTML, Markdown or plain text
    /// file as the blocks an editor shows, with the comments and tracked changes the file carries
    /// marked over the words they are about.
    fn rich_from_document(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let file = self.file_arg(a.h(0)?)?;
        let ext = file
            .name
            .rsplit_once('.')
            .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase());
        let answer = match self.file_bytes(&file) {
            Ok(bytes) if bytes.len() > tilo_doc_codecs::convert::MAX_DOCUMENT_BYTES => {
                Err(format!(
                    "{} is larger than {}",
                    file.name,
                    tilo_doc_codecs::convert::MAX_DOCUMENT_BYTES
                ))
            }
            Ok(bytes) => tilo_doc_codecs::rich::import_document_rich(&ext, &bytes)
                .map(|imported| {
                    // Persist any embedded images from the .docx/.odt package into the device's
                    // content store so `tilo-blob://<hash>` renders and re-exports across formats.
                    for (hash, media_bytes) in imported.media.iter() {
                        let _ = self.keep_bytes(hash, "application/octet-stream", media_bytes);
                    }
                    RichValue {
                        blocks: imported.blocks,
                        styles: if imported.styles.is_empty() {
                            None
                        } else {
                            Some(imported.styles)
                        },
                    }
                })
                .map_err(|why| format!("{} is not a document: {why}", file.name)),
            Err(why) => Err(why),
        };
        self.result(answer.map(Value::Rich))
    }

    /// `RichText.from_markdown(text, links: pages, from: folder)` and `RichText.from_html(text)`:
    /// the document a text says, read the one way every app reads one
    /// (`tilo_doc_codecs::rich`).
    fn rich_from_text(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            // `RichText.from_markdown(text, links: pages, from: folder)`: the document a
            // Markdown text says, a picture kept as the Markdown it is written as, and a link to
            // a page of the bundle the reference to that page — a note whose file the export
            // wrote, which a reader opens by the reference and what links to it lists.
            Imp::RichFromDocument => self.rich_from_document(a),
            Imp::RichFromMarkdown => {
                let markdown = self.text(a.h(0)?)?;
                let pages = self.text_map(a.h(1)?)?;
                let from = self.text(a.h(2)?)?;
                let app = self.text(a.h(3)?)?;
                match tilo_doc_codecs::rich::blocks_of_markdown(&markdown) {
                    Ok(blocks) => {
                        let blocks = pages_read(blocks, &pages, &from, &app);
                        self.ret_h(Value::Rich(RichValue {
                            blocks,
                            styles: None,
                        }))
                    }
                    Err(why) => trap(format!("this text is not a document: {why}")),
                }
            }
            // `RichText.from_html(text)`: the document an HTML text says — a message its sender
            // formatted says one. Scripts and styles are not part of it, and a picture keeps the
            // address it names, so the read reaches nothing outside the text.
            Imp::RichFromHtml => {
                let html = self.text(a.h(0)?)?;
                match tilo_doc_codecs::rich::blocks_of_html(&html) {
                    Ok(blocks) => self.ret_h(Value::Rich(RichValue {
                        blocks,
                        styles: None,
                    })),
                    Err(why) => trap(format!("this text is not an HTML document: {why}")),
                }
            }
            _ => trap("not a rich text import"),
        }
    }

    /// The members that change the document: `r.marked`, `r.table_edited`, `r.cell_written` and
    /// `r.replaced` answer the document with the change.
    fn rich_edit(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            // `r.marked(name, value, at: anchor, start, end)`: the document with the mark over
            // the words it is about — a comment anchored where the person selected, written in
            // the same change that makes it.
            Imp::RichMarked => {
                let r = self.rich_arg(a.h(0)?)?;
                let name = self.text(a.h(1)?)?;
                let value = self.text(a.h(2)?)?;
                let at = self.text(a.h(3)?)?;
                let start = usize::try_from(a.long(4)?).unwrap_or(usize::MAX);
                let end = usize::try_from(a.long(5)?).unwrap_or(usize::MAX);
                match r.marked(&name, &value, &at, start, end) {
                    Ok(marked) => self.ret_h(Value::Rich(marked)),
                    Err(why) => trap(why),
                }
            }
            // `r.table_edited(table:, edit:, row:, column:)`: a table's rows and columns changed
            // in its own paragraph, as the editor's grid changes them.
            Imp::RichTableEdited => {
                let r = self.rich_arg(a.h(0)?)?;
                let table = usize::try_from(a.long(1)?).unwrap_or(0);
                let edit = self.text(a.h(2)?)?;
                let row = usize::try_from(a.long(3)?).unwrap_or(usize::MAX);
                let column = usize::try_from(a.long(4)?).unwrap_or(usize::MAX);
                match r.table_edited(table, &edit, row, column) {
                    Ok(edited) => self.ret_h(Value::Rich(edited)),
                    Err(why) => trap(why),
                }
            }
            // `r.cell_written(table:, row:, column:, text:)`: one cell's words rewritten.
            Imp::RichCellWritten => {
                let r = self.rich_arg(a.h(0)?)?;
                let table = usize::try_from(a.long(1)?).unwrap_or(0);
                let row = usize::try_from(a.long(2)?).unwrap_or(usize::MAX);
                let column = usize::try_from(a.long(3)?).unwrap_or(usize::MAX);
                let text = self.text(a.h(4)?)?;
                match r.cell_written(table, row, column, &text) {
                    Ok(written) => self.ret_h(Value::Rich(written)),
                    Err(why) => trap(why),
                }
            }
            // `r.replaced(find, with, all:)`: words replaced where they stand, marks kept.
            Imp::RichReplaced => {
                let r = self.rich_arg(a.h(0)?)?;
                let find = self.text(a.h(1)?)?;
                let with = self.text(a.h(2)?)?;
                let all = a.h(3)? != 0;
                self.ret_h(Value::Rich(r.replaced(&find, &with, all).0))
            }
            // `r.resolved(change: id, accept: yes)`: the document with the recorded change `id`
            // accepted or rejected — every change when it names none.
            Imp::RichResolved => {
                let r = self.rich_arg(a.h(0)?)?;
                let change = self.text(a.h(1)?)?;
                let accept = a.h(2)? != 0;
                self.ret_h(Value::Rich(r.resolved(&change, accept)))
            }
            _ => trap("not a rich text import"),
        }
    }

    /// The document's style table: read, and changed as a new value of the document.
    fn rich_style(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::RichStyleNames => {
                let r = self.rich_arg(a.h(0)?)?;
                self.ret_h(Value::List(
                    r.style_names().into_iter().map(Value::Text).collect(),
                ))
            }
            Imp::RichStyleLook => {
                let r = self.rich_arg(a.h(0)?)?;
                let style = self.text(a.h(1)?)?;
                let key = self.text(a.h(2)?)?;
                self.ret_h(Value::Text(r.style_look(&style, &key)))
            }
            Imp::RichStyleSet => {
                let r = self.rich_arg(a.h(0)?)?;
                let style = self.text(a.h(1)?)?;
                let key = self.text(a.h(2)?)?;
                let value = self.text(a.h(3)?)?;
                match r.style_set(&style, &key, &value) {
                    Ok(set) => self.ret_h(Value::Rich(set)),
                    Err(why) => trap(why),
                }
            }
            Imp::RichStyleCopied => {
                let r = self.rich_arg(a.h(0)?)?;
                let style = self.text(a.h(1)?)?;
                let named = self.text(a.h(2)?)?;
                match r.style_copied(&style, &named) {
                    Ok(copied) => self.ret_h(Value::Rich(copied)),
                    Err(why) => trap(why),
                }
            }
            Imp::RichStyleRemoved => {
                let r = self.rich_arg(a.h(0)?)?;
                let style = self.text(a.h(1)?)?;
                match r.style_removed(&style) {
                    Ok(removed) => self.ret_h(Value::Rich(removed)),
                    Err(why) => trap(why),
                }
            }
            _ => trap("not a rich text import"),
        }
    }

    /// The text of `r` as the person running the code reads it (its first line with text,
    /// for `excerpt`): each reference as the store says it reads for them
    /// ([`crate::store::Store::reading`]). A view that reads it is read again when a resource
    /// it refers to changes.
    pub fn read_rich(&self, r: &RichValue, excerpt: bool) -> String {
        let unshared = self.unshared();
        let mut reads: Vec<(String, String)> = Vec::new();
        let text = {
            let store = self.store.borrow();
            let registry = self.registry.borrow();
            let mut read = |reference: &Reference| {
                let reading = store.reading(reference);
                // What it is called now is read from the resource: a view reading this reads
                // again when the resource is renamed or arrives.
                if let Some(target) = crate::rich::resource_id(reference)
                    .and_then(|id| ResourceRef::parse_id(id, String::new()))
                {
                    let id = target.id_string();
                    reads.push((id.clone(), crate::store::ANY_FIELD.to_owned()));
                    if let Ok(ty) = store.type_of(&target)
                        && let Some((_, info)) = registry.type_info(&ty)
                    {
                        reads.extend(info.fields.iter().map(|f| (id.clone(), f.id.clone())));
                    }
                }
                reading
            };
            if excerpt {
                r.read_excerpt(&mut read, &unshared)
            } else {
                r.read_text(&mut read, &unshared)
            }
        };
        if !reads.is_empty() && self.frames.borrow().depth() > 0 {
            self.note_reads(reads);
        }
        text
    }

    /// What a reference to a resource the reader cannot read says, in their language: the
    /// platform's phrase, the chip's wording.
    #[must_use]
    pub fn unshared(&self) -> String {
        let id = tilo_reference::embed::UNSHARED_PHRASE;
        self.word_args(id, &[], tilo_reference::embed::UNSHARED)
    }

    pub(crate) fn rich_arg(&self, h: i32) -> HResult<RichValue> {
        self.with_val(h, |v| match v {
            Value::Rich(r) => Ok(r.clone()),
            other => trap(format!("expected rich text, got {}", other.kind_name())),
        })
    }

    /// Append one part of `RichText(...)`: text as it is, rich text with its formatting, a
    /// person or a resource as a run naming it and referring to it.
    fn push_part(&self, out: &mut RichValue, part: Value) -> HResult<()> {
        match part {
            Value::Text(text) => out.push_text(&text),
            Value::Rich(rich) => out.push_rich(&rich),
            Value::Actor(p) => {
                let name = self
                    .names
                    .borrow()
                    .as_ref()
                    .and_then(|host| host.name(&p))
                    .unwrap_or_else(|| p.id().to_owned());
                // A mention links a person; anyone else is named in the text.
                match p.member_id().filter(|member| member.is_person()) {
                    Some(person) => {
                        out.push_reference(&format!("@{name}"), &Reference::Member(person.clone()));
                    }
                    None => out.push_text(&format!("@{name}")),
                }
            }
            Value::Ref(r) => {
                let (title, reference) = self.reference_of(&r)?;
                out.push_reference(&title, &reference);
            }
            other => {
                return trap(format!(
                    "a {} cannot be a part of rich text: give text, rich text, a person or a resource",
                    other.kind_name()
                ));
            }
        }
        Ok(())
    }

    /// The run a reference to `r` reads as (its title) and the reference.
    fn reference_of(&self, r: &RefValue) -> HResult<(String, Reference)> {
        let (pkg, _) = self
            .registry
            .borrow()
            .type_info(&r.target.ty)
            .ok_or_else(|| {
                format!(
                    "type `{}` is not declared by any loaded package",
                    r.target.ty
                )
            })?;
        let meta = &pkg.meta;
        let Some(declared) = meta.types.iter().find(|t| t.id == r.target.ty) else {
            return trap(format!("type `{}` is not declared", r.target.ty));
        };
        let title = self.title_of(&r.target, meta, declared)?;
        Ok((
            title,
            crate::rich::resource_reference(&meta.app, &declared.name, &r.target),
        ))
    }

    /// The resources `r` refers to that this store holds, as references.
    fn referenced(&self, r: &RichValue) -> HResult<Vec<Value>> {
        let author = Some(self.module_of_frame()?);
        let store = self.store.borrow();
        let mut out = Vec::new();
        for reference in r.references() {
            let Some(id) = crate::rich::resource_id(&reference) else {
                continue;
            };
            let Some(mut target) = ResourceRef::parse_id(id, String::new()) else {
                continue;
            };
            // What this reader cannot reach is left out: a reference never grants a read.
            let Ok(ty) = store.type_of(&target) else {
                continue;
            };
            target.ty = ty;
            out.push(Value::Ref(RefValue {
                target: Rc::new(target),
                author: author.clone(),
            }));
        }
        Ok(out)
    }

    /// A map the code holds (`Map<Text>()`, or one a view was handed), as its entries: the text
    /// each key leads to.
    fn text_map(&self, h: i32) -> HResult<BTreeMap<String, String>> {
        let Value::Map(entries) = self.val(h)? else {
            return trap("expected a map of text");
        };
        Ok(entries
            .into_iter()
            .filter_map(|(key, value)| {
                Some((key.as_text()?.to_owned(), value.as_text()?.to_owned()))
            })
            .collect())
    }
}

impl Core {
    /// `r.appended(other)`: the document with `other`'s paragraphs following as paragraphs of
    /// their own, which is how appending a document to another reads (`RichText(a, b)`
    /// continues the last paragraph instead).
    fn rich_appended(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let r = self.rich_arg(a.h(0)?)?;
        let other = self.rich_arg(a.h(1)?)?;
        self.ret_h(Value::Rich(r.appended(&other)))
    }

    /// `r.relinked(links: pages, sources: sources)`: the document `r` is, block for block, with
    /// each link to a page of `pages` (the address it stands at, by the resource it is) the
    /// reference to that resource, as a bundle of pages reads one ([`pages_read`]), and each
    /// picture whose source is a key of `sources` showing the source it names there.
    fn rich_relinked(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let r = self.rich_arg(a.h(0)?)?;
        let pages = self.text_map(a.h(1)?)?;
        let sources = self.text_map(a.h(2)?)?;
        let app = self.text(a.h(3)?)?;
        let styles = r.styles.clone();
        let blocks = pages_read(r.blocks, &pages, "", &app)
            .into_iter()
            .map(|block| picture_moved(block, &sources))
            .collect();
        self.ret_h(Value::Rich(RichValue { blocks, styles }))
    }
}

/// `block` with the picture it is, `![alt](source)` alone in a paragraph, showing the source
/// `sources` gives for its own; every other block, and a picture of a source `sources` does not
/// name, as it is. A mark that reached the end of the text reaches the end of the new one.
fn picture_moved(
    mut block: tilo_doc::snapshot::BlockView,
    sources: &BTreeMap<String, String>,
) -> tilo_doc::snapshot::BlockView {
    // A picture read from HTML is an `image` block: the source `sources` gives is the address
    // its bytes were kept at, which the block shows by as a kept blob.
    if block.kind == "image" {
        let Some(source) = crate::rich::picture_source(&block) else {
            return block;
        };
        let Some(moved) = sources.get(&source) else {
            return block;
        };
        block.attrs.remove("src");
        block.attrs.insert(
            "blob".to_owned(),
            tilo_doc::AttrVal::Str(moved.trim_start_matches("tilo-blob://").to_owned()),
        );
        return block;
    }
    if block.kind != "paragraph" || !block.text.starts_with("![") || !block.text.ends_with(')') {
        return block;
    }
    let Some(open) = block.text.rfind("](") else {
        return block;
    };
    let source = block
        .text
        .get(open.saturating_add(2)..block.text.len().saturating_sub(1))
        .unwrap_or_default();
    let Some(moved) = sources.get(source) else {
        return block;
    };
    let before = block.text.chars().count();
    let alt = block.text.get(..open).unwrap_or_default().to_owned();
    block.text = format!("{alt}]({moved})");
    let after = block.text.chars().count();
    let kept = alt.chars().count().saturating_add(2);
    for mark in &mut block.marks {
        let shift = |at: usize| if at >= before { after } else { at.min(kept) };
        mark.start = shift(mark.start);
        mark.end = shift(mark.end);
    }
    block
}

/// `blocks` as Markdown writes a bundle of pages: each reference to a page of `pages` — the
/// address the page stands at, by the resource it is — a link to it, the path from `from`, the
/// folder the page this text is in stands at. Every other reference stays what it was: text
/// naming a resource no file of the bundle holds.
fn pages_written(
    blocks: &[tilo_doc::snapshot::BlockView],
    pages: &BTreeMap<String, String>,
    from: &str,
) -> Vec<tilo_doc::snapshot::BlockView> {
    blocks
        .iter()
        .map(|block| {
            let mut out = block.clone();
            for mark in &mut out.marks {
                if mark.name != crate::rich::MENTION && mark.name != crate::rich::PROJECTION {
                    continue;
                }
                let Some(reference) = mark.value.as_str().and_then(Reference::of_mark) else {
                    continue;
                };
                let Some(path) = crate::rich::resource_id(&reference).and_then(|id| pages.get(id))
                else {
                    continue;
                };
                tilo_doc::schema::MARK_LINK.clone_into(&mut mark.name);
                mark.value = tilo_doc::document::MarkValue::Str(format!(
                    "<{}>",
                    crate::rich::relative_path(from, path)
                ));
            }
            out
        })
        .collect()
}

/// `blocks` as a bundle of pages reads: each link to a page of `pages` — the path it stands at,
/// by the resource it is, read from `from`, the folder this page stands at — the reference to
/// that resource, of the app `app`. A paragraph that is one such link and nothing else is the
/// card of the page it names, which is how an embed of it is written.
fn pages_read(
    blocks: Vec<tilo_doc::snapshot::BlockView>,
    pages: &BTreeMap<String, String>,
    from: &str,
    app: &str,
) -> Vec<tilo_doc::snapshot::BlockView> {
    blocks
        .into_iter()
        .map(|mut block| {
            let mut found: Vec<(usize, usize, String)> = Vec::new();
            for mark in &block.marks {
                if mark.name != tilo_doc::schema::MARK_LINK {
                    continue;
                }
                let Some(id) = mark
                    .value
                    .as_str()
                    .and_then(|href| crate::rich::bundle_path(from, href))
                    .and_then(|path| pages.get(&path))
                else {
                    continue;
                };
                found.push((mark.start, mark.end, id.clone()));
            }
            if found.is_empty() {
                return block;
            }
            let len = block.text.chars().count();
            let alone = block.kind == "paragraph"
                && found.len() == 1
                && found
                    .first()
                    .is_some_and(|(start, end, _)| *start == 0 && *end == len);
            block.marks.retain(|mark| {
                !(mark.name == tilo_doc::schema::MARK_LINK
                    && found
                        .iter()
                        .any(|(start, end, _)| *start == mark.start && *end == mark.end))
            });
            for (start, end, id) in found {
                block.marks.push(tilo_doc::document::MarkSpan {
                    name: if alone {
                        crate::rich::PROJECTION
                    } else {
                        crate::rich::MENTION
                    }
                    .to_owned(),
                    start,
                    end,
                    value: tilo_doc::document::MarkValue::Str(
                        Reference::resource(
                            app,
                            String::new(),
                            crate::rich::published_id(app, &id),
                        )
                        .mark_value(),
                    ),
                });
            }
            block
        })
        .collect()
}
