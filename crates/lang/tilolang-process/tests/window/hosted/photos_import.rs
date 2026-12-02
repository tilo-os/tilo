//! The Photos app's import: every picture the person chooses becomes a photo, as a person
//! choosing a few in the system's chooser expects.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tilo_dialogs::portal::{
    LaunchChannel, LaunchRequest, MultiChannel, OpenFileChannel, OpenFileOutcome, OpenedFile,
    PickRequest, PortalChannel,
};
use tilolang_tilo::runtime::Value;

use super::Session;

/// Three 1 × 1 PNGs of different colours, as the pictures a person chooses hold: a photograph
/// is its content, so each of these is a photo of its own.
const PICTURES: [(&str, &str); 3] = [
    (
        "sunset.png",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP478AAAAOBAUCnYaqpAAAAAElFTkSuQmCC",
    ),
    (
        "dawn.png",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaPgPAAIDAYAkYfWXAAAAAElFTkSuQmCC",
    ),
    (
        "dunes.png",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGM4sSUAAAQUAc37lHyaAAAAAElFTkSuQmCC",
    ),
];

/// The pictures `base64` holds, decoded.
fn png(base64: &str) -> Vec<u8> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, base64).expect("a PNG")
}

/// What never answers a question this chooser is not asked.
fn unanswered<T>() -> std::sync::mpsc::Receiver<T> {
    std::sync::mpsc::channel().1
}

/// The person's chooser answering each file asked for with the next of `files`, in order.
struct Chooser {
    files: Mutex<VecDeque<std::path::PathBuf>>,
    asked: Mutex<usize>,
}

impl Chooser {
    fn of(files: Vec<std::path::PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            files: Mutex::new(files.into()),
            asked: Mutex::new(0),
        })
    }

    /// How many times the app asked for a file.
    fn asked(&self) -> usize {
        *self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl tilo_dialogs::FilePicker for Chooser {
    fn pick(&self, _: PickRequest) -> PortalChannel {
        unanswered()
    }

    fn launch(&self, _: LaunchRequest) -> LaunchChannel {
        unanswered()
    }

    fn pick_multiple(&self, _: PickRequest) -> MultiChannel {
        unanswered()
    }

    fn open_handle(&self, _: PickRequest) -> OpenFileChannel {
        *self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        let (sender, receiver) = std::sync::mpsc::channel();
        let next = self
            .files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        let answer = match next.map(|path| (std::fs::File::open(&path), path)) {
            Some((Ok(file), path)) => OpenFileOutcome::Opened(OpenedFile::at(file, &path)),
            Some((Err(error), _)) => OpenFileOutcome::Failed(error.to_string()),
            None => OpenFileOutcome::Failed("no picture is chosen".to_owned()),
        };
        let _ = sender.send(answer);
        receiver
    }

    fn reopen(&self, reference: &std::path::Path, _write: bool) -> OpenFileChannel {
        let (sender, receiver) = std::sync::mpsc::channel();
        let answer = std::fs::File::open(reference).map_or_else(
            |error| OpenFileOutcome::Failed(error.to_string()),
            |file| OpenFileOutcome::Opened(OpenedFile::at(file, reference)),
        );
        let _ = sender.send(answer);
        receiver
    }
}

/// Every picture the person chooses in the chooser becomes a photo: choosing three in a row
/// makes three, each opened from the file the chooser answered.
#[test]
fn every_picture_the_person_chooses_is_a_photo() {
    let home = tempfile::tempdir().expect("a place to choose from");
    let mut files = Vec::new();
    for (name, picture) in PICTURES {
        let path = home.path().join(name);
        std::fs::write(&path, png(picture)).expect("the picture in the folder");
        files.push(path);
    }
    let chooser = Chooser::of(files);
    let picker: Arc<dyn tilo_dialogs::FilePicker> = chooser.clone();
    Session::choosing_files_with(&picker);

    let mut session = Session::new("so.tilo.photos", "ada");
    session.settle();
    for _ in 0..3 {
        session.window.press_named("Open");
        session.settle();
    }
    assert_eq!(chooser.asked(), 3, "the person is asked for each picture");

    let root = session
        .instance_host()
        .root_of("so.tilo.photos")
        .expect("the library's root");
    match session
        .instance_host()
        .runtime()
        .read(&root, "photos")
        .expect("the library reads its photos")
    {
        Value::List(photos) => assert_eq!(
            photos.len(),
            3,
            "each picture the person chose is a photo: {photos:?}"
        ),
        other => panic!("the library lists its photos: {other:?}"),
    }
}
