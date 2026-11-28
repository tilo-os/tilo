//! A context menu's send box: a sentence typed into the menu goes, about the selection the menu was
//! opened in, to the one the person sends it to.

use ::collaboration::PresencePayload;
use tilo_actions::SelectionPlace;
use tilo_ui_base::presence::PresenceKey;
use tilo_ui_base::presence::capability::PublishesPresence;

use tilo_ui_controls::{shared_selection::set_send_host_available, shared_selection::take_send_to};

/// A focused editor keyed to resource items, describing itself to assistive
/// technology as `text` with `selected` (bytes) selected.
struct Editor {
    text: &'static str,
    selected: (usize, usize),
    protected: bool,
}

impl tilo_ui_base::widget::Widget for Editor {
    tilo_ui_base::provides!(dyn PublishesPresence);
    tilo_ui_controls::testing::inert_widget_methods!(leaf_layout);
    fn name(&self) -> &'static str {
        "editor"
    }
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut node = tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::TextInput);
        node.value = Some(self.text.into());
        node.text_selection = Some(tilo_ui_base::a11y::AccessibleTextSelection {
            anchor: self.selected.1,
            focus: self.selected.0,
        });
        node.state.protected = self.protected;
        Some(node)
    }
}

impl PublishesPresence for Editor {
    fn presence_payload(&self) -> Option<(PresenceKey, PresencePayload)> {
        Some((
            PresenceKey::Resource {
                app: "so.tilo.example".into(),
                id: "para-3".into(),
                kind: "rich-text".into(),
            },
            PresencePayload::Selection {
                start: self.selected.0,
                end: self.selected.1,
            },
        ))
    }
}

fn right_press() -> winit::event::WindowEvent {
    tilo_ui_base::synthetic_input::mouse_input(
        winit::event::ElementState::Pressed,
        winit::event::MouseButton::Right,
    )
}

fn left_press() -> winit::event::WindowEvent {
    tilo_ui_base::synthetic_input::mouse_input(
        winit::event::ElementState::Pressed,
        winit::event::MouseButton::Left,
    )
}

fn type_into(menu: &mut dyn tilo_ui_base::widget::Widget, text: &str) {
    for ch in text.chars() {
        tilo_ui_controls::testing::dispatch(
            menu,
            &tilo_ui_base::synthetic_input::char_key(&ch.to_string()),
        );
    }
}

fn vec2_point() -> vello::kurbo::Point {
    vello::kurbo::Point::new(1.0, 1.0)
}

#[test]
fn a_sentence_typed_into_a_context_menu_sends_about_the_selection_it_was_opened_in() {
    let editor = || Editor {
        text: "late results",
        selected: (0, 4),
        protected: false,
    };
    let _ = take_send_to();
    let mut area = crate::widget::ContextMenuArea::new(Box::new(editor()), |_| {
        vec![crate::widget::MenuEntry::bound(
            "Copy",
            tilo_ui_controls::testing::bound_press("test:menu", "copy"),
        )]
    });
    set_send_host_available(false);
    tilo_ui_controls::widget::context_menu::note_input(&right_press());
    assert!(area.open_at(vec2_point(), false));
    assert_eq!(
        area.menu().items().len(),
        1,
        "no shell to send from: no row to send with"
    );
    assert!(
        !area.menu().takes_typing(),
        "one row and nothing to send from: nothing typing could do"
    );
    set_send_host_available(true);
    tilo_ui_controls::widget::context_menu::note_input(&left_press());
    assert!(area.open_at(vec2_point(), false));
    assert!(
        !area.menu().takes_typing(),
        "a menu a button opened is no context menu"
    );
    tilo_ui_controls::widget::context_menu::note_input(&right_press());
    assert!(area.open_at(vec2_point(), false));
    assert_eq!(
        area.menu().shown_rows(),
        &[0, 1, 2],
        "nothing typed: the menu's own rows, a rule, and Send to…"
    );
    type_into(&mut area, "make this a heading");
    assert_eq!(
        area.menu().shown_rows(),
        &[2],
        "no entry answers it: only sending it"
    );
    tilo_ui_controls::testing::dispatch(
        &mut area,
        &tilo_ui_base::synthetic_input::named_key(winit::keyboard::NamedKey::Enter),
    );
    let box_ = area.menu().send_to();
    assert!(box_.is_open(), "the box carries the sentence");
    assert_eq!(box_.text(), "make this a heading");
    let about = box_.subjects().first().expect("the selection");
    assert_eq!(about.anchor.excerpt.as_deref(), Some("late"));
    assert_eq!(
        about.anchor.place,
        Some(SelectionPlace::range("para-3", 0, 4))
    );
    set_send_host_available(false);
}
