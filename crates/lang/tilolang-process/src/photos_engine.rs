//! The Photos app's device work: pictures the person chose, read into what the library keeps.
//!
//! A folder import is a job (`import`): for each picture the person chose, already in the content
//! store, the device checks that it is a picture it can read, reads when and where it was taken
//! from the picture's own container, and makes the small preview the grid draws. The same picture
//! chosen twice in one import is read once. The job says how far it has got as it goes, as its
//! record the app's views read, and ends saying what it read and what it could not, each with
//! whether trying again could help. Stopping it ends it there, with what it read so far.
//!
//! The app runs the same job over the pictures it already holds to read them again (a reindex),
//! and over the ones that failed to try them again.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Deserialize;
use serde_json::json;
use tilo_content::ContentStore;
use tilolang_engine::Push;
use tilolang_tilo::runtime::blob::FileValue;

/// The app whose engine this is.
pub const APP: &str = "so.tilo.photos";

/// The edge of the preview the grid draws, in pixels.
const PREVIEW: u32 = 512;

/// One picture the job reads: its name, where its bytes are, and where it stood in what the
/// person chose.
#[derive(Clone, Debug, Deserialize)]
struct Chosen {
    name: String,
    url: String,
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize)]
struct Ask {
    #[serde(default)]
    files: Vec<Chosen>,
    /// The folder the person chose, by the reference their choice answers: the job walks what it
    /// holds, so a folder of thousands of pictures never reaches one frame or the window's
    /// thread.
    #[serde(default)]
    folder: String,
}

/// The pictures an import reads: what Photos' Import folder and Open ask for.
const ACCEPT: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

/// How many pictures one move of the job's record carries: the app inserts them as they come,
/// and the record stays small however large the folder is.
const BATCH: usize = 64;

/// A job running or ended: whether it was asked to stop.
struct Job {
    stop: AtomicBool,
}

fn jobs() -> &'static Mutex<BTreeMap<String, Arc<Job>>> {
    static JOBS: std::sync::OnceLock<Mutex<BTreeMap<String, Arc<Job>>>> =
        std::sync::OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn next_job_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("photos-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What makes a picture's preview: the device's preview cache over the content store.
pub type Previews = Arc<thumbnail::ThumbnailService>;

/// Start a job: `import` reads the pictures its input names, pushing its record to `push` as it
/// goes and when it ends. Answers `{"job": id}`.
///
/// # Errors
///
/// An op this engine does not run, or an input that names no pictures.
pub fn start(
    store: ContentStore,
    previews: Option<Previews>,
    chooser: Option<Arc<dyn tilo_dialogs::FilePicker>>,
    op: &str,
    input: &str,
    push: Arc<dyn Push>,
) -> Result<String, String> {
    if op != "import" {
        return Err(format!("`{op}` is no op Photos runs on this device"));
    }
    let ask: Ask = serde_json::from_str(input).map_err(|why| why.to_string())?;
    let id = next_job_id();
    let job = Arc::new(Job {
        stop: AtomicBool::new(false),
    });
    jobs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.clone(), Arc::clone(&job));
    let slot = id.clone();
    std::thread::Builder::new()
        .name("photos-import".to_owned())
        .spawn(move || {
            import(
                &store,
                previews.as_ref(),
                chooser.as_deref(),
                &ask,
                &job,
                &slot,
                push.as_ref(),
            );
            jobs()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&slot);
        })
        .map_err(|why| format!("the import could not start: {why}"))?;
    Ok(json!({ "job": id }).to_string())
}

/// Ask the job `job` to stop: it ends after the picture it is reading. False when it is not one
/// of this engine's, or it had ended.
pub fn cancel(job: &str) -> bool {
    jobs()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(job)
        .is_some_and(|running| {
            running.stop.store(true, Ordering::SeqCst);
            true
        })
}

/// The job's work: each picture read in turn, its record pushed as it moves and when it ends.
/// A folder is walked by this job on its own thread, through the person's choice: each batch of
/// pictures is the move's `photos`, which the app inserts as it goes, and the end carries the
/// counters and what could not be read, never every picture at once.
fn import(
    store: &ContentStore,
    previews: Option<&Previews>,
    chooser: Option<&dyn tilo_dialogs::FilePicker>,
    ask: &Ask,
    job: &Job,
    slot: &str,
    push: &dyn Push,
) {
    push.state(
        slot,
        &record(
            "running",
            base_name(&ask.folder),
            0,
            0,
            0,
            &[],
            &[],
            0,
            0,
            0,
        ),
    );
    if ask.folder.is_empty() {
        import_files(store, previews, ask, job, slot, push);
    } else {
        import_folder(store, previews, chooser, ask, job, slot, push);
    }
}

/// A chosen folder's import: the job walks it on its own thread through the person's choice, each
/// batch of pictures is the move's `photos`, and the end carries the counters and what could not
/// be read, never every picture at once.
#[expect(
    clippy::too_many_lines,
    reason = "one folder import: its walk through the choice, its batches and its end"
)]
fn import_folder(
    store: &ContentStore,
    previews: Option<&Previews>,
    chooser: Option<&dyn tilo_dialogs::FilePicker>,
    ask: &Ask,
    job: &Job,
    slot: &str,
    push: &dyn Push,
) {
    let mut issues: Vec<serde_json::Value> = Vec::new();
    let mut seen = HashSet::new();
    let mut read_count = 0usize;
    let mut found = 0usize;
    let mut done = 0usize;
    let mut skipped = 0usize;
    let mut unreadable = 0usize;
    let mut too_large = 0usize;
    let folder_name = base_name(&ask.folder).to_owned();
    let Some(chooser) = chooser else {
        issues.push(issue("", "", "No chooser answers here", false));
        push.ended(
            slot,
            &record("done", &folder_name, 0, 0, 0, &[], &issues, 0, 0, 0),
        );
        return;
    };
    let reference = std::path::Path::new(&ask.folder);
    let folder = match crate::files::reopen_folder(chooser, reference) {
        Ok(opened) => opened.into_file().into_std(),
        Err(why) => {
            issues.push(issue(&folder_name, "", &why, false));
            push.ended(
                slot,
                &record("done", &folder_name, 0, 0, 0, &[], &issues, 0, 0, 0),
            );
            return;
        }
    };
    let accept: Vec<String> = ACCEPT.iter().map(|media| (*media).to_owned()).collect();
    let mut batch: Vec<serde_json::Value> = Vec::new();
    let walked = crate::files::walk_granted(
        chooser,
        reference,
        folder,
        &accept,
        store.max_item_bytes(),
        |name, bytes| {
            if job.stop.load(Ordering::SeqCst) {
                return Ok(false);
            }
            let Ok(hash) = store.put(&bytes) else {
                unreadable = unreadable.saturating_add(1);
                return Ok(true);
            };
            found = found.saturating_add(1);
            done = done.saturating_add(1);
            let chosen = Chosen {
                name: name.clone(),
                url: format!("tilo-blob://{hash}"),
                path: name,
            };
            if seen.insert(chosen.url.clone()) {
                match read(store, previews, &chosen) {
                    Ok(photo) => {
                        read_count = read_count.saturating_add(1);
                        batch.push(photo);
                    }
                    Err((why, retry)) => {
                        issues.push(issue(&chosen.name, &chosen.url, &why, retry));
                    }
                }
            }
            if batch.len() >= BATCH {
                push.state(
                    slot,
                    &record(
                        "running",
                        &folder_name,
                        read_count,
                        found,
                        done,
                        &batch,
                        &issues,
                        skipped,
                        unreadable,
                        too_large,
                    ),
                );
                batch.clear();
            }
            Ok(true)
        },
    );
    match walked {
        Ok(counts) => {
            skipped = skipped.saturating_add(counts.skipped);
            unreadable = unreadable.saturating_add(counts.unreadable);
            too_large = too_large.saturating_add(counts.too_large);
        }
        Err(why) => issues.push(issue(&folder_name, "", &why, false)),
    }
    push.state(
        slot,
        &record(
            "running",
            &folder_name,
            read_count,
            found,
            done,
            &batch,
            &issues,
            skipped,
            unreadable,
            too_large,
        ),
    );
    batch.clear();
    let state = if job.stop.load(Ordering::SeqCst) {
        "stopped"
    } else {
        "done"
    };
    push.ended(
        slot,
        &record(
            state,
            &folder_name,
            read_count,
            found,
            done,
            &[],
            &issues,
            skipped,
            unreadable,
            too_large,
        ),
    );
}

/// The pictures chosen alone (a drop, or Open), each read in turn with the move's `photos` as it
/// goes.
fn import_files(
    store: &ContentStore,
    previews: Option<&Previews>,
    ask: &Ask,
    job: &Job,
    slot: &str,
    push: &dyn Push,
) {
    let mut issues: Vec<serde_json::Value> = Vec::new();
    let mut seen = HashSet::new();
    let mut read_count = 0usize;
    let mut found = 0usize;
    let mut done = 0usize;
    let mut batch: Vec<serde_json::Value> = Vec::new();
    for file in &ask.files {
        if job.stop.load(Ordering::SeqCst) {
            push.ended(
                slot,
                &record(
                    "stopped", "", read_count, found, done, &batch, &issues, 0, 0, 0,
                ),
            );
            return;
        }
        found = found.saturating_add(1);
        done = done.saturating_add(1);
        if !seen.insert(file.url.clone()) {
            // The same bytes chosen twice are one photo.
            continue;
        }
        match read(store, previews, file) {
            Ok(photo) => {
                read_count = read_count.saturating_add(1);
                batch.push(photo);
            }
            Err((why, retry)) => issues.push(issue(&file.name, &file.url, &why, retry)),
        }
        if batch.len() >= BATCH {
            push.state(
                slot,
                &record(
                    "running", "", read_count, found, done, &batch, &issues, 0, 0, 0,
                ),
            );
            batch.clear();
        }
    }
    push.state(
        slot,
        &record(
            "running", "", read_count, found, done, &batch, &issues, 0, 0, 0,
        ),
    );
    push.ended(
        slot,
        &record("done", "", read_count, found, done, &[], &issues, 0, 0, 0),
    );
}

/// A job's record as the app reads it: how it stands, how many pictures it has of how many, the
/// pictures this move carries (what the app inserts as it goes), what it could not read, and
/// what it left for the person to know why nothing came of a folder.
#[allow(
    clippy::too_many_arguments,
    reason = "one record of one move: its state, counters, pictures and what it left"
)]
fn record(
    state: &str,
    folder: &str,
    read: usize,
    found: usize,
    done: usize,
    photos: &[serde_json::Value],
    issues: &[serde_json::Value],
    skipped: usize,
    unreadable: usize,
    too_large: usize,
) -> String {
    json!({
        "state": state,
        "folder": folder,
        "read": read,
        "found": found,
        "done": done,
        "photos": photos,
        "issues": issues,
        "skipped": skipped,
        "unreadable": unreadable,
        "too_large": too_large,
    })
    .to_string()
}

/// One file the import could not read, as the app's list says it.
fn issue(name: &str, picture: &str, why: &str, retry: bool) -> serde_json::Value {
    json!({
        "name": base_name(name),
        "picture": picture,
        "path": name,
        "why": why,
        "retry": retry,
    })
}

/// One picture read: what the library keeps of it, or why it could not be, with whether trying
/// again could help.
fn read(
    store: &ContentStore,
    previews: Option<&Previews>,
    file: &Chosen,
) -> Result<serde_json::Value, (String, bool)> {
    let hash = file
        .url
        .strip_prefix("tilo-blob://")
        .ok_or_else(|| ("This picture is not kept on this device".to_owned(), false))?;
    let bytes = store
        .read(hash)
        .ok_or_else(|| ("Could not read this image".to_owned(), true))?;
    let info = tilo_image_codec::info::read(&bytes)
        .ok_or_else(|| ("This file is no picture Photos can read".to_owned(), false))?;
    let thumb = previews
        .and_then(|previews| {
            let value = FileValue::new(
                file.name.clone(),
                media_of(&file.name).to_owned(),
                i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                hash.to_owned(),
            );
            crate::files::thumbnail(store, previews, &value, PREVIEW)
                .ok()
                .flatten()
        })
        .map(|preview| format!("tilo-blob://{}", preview.hash))
        .unwrap_or_default();
    Ok(json!({
        "name": base_name(&file.name),
        "picture": file.url,
        "thumb": thumb,
        "folder": folder_of(&file.path),
        "captured_at": info.captured_at.unwrap_or_default(),
        "latitude": info.latitude.unwrap_or(0.0),
        "longitude": info.longitude.unwrap_or(0.0),
    }))
}

/// The file's name without its extension's folders: `trip/beach.jpg` is `beach.jpg`.
fn base_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The folder a picture stood in within what the person chose, and empty for one on its own.
fn folder_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    parts
        .len()
        .checked_sub(2)
        .and_then(|at| parts.get(at))
        .map_or_else(String::new, |folder| (*folder).to_owned())
}

/// The media type a picture's name says.
fn media_of(name: &str) -> &'static str {
    let extension = std::path::Path::new(name)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("png") {
        "image/png"
    } else if extension.eq_ignore_ascii_case("webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

/// Photos' engine over the app's content store and the device's preview cache: an import is a job
/// of the device's, which runs in the app's own process (it writes into the app's content store).
struct Engine {
    store: ContentStore,
    previews: Option<Previews>,
    /// The person's chooser, through which a folder import reads what they chose: the session
    /// opens each file under their grant, and the app reads the descriptor it answers.
    chooser: Option<Arc<dyn tilo_dialogs::FilePicker>>,
    /// The import each running job is, by the job's path: what a stop reaches.
    imports: Mutex<BTreeMap<String, String>>,
}

/// Register Photos' engine over the app's content store `store`, the device's preview cache and
/// the person's chooser: an import of a folder walks it through the chooser itself.
pub fn register(
    store: &ContentStore,
    previews: Option<Previews>,
    chooser: Option<Arc<dyn tilo_dialogs::FilePicker>>,
) {
    tilolang_engine::register(
        APP,
        Arc::new(Engine {
            store: store.clone(),
            previews,
            chooser,
            imports: Mutex::new(BTreeMap::new()),
        }),
    );
}

impl tilolang_engine::Provider for Engine {
    fn jobs(&self) -> &'static [tilolang_engine::JobOp] {
        // An import keeps what it reads in the app's content store.
        const JOBS: &[tilolang_engine::JobOp] = &[tilolang_engine::JobOp::new(
            "import",
            tilolang_engine::Needs::APP_STATE,
        )];
        JOBS
    }

    fn call(&self, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("`{op}` is no op Photos answers on this device"))
    }

    fn start(
        &self,
        job: &str,
        op: &str,
        input: &str,
        moved: tilolang_engine::JobSink,
    ) -> Result<(), String> {
        let said = start(
            self.store.clone(),
            self.previews.clone(),
            self.chooser.clone(),
            op,
            input,
            Arc::new(Moves(moved)),
        )?;
        let import = serde_json::from_str::<serde_json::Value>(&said)
            .ok()
            .and_then(|json| json.get("job")?.as_str().map(str::to_owned))
            .ok_or_else(|| format!("the import named no job: {said}"))?;
        self.imports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(job.to_owned(), import);
        Ok(())
    }

    fn cancel(&self, job: &str) -> bool {
        let import = self
            .imports
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(job);
        import.is_some_and(|import| cancel(&import))
    }
}

/// An import's records, told as the job's moves: what it read so far is the move's detail.
struct Moves(tilolang_engine::JobSink);

impl Push for Moves {
    fn frame(&self, _frame: tilolang_engine::Frame) {}

    fn state(&self, _slot: &str, state: &str) {
        let detail: serde_json::Value = serde_json::from_str(state).unwrap_or_else(
            |why| json!({ "why": format!("the import said what it could not: {why}") }),
        );
        let word = detail
            .get("state")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("running");
        let state = match word {
            "done" => tilolang_engine::State::Done,
            "stopped" => tilolang_engine::State::Cancelled,
            _ => tilolang_engine::State::Running,
        };
        self.0.moved(state, detail);
    }

    fn ended(&self, slot: &str, state: &str) {
        self.state(slot, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64 × 64 PNG, real bytes the codec reads.
    fn picture() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(concat!(
                "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAAPElEQVR42u3OMQEAAAgDoC251a3g",
                "LwSgOXLVkiRJkiRJkiRJkiRJkiRJkiRJkiRJkiRJkiRJkiRJkiRJ0iN1AAG5eZ4hAAAAAElFTkSu",
                "QmCC"
            ))
            .expect("the fixture is base64")
    }

    /// What the job pushed: each state, and the one it ended with.
    #[derive(Default)]
    struct Said {
        states: Mutex<Vec<String>>,
        ended: Mutex<Option<String>>,
    }

    impl Push for Said {
        fn frame(&self, _frame: tilolang_engine::Frame) {}

        fn state(&self, _slot: &str, state: &str) {
            self.states.lock().unwrap().push(state.to_owned());
        }

        fn ended(&self, _slot: &str, state: &str) {
            *self.ended.lock().unwrap() = Some(state.to_owned());
        }
    }

    /// The pictures the job pushed as it moved: each move's `photos`, in order.
    fn moved(said: &Said) -> Vec<serde_json::Value> {
        let mut photos = Vec::new();
        for state in said.states.lock().unwrap().iter() {
            let record: serde_json::Value = serde_json::from_str(state).unwrap();
            if let Some(moved) = record["photos"].as_array() {
                photos.extend(moved.iter().cloned());
            }
        }
        photos
    }

    fn ended_record(said: &Said) -> serde_json::Value {
        serde_json::from_str(said.ended.lock().unwrap().as_deref().unwrap()).unwrap()
    }

    #[test]
    fn an_import_reads_each_picture_once_and_says_what_it_could_not() {
        let store = ContentStore::memory();
        let picture = store.put(&picture()).unwrap();
        let text = store.put(b"not a picture").unwrap();
        let chosen = |name: &str, hash: &str, path: &str| Chosen {
            name: name.to_owned(),
            url: format!("tilo-blob://{hash}"),
            path: path.to_owned(),
        };
        let ask = Ask {
            files: vec![
                chosen("beach.png", &picture, "Trip/beach.png"),
                chosen("again.png", &picture, "Trip/again.png"),
                chosen("notes.png", &text, "Trip/notes.png"),
            ],
            folder: String::new(),
        };
        let said = Said::default();
        let job = Job {
            stop: AtomicBool::new(false),
        };
        import(&store, None, None, &ask, &job, "photos-test", &said);
        let ended = ended_record(&said);
        assert_eq!(ended["state"], "done");
        assert_eq!(ended["found"], 3);
        assert_eq!(ended["done"], 3);
        assert!(
            ended["photos"].as_array().is_some_and(Vec::is_empty),
            "the pictures arrive in the moves, not all at the end"
        );
        let photos = moved(&said);
        assert_eq!(
            photos.len(),
            1,
            "the same picture chosen twice is one photo"
        );
        assert_eq!(photos[0]["folder"], "Trip");
        let issues = ended["issues"].as_array().unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0]["name"], "notes.png");
        assert_eq!(issues[0]["retry"], false);
        assert!(
            said.states.lock().unwrap().len() >= 2,
            "it said how far it got as it went"
        );
    }

    #[test]
    fn a_stopped_import_ends_with_what_it_read() {
        let store = ContentStore::memory();
        let picture = store.put(&picture()).unwrap();
        let ask = Ask {
            files: vec![Chosen {
                name: "beach.png".to_owned(),
                url: format!("tilo-blob://{picture}"),
                path: String::new(),
            }],
            folder: String::new(),
        };
        let said = Said::default();
        let job = Job {
            stop: AtomicBool::new(true),
        };
        import(&store, None, None, &ask, &job, "photos-test", &said);
        let ended = ended_record(&said);
        assert_eq!(ended["state"], "stopped");
        assert_eq!(ended["done"], 0);
    }

    /// The person's chooser for the folder `folder`, under the grant their choice is: a path at
    /// or under it opens; one that climbs, and anything that is not a file or folder, does not.
    struct Granted {
        folder: std::path::PathBuf,
    }

    fn unanswered<T>() -> std::sync::mpsc::Receiver<T> {
        std::sync::mpsc::channel().1
    }

    impl tilo_dialogs::FilePicker for Granted {
        fn pick(
            &self,
            _: tilo_dialogs::portal::PickRequest,
        ) -> tilo_dialogs::portal::PortalChannel {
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
            unanswered()
        }

        fn reopen(
            &self,
            reference: &std::path::Path,
            _write: bool,
        ) -> tilo_dialogs::portal::OpenFileChannel {
            let (sender, receiver) = std::sync::mpsc::channel();
            let answer = if reference.strip_prefix(&self.folder).is_ok_and(|rest| {
                rest.components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            }) {
                let opened = if reference.is_dir() {
                    tilo_dialogs::portal::open_directory_handle(reference)
                } else {
                    std::fs::File::open(reference)
                };
                match opened {
                    Ok(file) => tilo_dialogs::portal::OpenFileOutcome::Opened(
                        tilo_dialogs::portal::OpenedFile::at(file, reference),
                    ),
                    Err(error) => tilo_dialogs::portal::OpenFileOutcome::Failed(error.to_string()),
                }
            } else {
                tilo_dialogs::portal::OpenFileOutcome::Failed("not chosen".to_owned())
            };
            let _ = sender.send(answer);
            receiver
        }
    }

    /// A folder is walked by the job's own thread through the person's choice: its pictures
    /// arrive in batches as they are read, and what it leaves — a note, a pipe, a link pointing
    /// out, a name that is not text, a file the store cannot hold — is counted, never opened and
    /// never aborting the import.
    #[test]
    fn a_folder_import_walks_through_the_choice_and_batches_what_it_reads() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("album");
        std::fs::create_dir_all(&album).unwrap();
        let picture = picture();
        std::fs::write(album.join("one.png"), &picture).unwrap();
        std::fs::write(album.join("notes.txt"), b"not a picture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt as _;
            let pipe = std::ffi::CString::new(album.join("pipe.png").to_str().unwrap()).unwrap();
            // SAFETY: a path in a temporary folder, made as a pipe for the walk to leave.
            unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) };
            std::os::unix::fs::symlink("/etc/passwd", album.join("link.png")).unwrap();
            std::fs::write(
                album.join(std::ffi::OsString::from_vec(vec![0xff, 0xfe])),
                &picture,
            )
            .unwrap();
        }
        let large = album.join("large.png");
        std::fs::write(&large, vec![7_u8; 4096]).unwrap();

        let limits = tilo_content::ContentLimits {
            max_item_bytes: picture.len().saturating_add(8),
            ..tilo_content::ContentLimits::default()
        };
        let store = ContentStore::new(tilo_content::MemoryBackend::new(limits));
        let ask = Ask {
            files: Vec::new(),
            folder: album.parent().unwrap().display().to_string(),
        };
        let said = Said::default();
        let job = Job {
            stop: AtomicBool::new(false),
        };
        let chooser = Granted {
            folder: album.parent().unwrap().to_path_buf(),
        };
        import(
            &store,
            None,
            Some(&chooser),
            &ask,
            &job,
            "photos-test",
            &said,
        );
        let ended = ended_record(&said);
        assert_eq!(ended["state"], "done");
        assert_eq!(ended["found"], 1, "the one picture is what was read");
        assert_eq!(ended["done"], 1);
        #[cfg(windows)]
        assert_eq!(ended["skipped"], 1, "a note");
        #[cfg(unix)]
        assert_eq!(
            ended["skipped"], 3,
            "a note, a pipe and a link pointing out"
        );
        #[cfg(unix)]
        assert_eq!(ended["unreadable"], 1, "a name that is not text");
        assert_eq!(ended["too_large"], 1, "a file the store cannot hold");
        assert_eq!(moved(&said).len(), 1, "the picture arrived in a move");
    }
}
