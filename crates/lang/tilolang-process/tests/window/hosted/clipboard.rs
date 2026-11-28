//! What a window's fields copy and paste: the connection the session opened for the instance,
//! which the window process draws with, so a copy in the app or in its window is the person's
//! copy and a paste is what they copied anywhere else.

use std::sync::{Arc, Mutex};

use tilo_clipboard::service::{ClipboardSide, Connected, Target};

use super::{Session, choose, entry};

/// The person's clipboard as the session serves it: what the windows a test opens from here on
/// copy to and paste from, held on the session's end of the connection.
#[derive(Default)]
struct Person {
    held: Mutex<Vec<(String, Vec<u8>)>>,
}

impl Person {
    /// The person's clipboard, served on a thread of its own, and handed to the windows opened
    /// from here on as the session hands its own: one connection, the one service.
    fn served() -> Arc<Self> {
        let person = Arc::new(Self::default());
        let (app, session) = tilo_socket::pair().expect("a socket pair");
        let side = Arc::clone(&person);
        std::thread::Builder::new()
            .name("person-clipboard".to_owned())
            .spawn(move || tilo_clipboard::service::serve(session, &*side))
            .expect("the clipboard is served");
        let connected = Connected::connect(app).expect("the connection is usable");
        Session::keeping_a_clipboard(&Arc::new(connected));
        person
    }

    /// What the person copied last, as text: what their other devices and apps see.
    fn copied(&self) -> Option<String> {
        let held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_, bytes) = held.iter().find(|(mime, _)| mime == "text/plain")?;
        let copied = String::from_utf8(bytes.clone()).ok();
        drop(held);
        copied
    }

    /// The person copies `text` somewhere else: another app, another device.
    fn holds(&self, text: &str) {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *held = vec![("text/plain".to_owned(), text.as_bytes().to_vec())];
    }
}

impl ClipboardSide for Person {
    fn copy(&self, _target: Target, _secret: bool, formats: &[(String, Vec<u8>)]) -> bool {
        if formats.is_empty() {
            return false;
        }
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *held = formats.to_vec();
        true
    }

    fn paste(&self, _target: Target, types: &[&str]) -> Vec<(String, Vec<u8>)> {
        let held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        types
            .iter()
            .filter_map(|wanted| held.iter().find(|(mime, _)| mime == wanted).cloned())
            .collect()
    }
}

/// A person copies a draft out of a window's field and pastes what they copied elsewhere into
/// it: the field's keys reach the clipboard the session opened for the instance, in both
/// directions, and what they paste is what the window takes as the task's title.
#[test]
fn a_copy_in_a_windows_field_is_the_persons_copy_and_pastes_back() {
    use ui::winit::keyboard::NamedKey;
    let _settled = ui::motion::testing::settled();
    let person = Person::served();
    let mut session = Session::tasks();
    choose(&mut session, "New task");
    session.window.type_text("Water the plants");
    session.settle();
    session.window.chord(&["ctrl"], "a");
    session.window.chord(&["ctrl"], "c");
    assert_eq!(
        person.copied().as_deref(),
        Some("Water the plants"),
        "what the person copies in the field is their copy"
    );
    // What they copied somewhere else is what the window pastes.
    person.holds("Potted fern");
    session.window.chord(&["ctrl"], "a");
    session.window.chord(&["ctrl"], "v");
    session.settle();
    assert_eq!(
        entry(&mut session),
        "Potted fern",
        "the person's copy lands in the field"
    );
    session.window.press_key(NamedKey::Enter);
    session.settle();
    assert_eq!(
        session.titles(),
        ["Potted fern"],
        "and Enter makes it the task"
    );
}
