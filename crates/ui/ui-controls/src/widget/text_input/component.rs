//! [`TextInput`] as a described component.

use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{
    component::Bound, component::Described, component::Event, component::Person, component::Value,
};
use tilo_ui_base::{component::Component, icons::Icon};

use super::{MessageTone, TextInput};
use crate::widget::autocomplete::SuggestionProps;

/// A field to type text into, bound to the text it edits. Each edit is spliced into that text,
/// never written over it, so people typing in the same text at once all keep what they typed.
#[derive(Component)]
#[component(name = "TextInput", role = "TextInput", label = "placeholder")]
pub struct TextInputProps {
    /// The text it edits.
    #[component(bind(merge = "splice"))]
    pub value: Bound<String>,
    /// Text it shows when it binds nothing: read and copied, never edited (a live value, a
    /// result). A field given one is read-only, and shows it on one line; give `lines` for text
    /// that wraps.
    pub text: Option<String>,
    /// Whether it is read and copied but never edited, even when it binds a field: a value shown
    /// for reading.
    pub read_only: bool,
    /// What to type, shown while it is empty.
    pub placeholder: Option<String>,
    /// A hint beside a single-line placeholder when it fits. Hidden while typing.
    pub placeholder_icon: Option<Icon>,
    /// What a reader hears the field is, where its hint is not its name: a window's search says
    /// what it searches in the hint, and is `Search` to a reader, an agent and a walk.
    pub name: Option<String>,
    /// Area for this many lines: the field wraps and grows with what is typed.
    pub lines: Option<i64>,
    /// The title of the document the window is for, edited in place as its large title.
    pub title: bool,
    /// Whether it can be typed into now.
    pub enabled: bool,
    /// It is where the person types next (an entry a command just opened): it takes the
    /// keyboard as soon as it is in the window, once.
    pub autofocus: bool,
    /// Someone else changed the text and the person has not seen it yet: hovering the field says
    /// who. The app's runtime sets it, from what the field is bound to (task-legibility §3).
    pub changed_by: Option<Person>,
    /// What the text was before that change, said when the field is hovered.
    pub previous: Option<String>,
    /// The entry at the end of a list: what is typed makes an item when Enter or leaving the
    /// field commits it, and the field clears; nothing typed leaves nothing (Escape, or leaving
    /// it empty). Its own draft, not a record: the item exists once it is committed.
    pub entry: bool,
    /// The plain key that focuses this control while its window has the keyboard, as the app
    /// declared it (`key: "Ctrl+N"`): a window's primary action brings the person to the list's
    /// entry rather than making an empty item. Never drawn here.
    #[component(data)]
    pub key: Option<String>,
    /// Pressing the field's shortcut selects its text for copying or replacement. Repeating
    /// the shortcut while the field has focus selects it again. Enter still submits.
    #[component(data)]
    pub select_on_key: bool,
    /// Enter was pressed: what was typed is done (a list's entry), carried with it. With it,
    /// Enter ends the text rather than breaking its line; Shift+Enter still breaks a wrapping
    /// field's line.
    #[component(event(value = String))]
    pub submit: Event,
    /// What that action is called, as the person reads it ("New item", "Send"): the field's
    /// accessibility default action is labelled with it, as the on-screen keyboard's Return is.
    pub submit_label: Option<String>,
    /// The selection settled (a drag let go, a double click, a select all, shift and an arrow
    /// key): carries the run selected as `<start>:<end>`, byte offsets into the text, or nothing
    /// when the selection collapsed. A read-only field reports it so what reads it — a message
    /// answered on just the words someone chose — can act on the run; a field being typed in
    /// keeps its selection private.
    #[component(event(value = String))]
    pub select: Event,
    /// Escape let go of what was being typed: the field clears, and what it stands in goes
    /// (a caret on the canvas). Carries what the field held, so a field that held nothing can
    /// close what it stands in (a search, whose Escape clears it first and closes it next).
    #[component(event(value = String))]
    pub cancel: Event,
    /// The field's text went from empty to non-empty: the first change, carrying the text it
    /// holds now. An entry makes the item it names here, from the first keystroke.
    #[component(event(value = String))]
    pub begin: Event,
    /// The text changed as the person typed: carries what the field holds now. Told for every
    /// change the person makes (a key, a paste, a cut), never for what the field binds.
    #[component(event(value = String))]
    pub changed: Event,
    /// The field gained the keyboard. A location field can offer recent places before typing.
    #[component(event)]
    pub focus: Event,
    /// Results for exactly the text the field holds, already ranked by its view. Choosing a
    /// result runs its action without putting a command or an opaque value into the document.
    #[component(part(default))]
    pub suggestions: Vec<SuggestionProps>,
    /// The field lost the keyboard: an entry left empty is taken away by what listens.
    #[component(event)]
    pub blur: Event,
    /// What the letters typed into a secret field say of the keyboard's Caps Lock changed:
    /// carries whether it is on now, which a masked field cannot show by its letters.
    #[component(event(value = bool))]
    pub caps_lock: Event,
    /// What was typed was refused (a password that did not unlock): the field's edge says so, and
    /// it shakes once as it turns.
    pub invalid: bool,
    /// A sentence under the field: what is wrong with it, or a hint. It stands on the field's own
    /// text inset, and its line is kept, so showing or hiding it moves nothing. `""` keeps the
    /// line and says nothing.
    pub message: Option<String>,
    /// How the message reads: `neutral` (a hint) unless `error`.
    pub message_tone: Option<MessageTone>,
    /// A glyph before the message.
    pub message_icon: Option<Icon>,
    /// A caret on a surface rather than a field in a form: no well and no fill, only
    /// as wide as what it holds, growing as the words are typed. The canvas's caret.
    pub caret: bool,
    /// A secret: the field masks what it holds, never speaks or shows it in a screenshot,
    /// refuses Copy and Cut, and hands its value over only through the action it fires. For an
    /// API key or a password, where the app never reads the value back.
    pub secret: bool,
    /// Typed exactly as it is, in the monospace face: nothing checks its spelling or corrects
    /// it. For words that must stay as written (a recovery key's, a code).
    pub verbatim: bool,
    /// The loaded web address, for a location field. At rest an exact match shows the site
    /// centred. Editing, selecting and copying always use the complete bound text. An empty
    /// address asks for the URL keyboard on a new page.
    pub web_address: Option<String>,
    /// Leave room inside the field for a plain icon button layered at each end.
    pub inset_buttons: bool,
    /// The runs of the text that what checks it judges wrong, underlined as a misspelling is:
    /// the start and end of each run in turn, as byte offsets into the text (a word outside the
    /// list a recovery key's words come from). A run that does not fit the text marks nothing.
    pub mistakes: Vec<i64>,
}

impl Default for TextInputProps {
    fn default() -> Self {
        Self {
            value: Bound::default(),
            text: None,
            read_only: false,
            placeholder: None,
            placeholder_icon: None,
            name: None,
            lines: None,
            title: false,
            enabled: true,
            autofocus: false,
            changed_by: None,
            previous: None,
            entry: false,
            key: None,
            select_on_key: false,
            submit: Event::None,
            submit_label: None,
            select: Event::None,
            cancel: Event::None,
            begin: Event::None,
            changed: Event::None,
            focus: Event::None,
            suggestions: Vec::new(),
            blur: Event::None,
            caps_lock: Event::None,
            invalid: false,
            message: None,
            message_tone: None,
            message_icon: None,
            caret: false,
            secret: false,
            verbatim: false,
            web_address: None,
            inset_buttons: false,
            mistakes: Vec::new(),
        }
    }
}

/// The field of the item a bound value edits, as an action's text anchor names it: the field
/// by its declared id, in the item it belongs to ([`TextInput::set_edits`]).
pub(crate) fn written_at(value: &Bound<String>) -> Option<(String, String)> {
    let address = tilo_actions::ActionAddress::parse(value.identity.as_deref()?)?;
    let item = tilo_actions::logical_resource_id(&address.resource).into_owned();
    Some((address.action, item))
}

/// What underlines the runs `mistakes` names ([`TextInputProps::mistakes`]): those that fit the
/// text as it stands, on its character boundaries.
fn mistake_marker(mistakes: Vec<i64>) -> impl Fn(&str) -> Vec<std::ops::Range<usize>> + 'static {
    move |text: &str| {
        mistakes
            .chunks_exact(2)
            .filter_map(|run| {
                let start = usize::try_from(*run.first()?).ok()?;
                let end = usize::try_from(*run.get(1)?).ok()?;
                (start < end && text.get(start..end).is_some()).then_some(start..end)
            })
            .collect()
    }
}

/// What a field changed by someone else says on hover: who changed it, and what it held.
fn change_note(by: &Person, previous: Option<&str>) -> String {
    match previous {
        Some(before) => tilo_ui_base::i18n::widget_format(
            "change-field-before",
            &[
                ("who", by.name.clone().into()),
                ("before", before.to_owned().into()),
            ],
        ),
        None => {
            tilo_ui_base::i18n::widget_format("change-field", &[("who", by.name.clone().into())])
        }
    }
}

impl Described for TextInput {
    type Props = TextInputProps;

    fn from_props(key: &str, props: TextInputProps) -> Self {
        let TextInputProps {
            value,
            text,
            read_only,
            placeholder,
            placeholder_icon,
            name: named,
            lines,
            title,
            enabled,
            autofocus,
            changed_by,
            previous,
            entry,
            key: _,
            select_on_key: _,
            submit,
            submit_label,
            select,
            cancel,
            begin,
            changed,
            focus,
            suggestions,
            blur,
            caps_lock,
            invalid,
            message,
            message_tone,
            message_icon,
            caret,
            secret,
            verbatim,
            web_address,
            inset_buttons,
            mistakes,
        } = props;
        let read_only = read_only || text.is_some();
        let change = changed_by.map(|by| {
            let note = change_note(&by, previous.as_deref());
            (by, note)
        });
        let placeholder = placeholder.unwrap_or_default();
        // A name the field found for itself — the word of the field it edits, else the words it
        // shows to type — which a caption the view places beside it (`ui.Labelled`) names over.
        let name = match named {
            Some(name) => name,
            None if value.name.is_empty() => placeholder.clone(),
            None => value.name.clone(),
        };
        let edits = value.clone();
        let mut input = Self::from_state(&value.state)
            .with_id(key)
            .with_presence_path(value.path.clone())
            .on_change(move |text| edits.edited(Value::Text(text.to_owned())))
            .with_found_accessible_name(&name)
            .with_placeholder(&placeholder)
            .with_change(change)
            .disabled(!enabled)
            .with_read_only(read_only);
        input.placeholder_icon = placeholder_icon;
        input.set_edits(written_at(&value));
        if let Some(text) = text {
            input = input
                .with_plain_chrome()
                .with_text_role(TextRole::Body)
                .with_initial_value(&text);
        }
        if autofocus {
            input = input.wants_focus();
        }
        if let Some(lines) = lines {
            input = input
                .multiline(true)
                .with_min_lines(usize::try_from(lines.max(1)).unwrap_or(1));
        }
        if title {
            input = input.as_title();
        }
        if entry {
            input = input.with_entry(true);
        }
        if !submit.is_none() {
            input = input.on_submit(move |text| submit.fire(Some(Value::Text(text.to_owned()))));
        }
        if let Some(label) = submit_label {
            input.submit_name = Some(label);
        }
        input.set_begin_event(begin);
        input.set_changed_event(changed);
        input.focus_event = focus;
        input.set_blur_event(blur);
        input.set_caps_lock_event(caps_lock);
        // A field that comes up already refused says so without shaking: only a refusal the
        // person sees happen shakes it.
        input.invalid = invalid;
        input = input.with_selection_event(select);
        input.set_cancel_event(cancel);
        if caret {
            input.set_caret(true);
        }
        if secret {
            input = input.with_secret(true);
        }
        if verbatim {
            input = input
                .with_mono()
                .with_spellcheck(false)
                .with_autocorrect(false);
        }
        input.set_web_address(web_address, inset_buttons);
        input.set_suggestions(suggestions);
        if !mistakes.is_empty() {
            input = input.with_mistakes(mistake_marker(mistakes));
        }
        input.set_message(message, message_tone.unwrap_or_default(), message_icon);
        input
    }

    /// The text it edits, what it says and how it behaves change where the field stands: it
    /// keeps the keyboard, the caret and whatever is being composed into it.
    fn set_props(&mut self, props: TextInputProps) -> bool {
        let TextInputProps {
            value,
            text,
            read_only,
            placeholder,
            placeholder_icon,
            name: named,
            lines,
            title,
            enabled,
            autofocus,
            changed_by,
            previous,
            entry,
            key: _,
            select_on_key: _,
            submit,
            submit_label,
            select,
            cancel,
            begin,
            changed,
            focus,
            suggestions,
            blur,
            caps_lock,
            invalid,
            message,
            message_tone,
            message_icon,
            caret,
            secret,
            verbatim,
            web_address,
            inset_buttons,
            mistakes,
        } = props;
        let read_only = read_only || text.is_some();
        self.repaint = true;
        self.submit_name = submit_label;
        if !self.follows(&value.state) {
            self.follow(&value.state);
        }
        self.path.clone_from(&value.path);
        self.set_edits(written_at(&value));
        self.change = changed_by.map(|by| {
            let note = change_note(&by, previous.as_deref());
            (by, note)
        });
        let edits = value.clone();
        self.set_on_change(move |text| edits.edited(Value::Text(text.to_owned())));
        let placeholder = placeholder.unwrap_or_default();
        // A name the field found for itself — the word of the field it edits, else the words it
        // shows to type — which a caption the view places beside it (`ui.Labelled`) names over.
        let name = match named {
            Some(name) => name,
            None if value.name.is_empty() => placeholder.clone(),
            None => value.name.clone(),
        };
        self.set_found_accessible_name(name);
        self.set_placeholder(&placeholder);
        self.placeholder_icon = placeholder_icon;
        self.set_disabled(!enabled);
        if autofocus {
            self.focus_wanted = true;
        }
        self.title = title;
        self.set_multiline(title || lines.is_some());
        self.min_lines = lines.map_or(0, |lines| usize::try_from(lines.max(1)).unwrap_or(1));
        self.set_text_role(if title {
            TextRole::LargeTitle
        } else {
            TextRole::Body
        });
        self.set_plain_chrome(title || text.is_some() || caret);
        self.set_caret(caret);
        self.set_secret(secret);
        if verbatim != self.is_mono() {
            self.set_mono(verbatim);
            if !verbatim {
                self.set_kind(super::TextInputKind::default());
            }
            self.spellcheck = verbatim.then_some(false);
            self.spell_cache_key = None;
            self.set_autocorrect(verbatim.then_some(false));
        }
        self.set_web_address(web_address, inset_buttons);
        self.mistakes = (!mistakes.is_empty())
            .then(|| Box::new(mistake_marker(mistakes)) as super::MistakeMarker);
        self.set_read_only(read_only);
        if let Some(text) = text
            && self.value() != text
        {
            self.set_text(&text);
        }
        self.entry = entry;
        match submit {
            Event::None => self.set_on_submit(None),
            event => self.set_on_submit(Some(Box::new(move |text: &str| {
                event.fire(Some(Value::Text(text.to_owned())));
            }))),
        }
        self.enter_submits = self.enter_submits || title || entry;
        self.set_selection_event(select);
        self.set_cancel_event(cancel);
        self.set_begin_event(begin);
        self.set_changed_event(changed);
        self.focus_event = focus;
        self.set_blur_event(blur);
        self.set_suggestions(suggestions);
        self.set_caps_lock_event(caps_lock);
        tilo_ui_base::widget::Widget::set_invalid(self, invalid);
        self.set_message(message, message_tone.unwrap_or_default(), message_icon);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Dispatch;
    use tilo_ui_base::widget::Widget;
    use vello::kurbo::Rect;
    use winit::event::WindowEvent;

    /// A verbatim field is typed as written, in the monospace face with nothing checking or
    /// correcting it, and underlines exactly the runs it is told are wrong: one past its text
    /// marks nothing. Told plain again, it checks spelling as any field does.
    #[test]
    fn a_verbatim_field_marks_the_runs_it_is_told_and_corrects_nothing() {
        let mut field = TextInput::from_props(
            "words",
            TextInputProps {
                verbatim: true,
                mistakes: vec![8, 13, 40, 50],
                ..TextInputProps::default()
            },
        );
        assert!(field.is_mono());
        assert!(!field.spellcheck_enabled());
        let marked = field
            .mistakes
            .as_ref()
            .map(|marker| marker("abandon zzzzz"));
        assert_eq!(marked, Some(vec![std::ops::Range { start: 8, end: 13 }]));
        assert!(field.set_props(TextInputProps::default()));
        assert!(!field.is_mono());
        assert!(field.mistakes.is_none());
    }

    /// A field keeps the keyboard, the caret and what is being composed into it when its props
    /// change: only what it says and the text it edits change.
    #[test]
    fn a_field_takes_new_props_keeping_the_keyboard_the_caret_and_the_composition() {
        let mut field = TextInput::from_props("field", TextInputProps::default());
        field.apply_layout_external(Rect::new(0.0, 0.0, 300.0, 40.0));
        Widget::set_focus(&mut field, true);
        let composed = WindowEvent::Ime(winit::event::Ime::Preedit(
            "漢".into(),
            Some(("漢".len(), "漢".len())),
        ));
        assert!(
            Dispatch::new().send(&mut field, &composed).handled,
            "the field takes what is being composed"
        );
        assert!(field.is_composing(), "the field is composing");
        let caret = field.caret_position();

        let props = TextInputProps {
            placeholder: Some("Search".into()),
            ..TextInputProps::default()
        };
        assert!(
            field.set_props(props),
            "the field takes its props where it stands"
        );
        assert!(Widget::is_focused(&field), "the field kept the keyboard");
        assert_eq!(
            field.caret_position(),
            caret,
            "the caret stayed where the person put it"
        );
        assert!(
            field.is_composing(),
            "what was being composed is still in the field"
        );
    }

    /// A field the view builds again keeps telling every change: the listener its new props
    /// carry hears the words as they are typed, as the one it was made with did.
    #[test]
    fn a_field_given_new_props_still_tells_every_change() {
        use tilo_ui_base::{component::Event, component::Fired, component::Intent};
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut field = TextInput::from_props("search", TextInputProps::default());
        assert!(field.set_props(TextInputProps {
            changed: Event::View(Intent::new(&queue, "search", "changed")),
            ..TextInputProps::default()
        }));
        Widget::set_focus(&mut field, true);
        let mut doc = automerge::AutoCommit::new();
        Dispatch::new().doc(&mut doc).send(
            &mut field,
            &WindowEvent::Ime(winit::event::Ime::Commit("a".into())),
        );
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "the change is told: {fired:?}");
        assert_eq!(fired[0].event, "changed");
        assert_eq!(
            fired[0].value,
            Some(tilo_ui_base::component::Value::Text("a".to_owned()))
        );
    }

    /// A field built as a secret masks what it holds, marks it protected, and keeps the value
    /// out of the accessibility tree: a view gives its API-key field this prop.
    #[test]
    fn a_secret_field_is_masked_and_protected() {
        let mut field = TextInput::from_props(
            "key",
            TextInputProps {
                secret: true,
                ..TextInputProps::default()
            },
        );
        field.set_text("hunter2");
        assert_eq!(field.display_text(), "•••••••", "the value is masked");
        let node = Widget::accessibility(&field).expect("the field is described");
        assert_eq!(
            node.value, None,
            "the value never reaches assistive technology"
        );
        assert!(node.state.protected, "the field is marked protected");
    }

    /// The width a caret field is laid out at, given a wide room.
    fn caret_width(field: &mut TextInput) -> f64 {
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        tilo_ui_base::widget::layout::lay_out_detached(
            field,
            Rect::new(0.0, 0.0, 800.0, 100.0),
            &tilo_ui_base::Theme::dark(),
            &mut text,
        )
        .expect("the caret lays out");
        field.get_rect().width()
    }

    /// A caret on a surface is no field in a form: it draws no well or fill (its chrome is
    /// plain), it stands only as wide as its prompt while empty — far narrower than the row it is
    /// in — and it grows as the words are typed.
    #[test]
    fn a_caret_is_as_wide_as_its_words_with_no_well() {
        let props = TextInputProps {
            placeholder: Some("Find or ask".into()),
            caret: true,
            ..TextInputProps::default()
        };
        let mut field = TextInput::from_props("caret", props);
        assert!(field.is_plain(), "a caret draws no well and no fill");
        let empty = caret_width(&mut field);
        assert!(
            empty > 0.0 && empty < 200.0,
            "an empty caret is its prompt's width, not its row's: {empty}"
        );
        field.set_text("what is due on my task list this week and next");
        assert!(
            Widget::is_layout_dirty(&field),
            "words typed lay the caret out again"
        );
        let typed = caret_width(&mut field);
        assert!(
            typed > empty + 100.0,
            "the caret grows with the words: {typed} against {empty}"
        );
    }
}
