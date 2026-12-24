//! [`RichInput`] — a field to type rich text into, bound to a `RichText` value: a chat's
//! composer (`rich_input(bind: draft)`).

mod composer;
pub use composer::ComposerRow;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tilo_ui_graph::rich::{Attr, Block, Embed, InlineView, RichText};
use winit::event::WindowEvent;

use crate::rich_text_line::RichTextLine;
use tilo_ui_base::permissions::MemberId;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{
    component::Bound, component::Component, component::Described, component::Event,
    component::Person, component::Value,
};
use tilo_ui_base::{widget::Decorator, widget::EventCtx, widget::Widget};
use tilo_ui_controls::{widget::completion::CompletionSource, widget::completion::Tier};
use tilo_ui_controls::{widget::mention_picker, widget::mention_picker::MentionCandidate};
use ui::widget::marks::{Mark, MarkSpan};

/// A field that types rich text, bound to what it edits: a reference a completion picks is
/// written as a reference, which each reader renders as an inline view of what it names.
#[derive(Component)]
#[component(name = "RichInput", role = "TextInput", label = "placeholder")]
pub struct RichInputProps {
    /// The rich text it edits.
    #[component(bind(merge = "rich"))]
    pub value: Bound<RichText>,
    /// What to type, shown while it is empty.
    pub placeholder: Option<String>,
    /// Editor command and sequence, e.g. "bold:3" or "focus-end:4" to continue typing at the end.
    pub format: Option<String>,
    /// Whether it can be typed into now.
    pub enabled: bool,
    /// The people of the conversation it writes into, newest first, offered first in its `@`
    /// drawer; the view gives them from what the conversation has, and the drawer reads nothing
    /// else.
    pub speakers: Vec<Person>,
    /// Who can read what it writes into: whom its `@` drawer offers; with no one, it offers the
    /// workspace's roster.
    pub people: Vec<Person>,
    /// Enter was pressed: what was written is done (a message is sent); with it, Enter sends
    /// and Shift+Enter breaks the line.
    #[component(event)]
    pub submit: Event,
    /// Request the keyboard once when the editor appears.
    pub autofocus: bool,
    /// Escape dismisses the draft after any completion drawer closes.
    #[component(event(value = String))]
    pub cancel: Event,
}

impl Default for RichInputProps {
    fn default() -> Self {
        Self {
            value: Bound::default(),
            placeholder: None,
            format: None,
            enabled: true,
            speakers: Vec::new(),
            people: Vec::new(),
            submit: Event::None,
            autofocus: false,
            cancel: Event::None,
        }
    }
}

/// The references picks wrote, waiting to be marked: each one's byte range and what it names.
type Picked = Rc<RefCell<Vec<(std::ops::Range<usize>, String)>>>;

pub struct RichInput {
    line: RichTextLine,
    value: Bound<RichText>,
    shown: RichText,
    asked_format: Option<String>,
    /// How each reference written here reads, by the `mention` mark's value.
    views: Rc<RefCell<HashMap<String, InlineView>>>,
    picked: Picked,
    /// The key its node has in the composed tree: what the host finds the field by, gives it
    /// the keyboard with, and sends its edits for.
    key: String,
    name: String,
    seen: u64,
    /// Whom its `@` drawer offers, as the system gave them.
    people: DrawerPeople,
    /// The sources the system gave for its triggers ([`Self::set_sources`]).
    sources: Vec<CompletionSource>,
    /// The `@` source built from [`Self::people`], unless a source given for `@` takes its
    /// place.
    people_source: Option<CompletionSource>,
}

/// The people of a rich input's `@` drawer: who spoke last, then who can read it, and what the
/// workspace said each of them is when the drawer was last given them.
#[derive(Default)]
struct DrawerPeople {
    speakers: Vec<Person>,
    members: Vec<Person>,
    /// Who each is and their colour, in order, as the source was built with; `None` until built.
    built: Option<Vec<(MemberId, tilo_ui_base::tokens::PresenceHue)>>,
}

impl DrawerPeople {
    fn is_empty(&self) -> bool {
        self.speakers.is_empty() && self.members.is_empty()
    }

    fn given(&mut self, speakers: Vec<Person>, members: Vec<Person>) {
        if speakers != self.speakers || members != self.members {
            self.speakers = speakers;
            self.members = members;
            self.built = None;
        }
    }

    /// The `@` source, when it changed since it was last built: those who spoke last (up to
    /// five), then the members who did not, each as the workspace says they are.
    fn source(&mut self, presence: &PresenceCtx) -> Option<CompletionSource> {
        if self.speakers.is_empty() && self.members.is_empty() {
            return None;
        }
        let said = |person: &Person| {
            let user = person.identity.member_id()?.clone();
            let hue = presence.hue_for(&user);
            Some((user, hue))
        };
        let now: Vec<_> = self
            .speakers
            .iter()
            .chain(&self.members)
            .filter_map(said)
            .collect();
        if self.built.as_ref() == Some(&now) {
            return None;
        }
        let candidate = |person: &Person| {
            let (id, hue) = said(person)?;
            Some(mention_picker::candidate(&MentionCandidate {
                is_self: presence.is_own_identity(&id),
                id,
                name: person.name.clone(),
                hue,
            }))
        };
        let first: Vec<&Person> = self.speakers.iter().take(SPEAKERS).collect();
        let speakers = first
            .iter()
            .filter_map(|person| candidate(person))
            .collect();
        let members = self
            .members
            .iter()
            .filter(|person| !first.iter().any(|said| said.identity == person.identity))
            .filter_map(candidate)
            .collect();
        self.built = Some(now);
        Some(CompletionSource::new(
            '@',
            vec![
                Tier::new(speakers)
                    .with_header(tilo_ui_base::i18n::widget_text(
                        "completion-in-conversation",
                    ))
                    .with_limit(SPEAKERS),
                Tier::new(members)
                    .with_header(tilo_ui_base::i18n::widget_text("completion-members")),
            ],
        ))
    }
}

const SPEAKERS: usize = 5;

impl RichInput {
    #[must_use]
    pub fn new(key: &str, value: Bound<RichText>, placeholder: &str, name: &str) -> Self {
        let mut line = RichTextLine::new();
        line.set_wrap(true);
        line.set_composer(true);
        let inner = line.inner_mut();
        inner.set_plain_chrome(false);
        inner.set_placeholder(placeholder);
        inner.set_completion(tilo_ui_controls::widget::TextCompletion::ALL);
        let mut input = Self {
            line,
            value,
            shown: RichText::default(),
            asked_format: None,
            views: Rc::new(RefCell::new(HashMap::new())),
            picked: Rc::new(RefCell::new(Vec::new())),
            key: key.to_owned(),
            name: name.to_owned(),
            seen: 0,
            people: DrawerPeople::default(),
            sources: Vec::new(),
            people_source: None,
        };
        let picked = Rc::clone(&input.picked);
        input
            .line
            .inner_mut()
            .set_on_reference_inserted(move |_, range, reference| {
                picked.borrow_mut().push((range, reference.to_owned()));
            });
        let given = input.value.state.with(Clone::clone);
        input.show(&given);
        input
    }

    /// Complete from `sources` too, one per trigger, as the system gives them: each
    /// candidate's view is what its reference reads as here once picked.
    pub fn set_sources(&mut self, sources: Vec<CompletionSource>) {
        self.sources = sources;
        self.offer();
    }

    /// The sources it completes from: those given, then the people of its `@` drawer where
    /// no source given is for `@`.
    fn offered(&self) -> Vec<CompletionSource> {
        let mut sources = self.sources.clone();
        if let Some(people) = &self.people_source
            && !sources.iter().any(|source| source.trigger == '@')
        {
            sources.push(people.clone());
        }
        sources
    }

    /// Give the field the sources it completes from: those given, and the people of its `@`
    /// drawer where no source given is for `@`.
    fn offer(&mut self) {
        let sources = self.offered();
        for candidate in sources
            .iter()
            .flat_map(|source| &source.tiers)
            .flat_map(|tier| &tier.candidates)
        {
            if let Some(reference) = &candidate.reference {
                let member = candidate
                    .person
                    .as_ref()
                    .and_then(|person| person.identity.member_id());
                let view = match member {
                    Some(member) => InlineView::Person {
                        identity: member.clone(),
                        name: candidate.name.clone(),
                    },
                    None => InlineView::Resource {
                        title: candidate.name.clone(),
                        icon: None,
                        detail: None,
                    },
                };
                self.views.borrow_mut().insert(reference.clone(), view);
            }
        }
        self.line.inner_mut().set_completion_sources(sources);
    }

    /// Show a value the host set from elsewhere (the draft cleared after sending), when it
    /// differs from what the field holds. Returns whether it showed one.
    fn follow(&mut self) -> bool {
        let revision = self.value.state.revision();
        if revision == self.seen {
            return false;
        }
        self.seen = revision;
        let given = self.value.state.with(Clone::clone);
        if given == self.shown {
            return false;
        }
        self.show(&given);
        true
    }

    /// Show `rich` in the field: its paragraphs as lines, each reference marked.
    fn show(&mut self, rich: &RichText) {
        let (text, marks) = line_of(rich);
        for embed in &rich.embeds {
            self.views
                .borrow_mut()
                .insert(embed.reference.clone(), embed.view.clone());
        }
        self.line.follow_text(&text);
        self.line.set_marks(marks);
        self.shown = rich.clone();
    }

    #[must_use]
    pub fn rich(&self) -> RichText {
        rich_of(self.line.value(), self.line.marks(), &self.views.borrow())
    }

    /// Mark what picks wrote, and report the value when it changed. A person picked from the
    /// workspace's roster reads as their name.
    fn settle(&mut self) {
        // An incoming value can contain more than this field displays. A
        // pointer move or selection must never publish that projection as an edit.
        if self.line.take_dirty().is_none() && self.picked.borrow().is_empty() {
            return;
        }
        let picked: Vec<_> = self.picked.borrow_mut().drain(..).collect();
        for (range, reference) in picked {
            let Some(mark) = Mark::of_reference(&reference) else {
                continue;
            };
            if let Mark::Mention(member) = &mark
                && !self.views.borrow().contains_key(&reference)
            {
                let name = self
                    .line
                    .value()
                    .get(range.clone())
                    .unwrap_or_default()
                    .trim_start_matches('@')
                    .to_owned();
                self.views.borrow_mut().insert(
                    reference.clone(),
                    InlineView::Person {
                        identity: member.clone(),
                        name,
                    },
                );
            }
            self.line.add_mark(MarkSpan::new(range, mark));
        }
        let rich = self.rich();
        if rich != self.shown {
            self.shown = rich.clone();
            self.value.state.set(rich.clone());
            self.seen = self.value.state.revision();
            self.value.edited(Value::Rich(rich));
        }
    }
}

/// `rich` as one field's text, its paragraphs a line each, and its references as marks over
/// their runs (marks count characters; the field counts bytes).
fn line_of(rich: &RichText) -> (String, Vec<MarkSpan>) {
    let mut text = String::new();
    let mut marks = Vec::new();
    for (index, block) in rich.blocks.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        let base = text.len();
        for mark in &block.marks {
            let start = base + crate::rich_doc::byte_of_char(&block.text, mark.start);
            let end = base + crate::rich_doc::byte_of_char(&block.text, mark.end);
            if start < end
                && let Some(mark) = crate::rich_doc::editor_mark(
                    &mark.name,
                    &crate::rich_doc::mark_value(&mark.value),
                )
            {
                marks.push(MarkSpan::new(start..end, mark));
            }
        }
        text.push_str(&block.text);
    }
    (text, marks)
}

/// The rich text of a field holding `text` with `marks`: one paragraph per line, each mention
/// a `mention` mark, and how each reads.
fn rich_of(text: &str, marks: &[MarkSpan], views: &HashMap<String, InlineView>) -> RichText {
    if text.is_empty() {
        return RichText::default();
    }
    let mut blocks = Vec::new();
    let mut embeds: Vec<Embed> = Vec::new();
    let mut at = 0usize;
    for line in text.split('\n') {
        let end = at + line.len();
        let chars = |byte: usize| {
            line.get(..byte.saturating_sub(at).min(line.len()))
                .map_or(0, |head| head.chars().count())
        };
        let mut block = Block {
            kind: "paragraph".to_owned(),
            text: line.to_owned(),
            ..Block::default()
        };
        for span in marks {
            if span.range.start >= end || span.range.end <= at || at == end || span.range.is_empty()
            {
                continue;
            }
            let Some(reference) = span.mark.reference() else {
                if let Some((name, value)) = crate::rich_doc::stored_mark(&span.mark) {
                    block.marks.push(tilo_ui_graph::rich::Mark {
                        start: chars(span.range.start),
                        end: chars(span.range.end),
                        name: name.to_owned(),
                        value: crate::rich_doc::mark_attr(&value),
                    });
                }
                continue;
            };
            if span.range.start < at || span.range.end > end || span.range.is_empty() {
                continue;
            }
            block.marks.push(tilo_ui_graph::rich::Mark {
                start: chars(span.range.start),
                end: chars(span.range.end),
                name: "mention".to_owned(),
                value: Attr::Text(reference.clone()),
            });
            if !embeds.iter().any(|embed| embed.reference == reference)
                && let Some(view) = views.get(&reference)
            {
                embeds.push(Embed {
                    reference: reference.clone(),
                    view: view.clone(),
                    preview: None,
                });
            }
        }
        blocks.push(block);
        at = end + 1;
    }
    RichText {
        blocks,
        embeds,
        styles: Default::default(),
    }
}

impl RichInput {
    /// Fire `submit` on a submitting Enter, or, with none, let Enter break the line.
    fn submit_with(&mut self, submit: Event) {
        let callback: Option<Box<dyn FnMut(&str)>> = if submit.is_none() {
            None
        } else {
            Some(Box::new(move |_: &str| submit.fire(None)))
        };
        let field = self.line.inner_mut();
        field.set_submit_name(callback.as_ref().map(|_| "send-to-send".to_owned()));
        field.set_on_submit(callback);
    }
}

impl Described for RichInput {
    type Props = RichInputProps;

    fn from_props(key: &str, props: RichInputProps) -> Self {
        let RichInputProps {
            value,
            placeholder,
            format,
            enabled,
            speakers,
            people,
            submit,
            autofocus,
            cancel,
        } = props;
        let placeholder = placeholder.unwrap_or_default();
        let name = if value.name.is_empty() {
            placeholder.clone()
        } else {
            value.name.clone()
        };
        let mut input = Self::new(key, value, &placeholder, &name);
        input.asked_format = format;
        input.people.given(speakers, people);
        input.seen = input.value.state.revision();
        input.line.inner_mut().set_disabled(!enabled);
        input.line.inner_mut().set_accessible_name(&name);
        input.submit_with(submit);
        input.line.inner_mut().set_cancel_event(cancel);
        if autofocus && enabled {
            input.line.inner_mut().request_focus();
        }
        input
    }

    /// Placeholder, enabled and a value set from elsewhere change in place, so the field keeps
    /// its caret and its open drawer.
    fn set_props(&mut self, props: RichInputProps) -> bool {
        let RichInputProps {
            value,
            placeholder,
            format,
            enabled,
            speakers,
            people,
            submit,
            autofocus: _,
            cancel,
        } = props;
        let placeholder = placeholder.unwrap_or_default();
        let name = if value.name.is_empty() {
            placeholder.clone()
        } else {
            value.name.clone()
        };
        if name != self.name {
            return false;
        }
        self.people.given(speakers, people);
        self.value = value;
        self.seen = u64::MAX;
        self.follow();
        self.line.inner_mut().set_placeholder(&placeholder);
        self.line.inner_mut().set_disabled(!enabled);
        self.submit_with(submit);
        self.line.inner_mut().set_cancel_event(cancel);
        if self.asked_format != format {
            self.asked_format = format;
            if enabled && let Some(command) = self.asked_format.as_deref() {
                match command.split(':').next() {
                    Some("focus-end") => {
                        let end = self.line.value().len();
                        self.line.inner_mut().set_cursor_pos(end);
                        self.line.inner_mut().request_focus();
                        return true;
                    }
                    Some("bold") => self.line.toggle_mark(Mark::Bold),
                    Some("italic") => self.line.toggle_mark(Mark::Italic),
                    Some("code") => self.line.toggle_mark(Mark::Code),
                    Some("fence") => self.line.surround("```\n", "\n```"),
                    Some("quote") => self.line.surround("> ", ""),
                    _ => return true,
                }
                self.settle();
            }
        }
        true
    }
}

impl Decorator for RichInput {
    type Inner = RichTextLine;

    fn inner(&self) -> &RichTextLine {
        &self.line
    }

    fn inner_mut(&mut self) -> &mut RichTextLine {
        &mut self.line
    }

    fn name(&self) -> &'static str {
        "RichInput"
    }

    /// The key its node has in the composed tree: what the host finds the field by, gives it
    /// the keyboard with, and sends its edits for.
    fn test_id(&self) -> Option<&str> {
        Some(self.key.as_str())
    }

    // The inner text input handles the request, but the composition host
    // addresses the rich field by its own key.
    fn wants_focus(&self) -> Option<String> {
        Widget::wants_focus(self.line.inner()).map(|_| self.key.clone())
    }

    fn take_focus_request(&mut self) -> Option<String> {
        self.line
            .inner_mut()
            .take_focus_request()
            .map(|_| self.key.clone())
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.follow();
        self.line.sync(state, path);
        // A pending paste can finish during sync, with no further input.
        self.settle();
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        if target != tilo_ui_base::accesskit_bridge::SUBMIT_TARGET {
            return self
                .line
                .perform_semantic_action(target, action, state, path);
        }
        self.follow();
        self.settle();
        self.line
            .inner_mut()
            .perform_semantic_action(target, action, state, path)
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.follow();
        let handled = Widget::perform_action(&mut self.line, action, key_path, state, path);
        self.settle();
        handled
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        self.follow();
        self.line.build_layout(taffy, theme, node_map)
    }

    fn is_layout_dirty(&self) -> bool {
        self.value.state.revision() != self.seen || self.line.is_layout_dirty()
    }

    fn needs_redraw(&self) -> bool {
        self.value.state.revision() != self.seen || self.line.needs_redraw()
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        self.follow();
        self.line.handle_event(event, ctx);
        self.settle();
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.people.is_empty() && self.people_source.is_some() {
            self.people_source = None;
            self.offer();
        } else if let Some(source) = env
            .presence
            .and_then(|presence| self.people.source(presence))
        {
            self.people_source = Some(source);
            self.offer();
        }
        self.line.draw_child(scene, transform, text, theme, &env);
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.line
            .inner_mut()
            .draw_overlay(&mut tilo_ui_base::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn needs_animation_frame(&self) -> bool {
        self.line.needs_animation_frame() || self.line.inner().needs_animation_frame()
    }
}

#[cfg(test)]
#[path = "rich_input_tests.rs"]
mod tests;
