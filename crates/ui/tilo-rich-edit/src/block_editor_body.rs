//! A document's body: what [`BlockEditor`] edits when a view binds it to a field.

use std::rc::Rc;

use tilo_ui_graph::rich::RichText;

use crate::block_editor::FindReplace;
use crate::rich_doc;
use crate::{Block, BlockContent, BlockEditor, PresenceKeyFn};
use tilo_ui_base::{component::Bound, component::Value};
use tilo_ui_base::{presence::PathSegment, presence::PresenceKey};

#[derive(Clone)]
pub(super) enum Stored {
    Markdown(Bound<String>),
    Rich(Bound<RichText>),
}

/// How a document's tracked changes are shown, as the person reading chose: as changes with what
/// each one did, as plain marks of the words written and removed, or not at all — the text as
/// accepting every change leaves it. Presentation only: the document keeps every change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Markup {
    /// Insertions in the accent ink and deletions struck through in the danger one, each a
    /// change the person accepts or rejects.
    #[default]
    All,
    /// The same words marked, in the text's own ink: underlined where written, struck where
    /// removed, without the change's own colour.
    Simple,
    /// The accepted reading: the words written are words and the words removed are not there.
    None,
}

impl Markup {
    /// The markup a view names (`all`, `simple`, `none`); every other name is all of it.
    #[must_use]
    pub fn of_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "simple" => Self::Simple,
            "none" | "accepted" => Self::None,
            _ => Self::All,
        }
    }
}

impl Stored {
    fn of(&self) -> Held {
        match self {
            Self::Markdown(value) => Held::Markdown(value.state.with(Clone::clone)),
            Self::Rich(value) => Held::Rich(value.state.with(Clone::clone)),
        }
    }

    fn revision(&self) -> u64 {
        match self {
            Self::Markdown(value) => value.state.revision(),
            Self::Rich(value) => value.state.revision(),
        }
    }
}

#[derive(Clone, PartialEq)]
enum Held {
    Markdown(String),
    Rich(RichText),
}

pub(super) struct BodyBinding {
    field: Stored,
    shown: Held,
    seen: u64,
    /// The gesture the next edit belongs to, when the document changed as one part of an act
    /// that made more than one change: a picture's insert and the app naming it, one step of
    /// the person's ([`BlockEditor::place_picture`]).
    gesture: Option<tilo_actions::ActionId>,
    /// Whether the document records the person's changes: what the app's own field says.
    record: bool,
    /// How the document's changes are shown, which the person reading chose.
    markup: Markup,
}

impl BodyBinding {
    /// Whether a view bound the editor to a document rather than showing rich text: the
    /// binding the view named is the one that carries an edit.
    pub(super) fn bound(rich: &Bound<RichText>, markdown: &Bound<String>) -> bool {
        rich.edits.is_some() || markdown.edits.is_some()
    }

    pub(super) fn of(
        rich: Bound<RichText>,
        markdown: Bound<String>,
        placeholder: Option<String>,
        record: bool,
        markup: Markup,
    ) -> (Self, String) {
        let field = match (rich.edits.is_some(), markdown.edits.is_some()) {
            (false, true) => Stored::Markdown(markdown),
            _ => Stored::Rich(rich),
        };
        let shown = project(field.of(), markup);
        let seen = field.revision();
        (
            Self {
                field,
                shown,
                seen,
                gesture: None,
                record,
                markup,
            },
            placeholder.unwrap_or_default(),
        )
    }

    /// Whether the document records changes, and how they are shown: the app's field and the
    /// person's own choice of markup. `true` when either changed, so the editor shows the text
    /// again as the new choice reads it.
    pub(super) fn set_showing(&mut self, record: bool, markup: Markup) -> bool {
        if self.record == record && self.markup == markup {
            return false;
        }
        self.record = record;
        self.markup = markup;
        self.shown = project(self.field.of(), markup);
        true
    }

    /// The edit the document reports next is one part of `gesture`, as a picture's insert is:
    /// the app's action on it names the same gesture, so one undo takes both back.
    pub(super) fn set_gesture(&mut self, gesture: tilo_actions::ActionId) {
        self.gesture = Some(gesture);
    }

    pub(super) fn rebind(&mut self, rich: Bound<RichText>, markdown: Bound<String>) {
        self.field = match &self.field {
            Stored::Markdown(_) => Stored::Markdown(markdown),
            Stored::Rich(_) => Stored::Rich(rich),
        };
    }

    /// The recorded changes the document holds, each one's mark value, whether it removes the
    /// words it covers, and the words it covers: read from the field, so a view showing no markup
    /// still lists them. One change that covers words in several paragraphs reads as one entry,
    /// its places joined.
    pub(super) fn changes(&self) -> Vec<(String, bool, String)> {
        let Stored::Rich(value) = &self.field else {
            return Vec::new();
        };
        let rich = value.state.with(Clone::clone);
        let mut out: Vec<(String, bool, String)> = Vec::new();
        for block in &rich.blocks {
            for mark in &block.marks {
                let deleted = match mark.name.as_str() {
                    "ins" => false,
                    "del" => true,
                    _ => continue,
                };
                let tilo_ui_graph::rich::Attr::Text(id) = &mark.value else {
                    continue;
                };
                let words: String = block
                    .text
                    .chars()
                    .skip(mark.start)
                    .take(mark.end.saturating_sub(mark.start))
                    .collect();
                if let Some((_, _, covered)) = out.iter_mut().find(|(seen, _, _)| seen == id) {
                    if !words.is_empty() && !covered.contains(&words) {
                        if !covered.is_empty() {
                            covered.push_str(" … ");
                        }
                        covered.push_str(&words);
                    }
                } else {
                    out.push((id.clone(), deleted, words));
                }
            }
        }
        out
    }

    pub(super) fn presence_path(&self) -> &[PathSegment] {
        match &self.field {
            Stored::Markdown(value) => &value.path,
            Stored::Rich(value) => &value.path,
        }
    }

    /// Take the gesture the editor made, as the difference between the value it was shown and the
    /// value it made: the app host writes the difference into the field, so a change another
    /// member made meanwhile stays. Every gesture is one change of the resource, and one step of
    /// the person's to take back.
    fn take_edits(&mut self, editor: &mut BlockEditor) -> bool {
        let mut ops = editor.take_edit_ops();
        ops.extend(editor.take_pending_semantic_ops());
        // A run marked or a look set changes how the document reads without changing a
        // paragraph or a word of its snapshot: the view's own asks say so for themselves.
        let formatted = editor.take_formatted();
        if ops.is_empty() && !formatted {
            return false;
        }
        let now = match &self.shown {
            Held::Markdown(shown) => {
                let markdown = editor.to_markdown();
                if markdown == *shown {
                    return false;
                }
                Held::Markdown(markdown)
            }
            Held::Rich(shown) => {
                let blocks: Vec<BlockContent> =
                    editor.blocks().iter().map(Block::content).collect();
                let rich = rich_doc::rich_of_blocks(&blocks, shown);
                if rich == *shown {
                    return false;
                }
                Held::Rich(rich)
            }
        };
        match (&self.field, &now) {
            (Stored::Markdown(value), Held::Markdown(markdown)) => {
                value.state.set(markdown.clone());
                value.edited_in(Value::Text(markdown.clone()), self.gesture.take());
            }
            (Stored::Rich(value), Held::Rich(rich)) => {
                let Held::Rich(base) = &self.shown else {
                    return false;
                };
                let edits = tilo_ui_graph::rich::RichEdits {
                    base: base.clone(),
                    now: rich.clone(),
                    record: self.record,
                    accepted: self.markup == Markup::None,
                };
                value.state.set(rich.clone());
                value.edited_in(Value::RichEdits(edits), self.gesture.take());
            }
            _ => return false,
        }
        self.shown = project(now, self.markup);
        self.seen = self.field.revision();
        self.gesture = None;
        true
    }

    fn take_find_replace(&mut self, editor: &mut BlockEditor) -> bool {
        let Some(request) = editor.take_find_replace() else {
            return false;
        };
        let (matches, replacement) = match request {
            FindReplace::One(target, with) => {
                let block = editor
                    .blocks()
                    .iter()
                    .position(|held| held.content() == target.block);
                let Some(block) = block else {
                    return false;
                };
                (vec![(block, target.start_byte..target.end_byte)], with)
            }
            FindReplace::All(batch) => (batch.matches, batch.replacement),
        };
        let now = match &self.shown {
            Held::Markdown(markdown) => {
                let mut blocks = blocks_of(&Held::Markdown(markdown.clone()));
                if !replaced_blocks(&mut blocks, &matches, &replacement) {
                    return false;
                }
                let mut written = BlockEditor::new();
                written.set_blocks(blocks);
                Held::Markdown(written.to_markdown())
            }
            Held::Rich(rich) => {
                let mut blocks: Vec<BlockContent> = rich_doc::blocks_as_written(rich);
                if !replaced_paragraphs(&mut blocks, &matches, &replacement) {
                    return false;
                }
                Held::Rich(rich_doc::rich_of_blocks(&blocks, rich))
            }
        };
        match (&self.field, &now) {
            (Stored::Markdown(value), Held::Markdown(markdown)) => {
                value.state.set(markdown.clone());
                value.edited(Value::Text(markdown.clone()));
            }
            (Stored::Rich(value), Held::Rich(rich)) => {
                let Held::Rich(base) = &self.shown else {
                    return false;
                };
                let edits = tilo_ui_graph::rich::RichEdits {
                    base: base.clone(),
                    now: rich.clone(),
                    record: self.record,
                    accepted: self.markup == Markup::None,
                };
                value.state.set(rich.clone());
                value.edited(Value::RichEdits(edits));
            }
            _ => return false,
        }
        self.shown = project(now, self.markup);
        self.seen = self.field.revision();
        editor.set_blocks(blocks_of(&self.shown));
        true
    }

    /// Show a value the field got from elsewhere, as the person's own edits leave it: what
    /// another member, an agent or an action wrote reaches the document a person is typing in
    /// too, merged with the words already sent, so a note is drawn as the record stands.
    fn follow(&mut self, editor: &mut BlockEditor) -> bool {
        let revision = self.field.revision();
        if revision == self.seen {
            return false;
        }
        self.seen = revision;
        let held = project(self.field.of(), self.markup);
        if held == self.shown {
            return false;
        }
        held.show_references(editor);
        // The person writes here while the document changes under them: it is shown without
        // taking their keyboard, and their typing goes on where they were writing.
        let caret = editor.typing_caret();
        editor.set_blocks(blocks_of(&held));
        if let Some(caret) = caret {
            editor.restore_typing(caret);
        }
        self.shown = held;
        true
    }
}

impl Held {
    /// What the editor is shown of this value under `markup`: the value itself, or — with no
    /// markup shown — the reading that takes every recorded change as accepted.
    fn projected(self, markup: Markup) -> Self {
        match (self, markup) {
            (Self::Rich(rich), Markup::None) => Self::Rich(rich_doc::accepted(&rich)),
            (held, _) => held,
        }
    }

    /// What the editor reads beside the paragraphs: how each reference reads, and the look of
    /// each named style the document keeps.
    fn show_references(&self, editor: &mut BlockEditor) {
        if let Held::Rich(rich) = self {
            editor.show_references(rich);
            editor.set_named_styles(&rich.styles);
        }
    }
}

/// `held` as the editor is shown it under `markup`.
fn project(held: Held, markup: Markup) -> Held {
    held.projected(markup)
}

fn blocks_of(held: &Held) -> Vec<Block> {
    match held {
        Held::Markdown(markdown) => {
            std::mem::take(BlockEditor::from_markdown(markdown).blocks_mut())
        }
        Held::Rich(rich) => rich_doc::blocks_as_written(rich)
            .into_iter()
            .map(Block::from_content)
            .collect(),
    }
}

impl BlockEditor {
    pub(super) fn show_body(&mut self, body: &BodyBinding) {
        body.shown.show_references(self);
        self.set_blocks(blocks_of(&body.shown));
        if let Some(presence) = presence_of(body.presence_path()) {
            self.set_presence_key(presence);
        }
    }

    /// Take the props' binding in place: `false` when the empty hint names another field, so
    /// the instance is built again.
    pub(super) fn rebind_body(
        &mut self,
        rich: Bound<RichText>,
        markdown: Bound<String>,
        placeholder: &str,
        record: bool,
        markup: Markup,
    ) -> bool {
        let Some(mut body) = self.body.take() else {
            return false;
        };
        if placeholder != self.empty_hint() {
            self.body = Some(body);
            return false;
        }
        body.rebind(rich, markdown);
        if body.set_showing(record, markup) {
            // The person reads the document another way now: show it as that way reads it.
            self.set_markup(markup);
            self.show_body(&body);
            self.body = Some(body);
            return true;
        }
        if let Some(presence) = presence_of(body.presence_path()) {
            self.set_presence_key(presence);
        }
        self.body = Some(body);
        let _ = self.follow_body();
        true
    }

    pub(super) fn take_body_edits(&mut self) -> bool {
        let Some(mut body) = self.body.take() else {
            return false;
        };
        let replaced = body.take_find_replace(self);
        let edited = body.take_edits(self);
        self.body = Some(body);
        replaced || edited
    }

    /// Show the document the field got from elsewhere, without taking the keyboard from a person
    /// writing here: the block they write in and the words they were at stay.
    pub(super) fn follow_body(&mut self) -> bool {
        let Some(mut body) = self.body.take() else {
            return false;
        };
        let followed = body.follow(self);
        self.body = Some(body);
        followed
    }
}

/// Replace the bytes `matches` name of each block's text with `replacement`: every match must
/// hold the text the search found, and stand on character boundaries, or nothing changes.
fn replaced_blocks(
    blocks: &mut [Block],
    matches: &[(usize, std::ops::Range<usize>)],
    replacement: &str,
) -> bool {
    let mut texts: Vec<String> = blocks.iter().map(|block| block.text().to_owned()).collect();
    if !replaced(&mut texts, matches, replacement) {
        return false;
    }
    for (block, text) in blocks.iter_mut().zip(texts) {
        if block.text() != text {
            block.line.set_text(&text);
        }
    }
    true
}

fn replaced_paragraphs(
    blocks: &mut [BlockContent],
    matches: &[(usize, std::ops::Range<usize>)],
    replacement: &str,
) -> bool {
    let mut texts: Vec<String> = blocks.iter().map(|block| block.text.clone()).collect();
    if !replaced(&mut texts, matches, replacement) {
        return false;
    }
    for (block, text) in blocks.iter_mut().zip(texts) {
        block.text = text;
    }
    true
}

/// `texts` with the bytes `matches` name replaced by `replacement`, each block's latest first
/// so every range still stands where the search found it: whether they did, all of them
/// holding the one text the search matched.
fn replaced(
    texts: &mut [String],
    matches: &[(usize, std::ops::Range<usize>)],
    replacement: &str,
) -> bool {
    if matches.is_empty() {
        return false;
    }
    let mut ranged: std::collections::BTreeMap<usize, Vec<std::ops::Range<usize>>> =
        std::collections::BTreeMap::new();
    for (block, range) in matches {
        ranged.entry(*block).or_default().push(range.clone());
    }
    let mut matched: Option<String> = None;
    for (block, mut ranges) in ranged {
        let Some(text) = texts.get_mut(block) else {
            return false;
        };
        ranges.sort_by_key(|range| range.start);
        for range in ranges.iter().rev() {
            if range.start > range.end
                || range.end > text.len()
                || !text.is_char_boundary(range.start)
                || !text.is_char_boundary(range.end)
            {
                return false;
            }
            let Some(found) = text.get(range.clone()) else {
                return false;
            };
            if matched.as_ref().is_some_and(|seen| *seen != found) {
                return false;
            }
            matched = Some(found.to_owned());
            text.replace_range(range.clone(), replacement);
        }
    }
    matched.is_some()
}

/// Where the body's blocks are for presence under `path`, so a member's caret in the
/// same body shows here.
fn presence_of(path: &[PathSegment]) -> Option<PresenceKeyFn> {
    (!path.is_empty()).then(|| {
        let path = path.to_vec();
        Rc::new(move |block: &str| {
            let mut path = path.clone();
            path.push(PathSegment::Field(block.to_owned()));
            PresenceKey::Widget { path }
        }) as PresenceKeyFn
    })
}
