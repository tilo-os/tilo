//! An action's form, as the window presents it (forms-and-diagrams.md §1). The app sends the form
//! of an action waiting for its arguments ([`wire::Form`]): its fields as a tree of the same nodes
//! views send, built and reconciled by the window's one reconciler, so a field keeps its widget,
//! focus and caret while the app answers each edit. The window adds the title, the submit button
//! (disabled while an argument does not read), Cancel and the presentation; only this window waits,
//! not the rest of the workspace. What the person does in a field reaches the app as an edit of
//! that field ([`ToApp::FormEdit`]); the app keeps it as their view state and answers with the form
//! as it reads now.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use tilo_render_protocol::patch::{self as wire, ToApp};
use tilo_ui_base::widget::Widget;
use ui::widget::ModalDialog;
use ui::widget::modal_dialog::DialogAction;

use crate::pane::Pane;
use crate::reconcile::{Reconciler, UiEvent};
use crate::{UiNode, Value};

/// The key prefix of a form's nodes, apart from the views' keys.
pub const KEY: &str = "form~";

const ERROR: &str = "form~~error";

#[derive(Default)]
pub struct Answers {
    submit: Cell<bool>,
    cancel: Cell<bool>,
    enter: Cell<bool>,
}

pub struct Shown {
    pub id: u64,
    tree: UiNode,
    /// Whether submit can be taken, as the app last said.
    ready: Rc<Cell<bool>>,
    /// The controls whose choice answers the form by itself, by key.
    completes: Vec<String>,
    /// A quick choice was made and the form does not read whole yet.
    picked: Cell<bool>,
    answers: Rc<Answers>,
    submit: String,
    /// Whether the footer offers the submit button: a form its quick choices answer shows Cancel
    /// alone until the person types or picks by hand.
    confirm: bool,
    /// The call submitting the form makes, as the app last said it ([`wire::Form::press`]).
    press: Option<String>,
    /// Each field's text as the app last said it, by key: what a field shows that holds no text
    /// of its own (a choice) is what the app drew there.
    fields: Vec<(String, String)>,
    /// The text the window last sent the app for each field it has typed into since its last
    /// read, by key: what the app's own answer to that edit carries once it has read it. The app
    /// sends each of its fields' text again with every answer, and an answer written before the
    /// person's newest letters would put an earlier text back under them: the window keeps
    /// showing what they typed until the app has read it.
    sent: BTreeMap<String, String>,
}

/// Give every field node of a question the change event a field reports its text through.
fn wire_field_changes(tree: &mut UiNode, fields: &[String]) {
    if tree.kind == crate::adapter::kind("TextInput")
        && fields.iter().any(|field| field == &tree.key)
    {
        tree.events.entry("begin".to_owned()).or_default();
    }
    for child in &mut tree.children {
        wire_field_changes(child, fields);
    }
}

/// The dialog the window mounts: the fields, in a pane the reconciler reaches again.
pub type Sheet = ModalDialog<Pane>;

impl Shown {
    pub fn build(form: &wire::Form, reconciler: &mut Reconciler) -> (Self, Sheet) {
        let tree = tree_of(form);
        let fields = reconciler.build(&tree);
        for (key, text) in &form.fields {
            reconciler.set_text(key, text);
            reconciler.set_flag(key, text == "true");
        }
        let ready = Rc::new(Cell::new(form.ready));
        let answers = Rc::new(Answers::default());
        let check = Rc::clone(&ready);
        let submit = Rc::clone(&answers);
        let cancel = Rc::clone(&answers);
        let enter = Rc::clone(&answers);
        let mut sheet = ModalDialog::new(form.title.clone(), Pane::new(fields))
            .with_test_id(format!("{KEY}sheet"))
            .with_destructive(form.destructive)
            .primary_action(form.submit.clone(), move || submit.submit.set(true))
            .secondary_action(crate::i18n::t("tilolang-form-cancel"), move || {
                cancel.cancel.set(true);
            })
            .primary_enabled_if(move |_| check.get())
            .on_disabled_enter(move || enter.enter.set(true))
            .with_foot_sheet()
            .open(true);
        let mut shown = Self {
            id: form.id,
            tree,
            ready,
            completes: form.answers.clone(),
            picked: Cell::new(false),
            answers,
            submit: form.submit.clone(),
            confirm: true,
            press: form.press.clone(),
            fields: form.fields.clone(),
            sent: BTreeMap::new(),
        };
        shown.show_confirm(&mut sheet, form.confirm);
        (shown, sheet)
    }

    /// A form a moment answers on one pick keeps the submit button for when the person types or
    /// picks a moment instead.
    fn show_confirm(&mut self, sheet: &mut Sheet, confirm: bool) {
        if self.confirm == confirm {
            return;
        }
        self.confirm = confirm;
        let action = confirm.then(|| {
            let submit = Rc::clone(&self.answers);
            DialogAction::new(self.submit.clone(), move || submit.submit.set(true))
        });
        sheet.set_primary_action(action);
    }

    pub fn update(&mut self, form: &wire::Form, sheet: &mut Sheet, reconciler: &mut Reconciler) {
        let tree = tree_of(form);
        let pane = sheet.content_mut();
        if let Some(replaced) = reconciler.update_in(pane.content_mut(), &self.tree, &tree) {
            pane.replace(replaced);
        }
        // A choice or the calendar set a control the person has not touched: the field shows what
        // the app read. A text the person is still typing keeps its own: the app's answer says
        // what it read, and one written before their newest letters is no later than the last
        // text the window sent it.
        for (key, text) in &form.fields {
            // The app has read the person's last edit once it answers with the text they typed.
            let caught_up = self.sent.get(key).is_none_or(|sent| sent == text);
            if caught_up {
                self.sent.remove(key);
                reconciler.set_text(key, text);
                reconciler.set_flag(key, text == "true");
            }
        }
        // Only the reply to the last edit may complete a buffered Enter.
        // A rejected value or a changed action requires a fresh press.
        if self.answers.enter.get() {
            if !form.confirm
                || form.destructive
                || self.submit != form.submit
                || form.error.is_some()
                || self
                    .sent
                    .keys()
                    .any(|key| !form.fields.iter().any(|(k, _)| k == key))
            {
                self.answers.enter.set(false);
            } else if self.sent.is_empty() {
                self.answers.enter.set(false);
                self.answers.submit.set(form.ready);
            }
        }
        sheet.invalidate_layout();
        self.tree = tree;
        self.ready.set(form.ready);
        self.completes.clone_from(&form.answers);
        self.press.clone_from(&form.press);
        self.fields.clone_from(&form.fields);
        if self.submit != form.submit {
            self.submit.clone_from(&form.submit);
            self.confirm = !form.confirm;
        }
        self.show_confirm(sheet, form.confirm);
    }

    /// What the person's submit of the form signs: the call it makes, and the text each of its
    /// fields shows the person now, by key. A field that holds no text of its own (a choice, a
    /// day the calendar picked) shows what the app last drew in it. `None` for a form whose
    /// submit makes no call a press is signed for.
    #[must_use]
    pub fn signed(
        &self,
        reconciler: &Reconciler,
    ) -> Option<(serde_json::Value, BTreeMap<String, String>)> {
        use tilo_actions::remote::press_arguments::{PressArguments, PressSlot};
        let press: PressArguments = serde_json::from_str(self.press.as_deref()?).ok()?;
        let mut texts = BTreeMap::new();
        for (_, slot) in &press.slots {
            let PressSlot::Field { key, ty } = slot else {
                continue;
            };
            let switch = matches!(ty, tilo_actions::field_type::FieldType::Bool);
            let shown = if switch {
                reconciler.shown_flag(key).map(|on| on.to_string())
            } else {
                reconciler.shown_text(key)
            };
            let drawn = || {
                self.fields
                    .iter()
                    .find(|(field, _)| field == key)
                    .map(|(_, text)| text.clone())
            };
            if let Some(text) = shown.or_else(drawn) {
                texts.insert(key.clone(), text);
            }
        }
        Some((serde_json::to_value(&press).ok()?, texts))
    }

    /// The first text field the form draws, by its key in the window's tree: the one an action
    /// waiting for its arguments takes the keyboard in.
    #[must_use]
    pub fn first_field(&self) -> Option<String> {
        fn first(node: &UiNode) -> Option<String> {
            if node.key.starts_with(KEY)
                && (node.kind == crate::adapter::kind("TextInput")
                    || node.kind == crate::adapter::kind("RichInput"))
            {
                return Some(node.key.clone());
            }
            node.children.iter().find_map(first)
        }
        first(&self.tree)
    }

    /// The text the app last said the field `key` holds, when the form draws it.
    #[must_use]
    pub fn field_text(&self, key: &str) -> Option<String> {
        self.fields
            .iter()
            .find(|(field, _)| field == key)
            .map(|(_, text)| text.clone())
    }

    /// The text the field `key` shows: what the window sent for it since the app last read it, or
    /// what the app last said it holds.
    #[must_use]
    pub fn shown_text(&self, key: &str) -> Option<String> {
        self.sent.get(key).cloned().or_else(|| self.field_text(key))
    }

    /// Whether the form draws the field `key`.
    #[must_use]
    pub fn has_field(&self, key: &str) -> bool {
        self.fields.iter().any(|(field, _)| field == key)
    }

    /// The window shows the field `key` holding `text` until the app reads it: an answer the app
    /// wrote before it read these letters does not put its own text back under them.
    pub fn note_typing(&mut self, key: &str, text: &str) {
        self.answers.enter.set(false);
        self.sent.insert(key.to_owned(), text.to_owned());
    }

    pub fn take_answer(&self) -> Option<ToApp> {
        if self.answers.cancel.take() {
            return Some(ToApp::FormCancel { form: self.id });
        }
        if self.sent.is_empty() {
            self.answers.enter.set(false);
        }
        // A quick choice that says everything the form asks is the answer as soon as the form reads
        // whole, with no second press.
        if self.picked.get() && self.ready.get() {
            self.picked.set(false);
            return Some(ToApp::FormSubmit { form: self.id });
        }
        // A submit pressed while the app has not read the field it typed yet waits for it to: the
        // form it answered reads whole a frame later, and the press is the person's, taken then.
        if self.answers.submit.get() && self.ready.get() {
            self.answers.submit.set(false);
            return Some(ToApp::FormSubmit { form: self.id });
        }

        None
    }

    #[must_use]
    pub fn edit(&mut self, event: &UiEvent) -> Option<ToApp> {
        let (field, text) = match event {
            UiEvent::Edit(key, text) => (key.clone(), text.clone()),
            UiEvent::Toggle(key, checked) => (key.clone(), checked.to_string()),
            UiEvent::Fire(key, event, _, _) => {
                (key.clone(), event.strip_prefix("pick.")?.to_owned())
            }
            _ => return None,
        };
        let answered = self.completes.contains(&field);
        let edit = ToApp::FormEdit {
            form: self.id,
            field: field.clone(),
            text: text.clone(),
        };
        if !field.starts_with(KEY) {
            return None;
        }
        if answered {
            self.picked.set(true);
        }
        self.answers.enter.set(false);
        self.sent.insert(field, text);
        Some(edit)
    }
}

/// A form a popover holds: at most two short fields, shown beside the control that ran its action
/// while that control is still on screen.
#[must_use]
pub fn fits_a_popover(form: &wire::Form) -> bool {
    form.short && form.fields.len() <= 2
}

#[must_use]
pub fn in_form(event: &UiEvent) -> bool {
    match event {
        UiEvent::Edit(key, _)
        | UiEvent::Toggle(key, _)
        | UiEvent::Fire(key, _, _, _)
        | UiEvent::Press(key) => key.starts_with(KEY),
        _ => false,
    }
}

/// The app's fields, with why the action refused the last submit under them.
fn tree_of(form: &wire::Form) -> UiNode {
    let mut tree = crate::reconcile::normalize(&form.tree);
    // A question's fields report what the person types as any field the view gave no value does:
    // its first change begins one, and every change after is the form's own, so the window's one
    // input path fills them.
    let fields: Vec<String> = form.fields.iter().map(|(key, _)| key.clone()).collect();
    wire_field_changes(&mut tree, &fields);
    if let Some(error) = &form.error {
        let mut props = BTreeMap::new();
        props.insert("value".to_owned(), Value::Text(error.clone()));
        props.insert("role".to_owned(), Value::Enum("caption".to_owned()));
        tree.children.push(UiNode {
            kind: crate::adapter::kind("Text"),
            key: ERROR.to_owned(),
            props,
            binding: None,
            events: BTreeMap::new(),
            anchor: None,
            children: Vec::new(),
        });
    }
    tree
}

pub fn sheet_of(widget: &mut dyn Widget) -> Option<&mut Sheet> {
    widget.as_any_mut()?.downcast_mut::<Sheet>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment_form(ready: bool) -> wire::Form {
        let mut props = BTreeMap::new();
        props.insert(
            "cases".to_owned(),
            Value::List(vec![Value::List(vec![
                Value::text("2026-11-08T17:00:00Z"),
                Value::text("Tomorrow morning"),
                Value::Opt(None),
            ])]),
        );
        wire::Form {
            id: 7,
            title: "Remind me…".to_owned(),
            submit: "Remind me".to_owned(),
            destructive: false,
            ready,
            error: None,
            from: None,
            fields: vec![(
                "form~when~quick".to_owned(),
                if ready { "2026-11-08T17:00:00Z" } else { "" }.to_owned(),
            )],
            short: false,
            answers: vec!["form~when~quick".to_owned()],
            confirm: false,
            press: None,
            tree: UiNode {
                kind: "form".to_owned(),
                key: KEY.to_owned(),
                props: BTreeMap::new(),
                binding: None,
                events: BTreeMap::new(),
                anchor: None,
                children: vec![UiNode {
                    kind: "choice".to_owned(),
                    key: "form~when~quick".to_owned(),
                    props,
                    binding: None,
                    events: BTreeMap::new(),
                    anchor: None,
                    children: Vec::new(),
                }],
            },
        }
    }

    /// Picking the quick choice of a form that asks one thing answers it: the window submits as
    /// soon as it reads whole, with no second press.
    #[test]
    fn a_picked_quick_choice_answers_the_form() {
        let mut reconciler = Reconciler::new(Rc::default());
        let (mut shown, mut sheet) = Shown::build(&moment_form(false), &mut reconciler);
        assert_eq!(
            shown.take_answer(),
            None,
            "nothing is answered before a pick"
        );

        let pick = UiEvent::Fire(
            "form~when~quick".to_owned(),
            "pick.2026-11-08T17:00:00Z".to_owned(),
            None,
            None,
        );
        assert_eq!(
            shown.edit(&pick),
            Some(ToApp::FormEdit {
                form: 7,
                field: "form~when~quick".to_owned(),
                text: "2026-11-08T17:00:00Z".to_owned(),
            }),
            "the pick is the field's answer"
        );
        assert_eq!(
            shown.take_answer(),
            None,
            "the form does not read whole yet: the app has not answered the edit"
        );

        shown.update(&moment_form(true), &mut sheet, &mut reconciler);
        assert_eq!(
            shown.take_answer(),
            Some(ToApp::FormSubmit { form: 7 }),
            "the pick submits once the form reads whole"
        );
        assert_eq!(shown.take_answer(), None, "a form answers once");
    }

    /// A form asking more than one thing is submitted by its button: a pick answers one field, not
    /// the whole form.
    #[test]
    fn a_pick_does_not_answer_a_form_asking_more_than_one_thing() {
        let mut asked = moment_form(false);
        asked.answers.clear();
        let mut reconciler = Reconciler::new(Rc::default());
        let (mut shown, mut sheet) = Shown::build(&asked, &mut reconciler);
        let pick = UiEvent::Fire(
            "form~when~quick".to_owned(),
            "pick.2026-11-08T17:00:00Z".to_owned(),
            None,
            None,
        );
        assert!(
            shown.edit(&pick).is_some(),
            "the pick still reaches the app"
        );
        let mut read = moment_form(true);
        read.answers.clear();
        shown.update(&read, &mut sheet, &mut reconciler);
        assert_eq!(
            shown.take_answer(),
            None,
            "a form with a field left to fill waits for its submit"
        );
    }

    /// A form asking one thing in a field the person types into.
    fn tags_form(text: &str) -> wire::Form {
        wire::Form {
            id: 9,
            title: "Edit tags…".to_owned(),
            submit: "Edit tags".to_owned(),
            destructive: false,
            ready: true,
            error: None,
            from: None,
            fields: vec![("form~tags".to_owned(), text.to_owned())],
            short: false,
            answers: Vec::new(),
            confirm: true,
            press: None,
            tree: UiNode {
                kind: "form".to_owned(),
                key: KEY.to_owned(),
                props: BTreeMap::new(),
                binding: None,
                events: BTreeMap::new(),
                anchor: None,
                children: vec![UiNode::empty("ui.TextInput", "form~tags")],
            },
        }
    }

    /// A person types a whole word faster than the app answers each letter: the app's answer to
    /// the earlier letters arrives after the word, and putting its text back would submit only
    /// what it had read. The field keeps what the person typed until the app has read it.
    #[test]
    fn an_apps_earlier_read_never_puts_back_the_text_the_person_is_typing() {
        let mut reconciler = Reconciler::new(Rc::default());
        let (mut shown, mut sheet) = Shown::build(&tags_form(""), &mut reconciler);
        shown
            .edit(&UiEvent::Edit(
                "form~tags".to_owned(),
                "k8s, deploy".to_owned(),
            ))
            .expect("the typing is the field's edit");
        // The field's own widget holds what the person typed, as every key lands in it.
        reconciler.set_text("form~tags", "k8s, deploy");
        // The app's answer to the first letter, written before it read the rest, arrives after.
        shown.update(&tags_form("k"), &mut sheet, &mut reconciler);
        assert_eq!(
            reconciler.shown_text("form~tags").as_deref(),
            Some("k8s, deploy"),
            "the field keeps every letter the person typed"
        );
        // What the app answers once it has read the whole word is that word.
        shown.update(&tags_form("k8s, deploy"), &mut sheet, &mut reconciler);
        assert_eq!(
            reconciler.shown_text("form~tags").as_deref(),
            Some("k8s, deploy")
        );
        // A choice the person has not touched shows what the app read.
        shown.update(
            &tags_form("changed by the app"),
            &mut sheet,
            &mut reconciler,
        );
        assert_eq!(
            reconciler.shown_text("form~tags").as_deref(),
            Some("changed by the app"),
            "an edit the app changed by itself is its own"
        );
    }

    fn footer_buttons(sheet: &Sheet) -> Vec<String> {
        let dialog = sheet
            .accessibility()
            .expect("the open sheet is in the tree");
        dialog
            .children
            .iter()
            .filter(|child| child.role == tilo_ui_base::a11y::Role::Button)
            .filter_map(|child| child.name.clone())
            .collect()
    }

    /// A form its moments answer on one pick offers Cancel alone until the person types a moment or
    /// picks a day.
    #[test]
    fn the_confirm_button_stands_only_on_the_way_in_by_hand() {
        let mut reconciler = Reconciler::new(Rc::default());
        let (mut shown, mut sheet) = Shown::build(&moment_form(false), &mut reconciler);
        assert_eq!(
            footer_buttons(&sheet),
            vec!["Cancel".to_owned()],
            "one pick answers the form: nothing is left to confirm"
        );

        let typed = wire::Form {
            confirm: true,
            ..moment_form(true)
        };
        shown.update(&typed, &mut sheet, &mut reconciler);
        assert_eq!(
            footer_buttons(&sheet),
            vec!["Remind me".to_owned(), "Cancel".to_owned()],
            "a moment typed or picked by hand is confirmed"
        );

        shown.update(&moment_form(true), &mut sheet, &mut reconciler);
        assert_eq!(
            footer_buttons(&sheet),
            vec!["Cancel".to_owned()],
            "clearing the entry takes the confirm button away"
        );
    }
}
