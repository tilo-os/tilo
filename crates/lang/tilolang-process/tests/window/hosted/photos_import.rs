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

/// The person's chooser answering each file asked for with the next of `files`, in order, or the
/// folder they choose with `folder` when the app asks for one.
struct Chooser {
    files: Mutex<VecDeque<std::path::PathBuf>>,
    folder: Option<std::path::PathBuf>,
    asked: Mutex<usize>,
}

impl Chooser {
    fn of(files: Vec<std::path::PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            files: Mutex::new(files.into()),
            folder: None,
            asked: Mutex::new(0),
        })
    }

    /// A chooser whose folder question the person answers with `folder`.
    fn in_folder(folder: std::path::PathBuf) -> Arc<Self> {
        Arc::new(Self {
            files: Mutex::default(),
            folder: Some(folder),
            asked: Mutex::new(0),
        })
    }

    /// How many times the app asked the chooser.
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

    fn open_handle(&self, request: PickRequest) -> OpenFileChannel {
        *self
            .asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        let (sender, receiver) = std::sync::mpsc::channel();
        let answer = if request.is_directory() {
            match &self.folder {
                Some(folder) => match std::fs::File::open(folder) {
                    Ok(file) => OpenFileOutcome::Opened(OpenedFile::at(file, folder)),
                    Err(error) => OpenFileOutcome::Failed(error.to_string()),
                },
                None => OpenFileOutcome::Failed("the person chose no folder".to_owned()),
            }
        } else {
            let next = self
                .files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_front();
            match next.map(|path| (std::fs::File::open(&path), path)) {
                Some((Ok(file), path)) => OpenFileOutcome::Opened(OpenedFile::at(file, &path)),
                Some((Err(error), _)) => OpenFileOutcome::Failed(error.to_string()),
                None => OpenFileOutcome::Failed("no picture is chosen".to_owned()),
            }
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

/// The device's own engine runs an import, not a stand-in: its first move reaches the window,
/// which reads the job's record and says how far it has got. A job whose move never reaches it
/// leaves the window on "Importing 0 pictures", the record it has not read.
#[test]
fn the_engines_first_move_reaches_the_window() {
    let folder = tempfile::tempdir().expect("a folder to choose");
    let album = folder.path().join("pictures");
    std::fs::create_dir(&album).expect("the folder inside");
    std::fs::write(album.join("one.png"), png(PICTURES[0].1)).expect("a picture in it");
    let chooser = Chooser::in_folder(folder.path().to_path_buf());
    let picker: Arc<dyn tilo_dialogs::FilePicker> = chooser;
    Session::choosing_files_with(&picker);
    // No engine is handed in: the process's own Photos engine starts the job.
    let mut session = Session::new("so.tilo.photos", "ada");
    session.settle();
    session.window.press_named("Import folder");
    // The job runs on a thread of its own: draw again until its first move is in, as a window
    // draws when it is woken.
    let mut labels = Vec::new();
    for _ in 0..100 {
        session.settle();
        labels = session
            .window
            .a11y()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        if labels
            .iter()
            .any(|label| label.starts_with("Importing 1 of 1"))
        {
            break;
        }
    }
    let root = session
        .instance_host()
        .root_of("so.tilo.photos")
        .expect("the library's root");
    let job = session
        .instance_host()
        .runtime()
        .read(&root, "import_job")
        .expect("the library reads its job")
        .as_text()
        .unwrap_or_default()
        .to_owned();
    let record = tilolang_process::engines::job(&job);
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Importing 1 of 1")),
        "the job's first move reached the window: job={job:?} record={record:?} {labels:?}"
    );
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

/// The job the device gives a folder import.
const IMPORT_JOB: &str = "devices/ada/jobs/photos-1";

/// The device's import engine as a session runs it: it keeps the job a press started and the
/// input it was given, and answers nothing of its own — the test runs the job's `done:` as the
/// device does once the work settled.
#[derive(Default)]
struct Importing {
    /// The op and input of each job started, as the app asked.
    started: Mutex<Vec<(String, String)>>,
    handlers: Mutex<Vec<tilolang_runtime::host_work::JobHandlers>>,
}

impl tilolang_runtime::host_work::EngineHost for Importing {
    fn call(&self, _app: &str, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("`{op}` is no op Photos runs as a call"))
    }

    fn start(
        &self,
        _app: &str,
        op: &str,
        input: &str,
        handlers: &tilolang_runtime::host_work::JobHandlers,
    ) -> Result<String, String> {
        self.started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((op.to_owned(), input.to_owned()));
        self.handlers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(handlers.clone());
        Ok(IMPORT_JOB.to_owned())
    }

    fn job(&self, _path: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

/// The pictures a folder import is tested with: a folder of photographs, one of them larger
/// than the 1 MiB file a chosen value used to be bounded by.
const FOLDER_PICTURES: usize = 30;
const PICTURE_BYTES: usize = 64 * 1024;
/// The one photograph a camera makes: more than 1 MiB, as almost every real one is.
const CAMERA_PICTURE_BYTES: usize = 2 * 1024 * 1024;

fn folder_pictures() -> Vec<(String, Vec<u8>)> {
    (0..FOLDER_PICTURES)
        .map(|at| {
            let name = format!("photo-{:02}.png", at + 1);
            let mut bytes = png(PICTURES[at % PICTURES.len()].1);
            let size = if at == 0 {
                CAMERA_PICTURE_BYTES
            } else {
                PICTURE_BYTES
            };
            bytes.resize(size, 0xAB);
            (name, bytes)
        })
        .collect()
}

/// Every picture in the folder the person chooses is imported: the app asks the chooser for a
/// folder, walks what it holds, hands each picture to the device's import job, and what the job
/// reads becomes a photo in the library. The folder holds more than the most one file may be,
/// which is no reason for the walk to stop: a folder is as large as the pictures in it.
#[expect(
    clippy::too_many_lines,
    reason = "one folder import end to end: the choice, the walk, the device's job and its photos"
)]
#[test]
fn every_picture_in_the_folder_the_person_chooses_is_a_photo() {
    let pictures = folder_pictures();
    let total: usize = pictures.iter().map(|(_, bytes)| bytes.len()).sum();
    assert!(
        total > tilolang_runtime::blob::MAX_CHOSEN,
        "the folder holds {total} bytes, more than the {} one file may be",
        tilolang_runtime::blob::MAX_CHOSEN
    );
    assert!(
        pictures
            .iter()
            .any(|(_, bytes)| bytes.len() > tilolang_runtime::blob::MAX_CHOSEN),
        "and one photograph in it is larger than that, as a camera's is: no reason to refuse it"
    );
    let folder = tempfile::tempdir().expect("a folder to choose");
    let album = folder.path().join("pictures");
    std::fs::create_dir(&album).expect("the folder inside");
    for (name, bytes) in &pictures {
        std::fs::write(album.join(name), bytes).expect("the picture in the folder");
    }

    let chooser = Chooser::in_folder(folder.path().to_path_buf());
    let picker: Arc<dyn tilo_dialogs::FilePicker> = chooser.clone();
    Session::choosing_files_with(&picker);
    let importing = Arc::new(Importing::default());
    let engine: Arc<dyn tilolang_runtime::host_work::EngineHost> = importing.clone();
    Session::running_engines_with(&engine);

    let mut session = Session::new("so.tilo.photos", "ada");
    session.settle();
    session.window.press_named("Import folder");
    session.settle();
    assert_eq!(chooser.asked(), 1, "the person is asked for a folder");

    // What the app asked the device to import: the folder the person chose, by the reference
    // their choice answered. The app reads nothing of it on the window's thread.
    let started = importing
        .started
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (op, input) = started
        .first()
        .unwrap_or_else(|| panic!("the app started no import: {started:?}"));
    assert_eq!(op, "import", "the device runs the app's import");
    let ask: serde_json::Value = serde_json::from_str(input)
        .unwrap_or_else(|why| panic!("the import's ask: {why}: {input}"));
    assert_eq!(
        ask["folder"].as_str(),
        Some(folder.path().display().to_string().as_str()),
        "the job walks the folder the person chose: {ask}"
    );
    assert!(
        ask["files"].as_array().is_none_or(Vec::is_empty),
        "and the app hands it no picture of its own: {ask}"
    );
    drop(started);

    // The device walks the folder on its own thread; each move carries the pictures it has read
    // since the last, and the app inserts them as they come.
    let handlers = importing
        .handlers
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .first()
        .cloned()
        .expect("the import's handlers");
    let photos: Vec<serde_json::Value> = pictures
        .iter()
        .map(|(name, _)| {
            serde_json::json!({
                "name": name,
                "picture": format!("tilo-blob://{name}"),
                "thumb": "",
                "folder": "pictures",
                "captured_at": "",
                "latitude": 0.0,
                "longitude": 0.0,
            })
        })
        .collect();
    let progress = serde_json::json!({
        "id": IMPORT_JOB,
        "op": "import",
        "state": "running",
        "detail": {
            "state": "running",
            "found": pictures.len(),
            "done": pictures.len(),
            "read": pictures.len(),
            "photos": photos,
            "issues": [],
            "folder": folder.path().display().to_string(),
            "skipped": 0,
            "unreadable": 0,
            "too_large": 0,
        },
    });
    let record = serde_json::json!({
        "id": IMPORT_JOB,
        "op": "import",
        "state": "done",
        "detail": {
            "state": "done",
            "found": pictures.len(),
            "done": pictures.len(),
            "read": pictures.len(),
            "photos": [],
            "issues": [],
            "folder": folder.path().display().to_string(),
            "skipped": 0,
            "unreadable": 0,
            "too_large": 0,
        },
    });
    let host = session.instance_host();
    let runtime = host.runtime();
    let person =
        tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    let moved = handlers.progress.expect("the import's progress handler");
    let call = runtime
        .job_call(&moved, &progress)
        .expect("the job's move is a call");
    runtime
        .invoke_action(&person, call)
        .expect("the device's move runs");
    session.settle();
    let done = handlers.done.expect("the import's done handler");
    let call = runtime
        .job_call(&done, &record)
        .expect("the job's done is a call");
    runtime
        .invoke_action(&person, call)
        .expect("the device's done runs");
    session.settle();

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
            pictures.len(),
            "every picture in the chosen folder is a photo: {photos:?}"
        ),
        other => panic!("the library lists its photos: {other:?}"),
    }
}
