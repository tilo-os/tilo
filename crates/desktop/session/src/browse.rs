//! The folder a file question shows (`device.browse`), served to the shell's asking card.
//!
//! A question that asks the person for files belongs to the session: the app that asks has no
//! reach of the disk here, and the shell that draws the card reaches none of its own. So the
//! session reads the folder the question opened in and publishes it as a reading the card draws,
//! with the person's going down into a subfolder and back up as the reading's own verb
//! ([`BrowseEffect::BrowseTo`]). The pass that watches the programs' questions fills it while one
//! asks for files ([`BrowseFolder::follow`]) and clears it when none does, so a card whose
//! question has closed reads nothing.
//!
//! Only the shell draws a question's card, so only its views read the reading: every other app is
//! refused it where an app reads a resource ([`Service::read_for`]). The folder shown never goes
//! above the one the question opened in, whatever a caller asks of it.

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_device_surfaces::browse::{Browse, BrowseEffect, FileEntry, Instant};
use tilo_lock::MutexRecover as _;
use tilo_service::{Service, Started, decode, offer, reading};

use crate::program_asks::FileQuestion;

/// The resource the asking card reads, `device.browse`.
pub(crate) const RESOURCE: &str = "desktop:browse";

/// The app whose view draws a file question: the one app the reading is served to.
const SHELL_APP: &str = "so.tilo.shell";

/// Where drives plugged in now are mounted: the place the picker offers beside the folder.
const MEDIA: &str = "/media";

/// The reading's row type, as the service publishes it.
#[derive(tilo_resource::Row)]
#[row(kind = "browse", label = "File question")]
struct BrowseRoot;

/// The file question's folder as the session keeps it: the question it is of, where the person is
/// in it, and how far up they may go.
#[derive(Default)]
struct Held {
    /// The question this reading is of, as its asked record's address, and the workspace it is
    /// asked in: empty while none asks for files.
    question: String,
    workspace: String,
    /// The folder the question opened in: the deepest the person may go up to.
    root: String,
    /// What the card reads now.
    showing: Browse,
    /// Moves at every change, so the session hands the shell the reading again.
    revision: u64,
}

/// The file question's folder, shared by the pass that fills it and the service that serves it.
#[derive(Clone, Default)]
pub(crate) struct BrowseFolder(Arc<Mutex<Held>>);

impl BrowseFolder {
    /// Show the folder of the file question `open`, and clear the reading when no question asks
    /// for files: the clear is how the card learns its question is over.
    pub(crate) fn follow(&self, open: Option<&FileQuestion>) {
        let mut held = self.0.lock_recover();
        let same = open.is_some_and(|question| question.key == held.question);
        if same {
            return;
        }
        match open {
            Some(question) => held.start(question),
            None if held.question.is_empty() => {}
            None => held.clear(),
        }
    }

    /// The reading the card draws now.
    fn showing(&self) -> Value {
        let held = self.0.lock_recover();
        reading(&held.showing)
    }

    /// Show the folder `folder` to the question asking now, bounded by the folder it opened in.
    ///
    /// # Errors
    /// No question asks for files here.
    fn go(&self, folder: &str) -> Result<(), ApiError> {
        let mut held = self.0.lock_recover();
        if held.question.is_empty() {
            return Err(ApiError::Failed(crate::i18n::t("session-browse-over")));
        }
        held.go(folder);
        drop(held);
        Ok(())
    }
}

impl Held {
    /// Start showing `question`'s folder.
    fn start(&mut self, question: &FileQuestion) {
        let home = tilo_paths::home()
            .map(|home| home.display().to_string())
            .unwrap_or_default();
        let start = if question.folder.is_empty() {
            home.clone()
        } else {
            question.folder.clone()
        };
        self.question.clone_from(&question.key);
        self.workspace.clone_from(&question.workspace);
        self.root.clone_from(&start);
        self.showing = Browse {
            question: question.key.clone(),
            folder: start.clone(),
            root: start.clone(),
            home,
            places: places(),
            ..Browse::default()
        };
        match entries(Path::new(&start)) {
            Ok(found) => self.showing.entries = found,
            Err(_) => self.showing.notice = crate::i18n::t("session-browse-unreadable"),
        }
        self.moved();
    }

    /// Show nothing: the question that asked for files stopped waiting.
    fn clear(&mut self) {
        self.question.clear();
        self.workspace.clear();
        self.root.clear();
        self.showing = Browse::default();
        self.moved();
    }

    /// Show `folder`, or say why it cannot be shown. Nothing is reached but the folder the
    /// question opened in and the places offered beside it.
    fn go(&mut self, folder: &str) {
        let target = Path::new(folder);
        if !self.allowed(target) {
            self.showing.notice = crate::i18n::t("session-browse-outside");
            self.moved();
            return;
        }
        match entries(target) {
            Ok(found) => {
                self.showing.folder = shown_path(target);
                self.showing.entries = found;
                self.showing.notice.clear();
            }
            Err(_) => self.showing.notice = crate::i18n::t("session-browse-unreadable"),
        }
        self.moved();
    }

    /// Whether `target` is the folder the question opened in or lies under it, or is one of the
    /// places offered beside it.
    fn allowed(&self, target: &Path) -> bool {
        within(Path::new(&self.root), target)
            || self
                .showing
                .places
                .iter()
                .any(|place| within(Path::new(&place.path), target))
    }

    fn moved(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Whether `target` is `root` or lies under it, once both are resolved as the disk has them.
fn within(root: &Path, target: &Path) -> bool {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let target = target
        .canonicalize()
        .unwrap_or_else(|_| target.to_path_buf());
    target.starts_with(&root)
}

/// `path` as the picker names it: resolved where the disk can, as it was given when it cannot.
fn shown_path(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

/// What the folder `path` holds, folders first by name, each entry as the picker reads it.
fn entries(path: &Path) -> Result<Vec<FileEntry>, String> {
    let held = std::fs::read_dir(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut found: Vec<FileEntry> = Vec::new();
    for entry in held {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let at = path.join(&name);
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| {
                i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
            });
        found.push(FileEntry {
            hidden: name.starts_with('.'),
            folder: meta.is_dir(),
            size: if meta.is_dir() {
                0
            } else {
                i64::try_from(meta.len()).unwrap_or(i64::MAX)
            },
            name,
            path: at.display().to_string(),
            modified: Instant(tilolang_tilo::tilolang::calendar::time_text(modified)),
        });
    }
    found.sort_by(|one, two| {
        two.folder
            .cmp(&one.folder)
            .then_with(|| one.name.to_lowercase().cmp(&two.name.to_lowercase()))
    });
    Ok(found)
}

/// The places the picker offers beside the folder: where a drive plugged in now is mounted.
fn places() -> Vec<FileEntry> {
    let media = Path::new(MEDIA);
    let Ok(meta) = media.metadata() else {
        return Vec::new();
    };
    if !meta.is_dir() {
        return Vec::new();
    }
    vec![FileEntry {
        name: media
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        path: MEDIA.to_owned(),
        folder: true,
        size: 0,
        modified: Instant(String::new()),
        hidden: false,
    }]
}

/// The file question's folder, as the session serves it on the app wire.
pub(crate) struct Served {
    folder: BrowseFolder,
    /// The revision the session last took in.
    seen: u64,
}

impl Served {
    pub(crate) const fn new(folder: BrowseFolder) -> Self {
        Self { folder, seen: 0 }
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<BrowseEffect>(
            tilo_resource::LiveRow::typed::<BrowseRoot>(
                RESOURCE,
                crate::i18n::t("session-browse-label"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| self.folder.showing())
    }

    /// Only the shell draws a question's card: another app reads nothing of the folder.
    fn read_for(&self, app: &str, workspace: &str, resource: &str) -> Option<Value> {
        if resource != RESOURCE || app != SHELL_APP {
            return None;
        }
        let held = self.folder.0.lock_recover();
        (held.workspace == workspace).then(|| reading(&held.showing))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != RESOURCE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let BrowseEffect::BrowseTo { folder } =
            decode::<BrowseEffect>(&self.resources(), resource, action, arguments)?;
        self.folder.go(&folder)?;
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn poll(&mut self) -> bool {
        let revision = self.folder.0.lock_recover().revision;
        if revision == self.seen {
            return false;
        }
        self.seen = revision;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A question asking from `folder`, waiting in `workspace`.
    fn question(workspace: &str, folder: &Path) -> FileQuestion {
        FileQuestion {
            key: format!("{workspace}/9b2f3c1e-0000-4000-8000-000000000000"),
            workspace: workspace.to_owned(),
            folder: folder.display().to_string(),
        }
    }

    fn decode_reading(value: &Value) -> Browse {
        serde_json::from_value(value.clone()).expect("the reading is what the card reads")
    }

    fn browse_to(folder: &Path) -> Map<String, Value> {
        serde_json::from_value(serde_json::json!({ "folder": folder.display().to_string() }))
            .expect("the verb's arguments")
    }

    /// A folder with a folder and a file in it, as a question opens in it.
    fn folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::create_dir(dir.path().join("Drafts")).expect("the folder");
        std::fs::write(dir.path().join("Plan.md"), "# the plan\n").expect("the file");
        dir
    }

    /// The question's folder is what the card reads: its entries, folders first. Only the shell,
    /// and only in the question's workspace, reads it; another app reads nothing.
    #[test]
    fn the_shell_reads_the_open_questions_folder_and_no_other_app_does() {
        let dir = folder();
        let opened = question("studio", dir.path());
        let shared = BrowseFolder::default();
        let served = Served::new(shared.clone());
        shared.follow(Some(&opened));
        let read = decode_reading(&served.read(RESOURCE).expect("a reading"));
        assert_eq!(read.question, opened.key);
        assert_eq!(read.folder, dir.path().display().to_string());
        assert_eq!(
            read.root, read.folder,
            "the question's own folder bounds it"
        );
        let names: Vec<&str> = read
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["Drafts", "Plan.md"], "folders first, then the file");
        assert!(read.entries[0].folder);
        assert_eq!(read.entries[1].size, 11);
        assert!(read.notice.is_empty());

        let shell = served
            .read_for("so.tilo.shell", "studio", RESOURCE)
            .expect("the shell draws the question's card");
        assert_eq!(decode_reading(&shell).entries.len(), 2);
        assert!(
            served
                .read_for("so.tilo.notes", "studio", RESOURCE)
                .is_none(),
            "an app asking for a file reads no folder of its own"
        );
        assert!(
            served
                .read_for("so.tilo.shell", "studio", "session:folders")
                .is_none(),
            "and only this resource"
        );
        assert!(
            served.read_for("so.tilo.shell", "home", RESOURCE).is_none(),
            "a shell in another workspace reads nothing"
        );
    }

    /// Going down shows the subfolder; going above the folder the question opened in is refused
    /// with a notice, and the list stays where it was.
    #[test]
    fn the_folder_goes_down_and_never_above_the_one_the_question_opened_in() {
        let dir = folder();
        let opened = question("studio", dir.path());
        let shared = BrowseFolder::default();
        let mut served = Served::new(shared.clone());
        shared.follow(Some(&opened));
        let drafts = dir.path().join("Drafts");
        served
            .invoke(RESOURCE, "browse-to", &browse_to(&drafts))
            .expect("the subfolder opens");
        let read = decode_reading(&served.read(RESOURCE).expect("a reading"));
        assert_eq!(
            Path::new(&read.folder),
            drafts.canonicalize().expect("the subfolder").as_path(),
            "the list shows the folder the person opened"
        );
        assert_eq!(read.entries.len(), 0, "and what it holds");
        assert!(read.notice.is_empty());

        let above = dir.path().parent().expect("a parent folder");
        served
            .invoke(RESOURCE, "browse-to", &browse_to(above))
            .expect("a refusal is the reading's own");
        let read = decode_reading(&served.read(RESOURCE).expect("a reading"));
        assert_eq!(
            read.notice,
            crate::i18n::t("session-browse-outside"),
            "the person reads why the folder did not open"
        );
        assert_eq!(
            Path::new(&read.folder),
            drafts.canonicalize().expect("the subfolder").as_path(),
            "and the list stays where it was"
        );
    }

    /// A folder that cannot be read says so above the list the question still shows.
    #[test]
    fn a_folder_that_cannot_be_read_says_so() {
        let dir = folder();
        let missing = dir.path().join("gone");
        let opened = FileQuestion {
            key: "studio/9b2f3c1e-0000-4000-8000-000000000000".to_owned(),
            workspace: "studio".to_owned(),
            folder: missing.display().to_string(),
        };
        let shared = BrowseFolder::default();
        let served = Served::new(shared.clone());
        shared.follow(Some(&opened));
        let read = decode_reading(&served.read(RESOURCE).expect("a reading"));
        assert_eq!(
            read.notice,
            crate::i18n::t("session-browse-unreadable"),
            "the card says the folder did not open"
        );
        assert!(read.entries.is_empty());
    }

    /// A question that stopped waiting clears the reading: the shell reads nothing more, and no
    /// other card shows what it had.
    #[test]
    fn closing_the_question_clears_the_reading() {
        let dir = folder();
        let opened = question("studio", dir.path());
        let shared = BrowseFolder::default();
        let mut served = Served::new(shared.clone());
        shared.follow(Some(&opened));
        assert!(served.read(RESOURCE).is_some());
        shared.follow(None);
        let read = decode_reading(&served.read(RESOURCE).expect("a reading"));
        assert_eq!(read.question, "", "no question asks for files");
        assert_eq!(read.folder, "");
        assert!(read.entries.is_empty());
        assert!(
            served
                .read_for("so.tilo.shell", "studio", RESOURCE)
                .is_none(),
            "the shell reads nothing once the question is over"
        );
        assert!(
            served
                .invoke(RESOURCE, "browse-to", &browse_to(dir.path()))
                .is_err(),
            "and nothing opens once it is over"
        );
    }
}
