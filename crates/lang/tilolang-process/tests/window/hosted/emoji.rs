//! A control the toolkit draws asking for a file from a window: the emoji picker's Add tile
//! asks for a picture the way the app's own `file.choose` does, with the person's chooser the
//! session opened for the window's instance.

use super::Session;

/// The person's chooser answering an open with one picture, as a person choosing it does, and
/// counting what it was asked.
struct OnePicture {
    name: &'static str,
    png: Vec<u8>,
    asked: std::sync::Mutex<usize>,
}

impl OnePicture {
    fn asked(&self) -> usize {
        *self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A channel nothing answers: the picks this test's window never makes.
fn unanswered<T>() -> std::sync::mpsc::Receiver<T> {
    std::sync::mpsc::channel().1
}

impl tilo_dialogs::FilePicker for OnePicture {
    fn pick(&self, _: tilo_dialogs::portal::PickRequest) -> tilo_dialogs::portal::PortalChannel {
        unanswered()
    }

    fn pick_multiple(
        &self,
        _: tilo_dialogs::portal::PickRequest,
    ) -> tilo_dialogs::portal::MultiChannel {
        unanswered()
    }

    fn launch(
        &self,
        _: tilo_dialogs::portal::LaunchRequest,
    ) -> tilo_dialogs::portal::LaunchChannel {
        unanswered()
    }

    fn open_handle(
        &self,
        _: tilo_dialogs::portal::PickRequest,
    ) -> tilo_dialogs::portal::OpenFileChannel {
        *self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = sender.send(tilo_dialogs::portal::OpenFileOutcome::Opened(
            tilo_dialogs::portal::OpenedFile::from_bytes(
                self.png.clone(),
                self.name,
                std::path::PathBuf::from(self.name),
            ),
        ));
        receiver
    }
}

/// A pick the toolkit sends from a window's process (what the emoji picker's Add tile sends)
/// reaches the person's chooser the session opened for the instance, and answers with the
/// picture the person chose. Without it the toolkit's own refusal answered: the tile did nothing.
#[test]
fn a_toolkit_pick_asks_the_persons_chooser_the_session_opened() {
    let _settled = ui::motion::testing::settled();
    let picture = std::sync::Arc::new(OnePicture {
        name: "dot.png",
        png: b"\x89PNG\r\n\x1a\n".to_vec(),
        asked: std::sync::Mutex::new(0),
    });
    let chooser: std::sync::Arc<dyn tilo_dialogs::FilePicker> = picture.clone();
    Session::choosing_files_with(&chooser);
    let _session = Session::notes();

    let answer = tilo_dialogs::portal::PickRequest::open("Add an emoji", "Add")
        .send_open_handle()
        .recv()
        .expect("the chooser answers");
    assert_eq!(picture.asked(), 1, "the person's chooser is asked once");
    let tilo_dialogs::portal::OpenFileOutcome::Opened(opened) = answer else {
        panic!("the chosen picture is opened: {answer:?}");
    };
    assert_eq!(opened.display_name(), "dot.png");
}

/// The emoji picker a note's Add reaction opens stands over the note's discussion: a click on a
/// tile drawn over the comment field is the tile's, never the field's. The tile over the field
/// is the picker's own Add tile, which asks the person's chooser for the picture it adds.
#[test]
fn a_click_on_the_pickers_tile_over_the_comment_field_picks_the_tile() {
    let _settled = ui::motion::testing::settled();
    let picture = std::sync::Arc::new(OnePicture {
        name: "dot.png",
        png: b"\x89PNG\r\n\x1a\n".to_vec(),
        asked: std::sync::Mutex::new(0),
    });
    let chooser: std::sync::Arc<dyn tilo_dialogs::FilePicker> = picture.clone();
    Session::choosing_files_with(&chooser);
    let mut session = Session::notes();
    super::new_note(&mut session, "Party");
    session.window.press_named("Add reaction");
    session.settle();
    let rect = |session: &mut Session, name: &str| {
        session
            .window
            .node_named(name)
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("the window draws {name:?}"))
    };
    let field = rect(&mut session, "Add a comment");
    // The picker's Add tile, drawn over the comment field.
    let (name, bounds) = session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| node.role() == ui::accesskit::Role::Button)
        .filter_map(|(_, node)| Some((node.label()?.to_owned(), node.bounds()?)))
        .find(|(name, bounds)| {
            let (x, y) = (
                f64::midpoint(bounds.x0, bounds.x1),
                f64::midpoint(bounds.y0, bounds.y1),
            );
            name == "Add emoji" && x > field.x0 && x < field.x1 && y > field.y0 && y < field.y1
        })
        .expect("the picker's Add tile stands over the comment field");
    session.window.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    session.settle();
    assert_eq!(
        picture.asked(),
        1,
        "the click on {name:?} is the picker's tile, and never the comment field's"
    );
}
