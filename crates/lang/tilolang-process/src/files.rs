//! The device's files, as an app's `file.choose`, `file.save` and `.text()` reach them: the
//! device content store the bytes are kept in, and the person's own chooser.
//!
//! Both arrive with the instance, over connections the session opens as it opens a launched
//! app's: the store is the app's in its workspace, and the chooser is the session's own. A
//! chooser is the desktop host's, never one this process draws: the request goes over that
//! connection and the answer comes back on it. The instance's import is synchronous, so this
//! waits for that answer on the window's thread; the picker itself does its work on the
//! runtime's own threads, so nothing deadlocks, and the person sees a modal chooser over
//! their window while it is open.

use std::fmt::Write as _;
use std::time::Duration;

// The platform watchers' `watch` and `unwatch`.
use notify::Watcher as _;

use tilo_content::ContentStore;
use tilo_dialogs::FilePicker;
use tilo_dialogs::portal::{
    FileFilter, MultiOutcome, OpenFileOutcome, OpenedFile, PickRequest, SaveOutcome,
};
use tilolang_tilo::runtime::blob::{
    FileRequest, FileValue, SaveRequest, Saved, accepts, media_of, media_of_file,
};

/// What a person asking for a file is told when the session opened no chooser for the app: the
/// truth where nobody is at the computer, and what an action can do instead.
pub const NO_CHOOSER: &str = "nobody is at this computer to choose a file; name the file instead";

/// What a person is told when a file handed to the app cannot be read on a device that keeps no
/// content store: the file could not be opened, which is what they need to know, not the name of
/// what is missing. A file they choose themselves is kept in the window's own store instead.
pub const NO_CONTENT_STORE: &str = "this computer cannot keep the file you chose; try again later";

/// The content at `hash`, when this device holds it.
pub fn read(store: &ContentStore, hash: &str) -> Option<Vec<u8>> {
    store.read(hash)
}

/// `length` bytes of the content at `hash` from `from`, read only: the store opens from the
/// chunk the piece begins in, never the whole file for one piece.
pub fn read_range(store: &ContentStore, hash: &str, from: u64, length: u64) -> Option<Vec<u8>> {
    store
        .read_range(hash, from, length)
        .ok()
        .map(|(_, bytes)| bytes)
}

/// Ask the person for files and take them into the content store: what `file.choose` and
/// `file.choose_folder` run. One file, several, or the files of a folder, as `request` asks;
/// what comes back is an empty list when the person dismissed the chooser.
///
/// # Errors
///
/// Why there are no files: no chooser answers here, the chooser refused, or the content could
/// not be kept.
pub fn choose(
    store: &ContentStore,
    chooser: &dyn FilePicker,
    request: &FileRequest,
) -> Result<Vec<FileValue>, String> {
    // The confirm button keeps the chooser's own word (Open): the types it offers name its
    // filter, never what pressing the button does.
    let filter = (!request.accept.is_empty()).then(|| {
        let mut filter = FileFilter::new(&filter_name(&request.accept));
        for media in &request.accept {
            filter = filter.mimetype(media);
        }
        filter
    });
    let named = |mut pick: PickRequest| {
        if let Some(filter) = filter.clone() {
            pick = pick.filter(filter);
        }
        pick
    };
    if request.folder {
        return chosen_folder_files(store, chooser, request);
    }
    let chosen: Vec<(String, Option<std::path::PathBuf>, Vec<u8>)> = if request.multiple {
        let pick = named(PickRequest::open_multiple(&request.title, ""))
            .thread_name("tilolang-choose-files");
        let references = match wait(&chooser.pick_multiple(pick))? {
            MultiOutcome::Cancelled => return Ok(Vec::new()),
            MultiOutcome::Failed(why) => return Err(why),
            MultiOutcome::Selected(paths) => paths,
        };
        let mut chosen = Vec::with_capacity(references.len());
        for reference in references {
            match wait(&chooser.reopen(&reference, false))? {
                OpenFileOutcome::Cancelled => {}
                OpenFileOutcome::Failed(why) => return Err(why),
                OpenFileOutcome::Opened(opened) => {
                    chosen.push(read_opened(opened, store.max_item_bytes())?);
                }
            }
        }
        chosen
    } else {
        let mut pick =
            named(PickRequest::open(&request.title, "")).thread_name("tilolang-choose-file");
        if request.edit {
            pick = pick.edit(true);
        }
        match wait(&chooser.open_handle(pick))? {
            OpenFileOutcome::Cancelled => return Ok(Vec::new()),
            OpenFileOutcome::Failed(why) => return Err(why),
            OpenFileOutcome::Opened(opened) => vec![read_opened(opened, store.max_item_bytes())?],
        }
    };
    let mut kept = Vec::with_capacity(chosen.len());
    for (path, reference, bytes) in chosen {
        kept.push(keep_chosen(path, reference, &bytes, request, store)?);
    }
    Ok(kept)
}

/// The folder the person chose, as the files the action takes: walked through their choice,
/// with every file the request asks for and what the folder left counted.
fn chosen_folder_files(
    store: &ContentStore,
    chooser: &dyn FilePicker,
    request: &FileRequest,
) -> Result<Vec<FileValue>, String> {
    let mut pick = PickRequest::directory(&request.title, "").thread_name("tilolang-choose-folder");
    if !request.accept.is_empty() {
        let mut filter = FileFilter::new(&filter_name(&request.accept));
        for media in &request.accept {
            filter = filter.mimetype(media);
        }
        pick = pick.filter(filter);
    }
    let opened = match wait(&chooser.open_handle(pick))? {
        OpenFileOutcome::Cancelled => return Ok(Vec::new()),
        OpenFileOutcome::Failed(why) => return Err(why),
        OpenFileOutcome::Opened(opened) => opened,
    };
    // The name of the folder in what the person chose: what opens a file inside it again.
    let Some(reference) = opened.reference().map(std::path::Path::to_path_buf) else {
        return Err("the folder you chose cannot be opened again here".to_owned());
    };
    let folder_name = opened.display_name().to_owned();
    let folder = opened.into_file().into_std();
    let mut kept = Vec::new();
    #[cfg(unix)]
    {
        let walked = walk_granted(
            chooser,
            &reference,
            folder,
            &request.accept,
            store.max_item_bytes(),
            |relative, bytes| {
                kept.push(keep_chosen(relative, None, &bytes, request, store)?);
                Ok(true)
            },
        )?;
        if kept.is_empty() {
            return Err(no_pictures(&folder_name, &walked));
        }
        Ok(kept)
    }
    #[cfg(not(unix))]
    {
        tilo_dialogs::portal::walk_chosen_folder(
            &folder,
            store.max_item_bytes(),
            |path, bytes| {
                let name = chosen_name(&path);
                let media = media_of_file(&name, &bytes);
                if accepts(&request.accept, &media, &name) {
                    kept.push(keep_chosen(path, None, &bytes, request, store)?);
                }
                Ok(())
            },
        )?;
        if kept.is_empty() {
            return Err(format!("No pictures in {folder_name}."));
        }
        Ok(kept)
    }
}

/// How a walk of a chosen folder left the files it did not hand on: ones of a kind the request
/// does not ask for, ones it could not name, open or read, and ones larger than the store keeps.
#[derive(Clone, Copy, Default)]
pub(crate) struct Walked {
    /// The files it handed `each`.
    pub kept: usize,
    /// Files of another kind, links and pipes: the person asked for files of the accepted types.
    pub skipped: usize,
    /// A file whose name is not text, or that could not be opened or read.
    pub unreadable: usize,
    /// A file larger than the store keeps one.
    pub too_large: usize,
}

/// Walk the chosen folder `root`, whose name in what the person chose is `reference`, handing
/// `each` every file `accept` takes, one at a time: the folder's names, kinds and sizes come from
/// its own descriptor, and each file and subfolder is opened by the session again
/// ([`FilePicker::reopen`]) — a sandboxed app opens no name inside a folder it was handed, and
/// the person's choice is the grant the session opens it under. A file is checked for its type
/// and size before it is opened, so a folder holding something else — a video, a link, a pipe,
/// a disk image — is walked and left, never read or waited on. `each` answers whether to go on:
/// `false` stops the walk, as the person stopping an import does. Iterative, so a deep folder is
/// walked without recursion.
///
/// # Errors
///
/// The folder itself cannot be read, or `each` says why it could not keep a file.
#[cfg(unix)]
pub(crate) fn walk_granted(
    chooser: &dyn FilePicker,
    reference: &std::path::Path,
    root: std::fs::File,
    accept: &[String],
    max_file: usize,
    mut each: impl FnMut(String, Vec<u8>) -> Result<bool, String>,
) -> Result<Walked, String> {
    use std::io::Read as _;
    use std::os::fd::AsRawFd as _;

    let mut walked = Walked::default();
    let mut folders = vec![(root, String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        let mut entries = tilo_dialogs::portal::chosen_folder_entries(folder.as_raw_fd())
            .map_err(|why| format!("the folder you chose cannot be read: {why}"))?;
        entries.sort_by(|one, two| one.name.cmp(&two.name));
        for entry in entries {
            let Some(name) = entry.name.to_str().map(str::to_owned) else {
                walked.unreadable = walked.unreadable.saturating_add(1);
                continue;
            };
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            match entry.kind {
                tilo_dialogs::portal::ChosenKind::Folder => {
                    let at = reference.join(&relative);
                    match open_granted(chooser, &at) {
                        Some(sub) => folders.push((sub.into_file().into_std(), relative)),
                        None => walked.unreadable = walked.unreadable.saturating_add(1),
                    }
                }
                tilo_dialogs::portal::ChosenKind::File => {
                    // What it is, by its name, before it is opened: a video beside the pictures
                    // is never read whole.
                    let media = media_of(&name);
                    if !accepts(accept, &media, &name) {
                        walked.skipped = walked.skipped.saturating_add(1);
                        continue;
                    }
                    let limit = u64::try_from(max_file).unwrap_or(u64::MAX);
                    if entry.size > limit {
                        walked.too_large = walked.too_large.saturating_add(1);
                        continue;
                    }
                    let at = reference.join(&relative);
                    let Some(opened) = open_granted(chooser, &at) else {
                        walked.unreadable = walked.unreadable.saturating_add(1);
                        continue;
                    };
                    let mut file = opened.into_file().into_std();
                    let mut bytes = Vec::new();
                    if (&mut file)
                        .take(limit.saturating_add(1))
                        .read_to_end(&mut bytes)
                        .is_err()
                    {
                        walked.unreadable = walked.unreadable.saturating_add(1);
                        continue;
                    }
                    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
                        walked.too_large = walked.too_large.saturating_add(1);
                        continue;
                    }
                    // A name can lie about what it holds: what it is, checked by its content.
                    let media = media_of_file(&name, &bytes);
                    if !accepts(accept, &media, &name) {
                        walked.skipped = walked.skipped.saturating_add(1);
                        continue;
                    }
                    walked.kept = walked.kept.saturating_add(1);
                    if !each(relative, bytes)? {
                        return Ok(walked);
                    }
                }
                tilo_dialogs::portal::ChosenKind::Other => {
                    walked.skipped = walked.skipped.saturating_add(1);
                }
            }
        }
    }
    Ok(walked)
}

/// The folder `reference` — what a `file.choose_folder` answered — opened again by the session
/// under the person's choice: what an import job walks. The folder itself is the grant; every
/// file in it is opened the same way, one at a time ([`walk_granted`]).
pub(crate) fn reopen_folder(
    chooser: &dyn FilePicker,
    reference: &std::path::Path,
) -> Result<OpenedFile, String> {
    match wait(&chooser.reopen(reference, false))? {
        OpenFileOutcome::Opened(opened) => Ok(opened),
        OpenFileOutcome::Failed(why) => Err(why),
        OpenFileOutcome::Cancelled => {
            Err("The folder you chose could not be opened again here".to_owned())
        }
    }
}

/// The file or folder `at` names, opened by the session under the person's choice: `None` when
/// the session did not open it, as one the choice does not reach or that is gone.
#[cfg(unix)]
fn open_granted(
    chooser: &dyn FilePicker,
    at: &std::path::Path,
) -> Option<tilo_dialogs::portal::OpenedFile> {
    match wait(&chooser.reopen(at, false)).ok()? {
        OpenFileOutcome::Opened(opened) => Some(opened),
        OpenFileOutcome::Failed(_) | OpenFileOutcome::Cancelled => None,
    }
}

/// Why a chosen folder became no photo: what it held that the walk left, named for the person.
#[cfg(unix)]
fn no_pictures(folder: &str, walked: &Walked) -> String {
    let folder = if folder.is_empty() {
        "the folder you chose"
    } else {
        folder
    };
    let too_large = if walked.too_large > 0 {
        format!(", {} too large", walked.too_large)
    } else {
        String::new()
    };
    format!(
        "No pictures in {folder}: {} skipped, {} unreadable{too_large}",
        walked.skipped, walked.unreadable
    )
}

/// The file's own name, without the folders it stands in.
fn chosen_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .map_or_else(|| path.to_owned(), str::to_owned)
}

/// One file the person chose, kept in the content store and read as the app's `File`: where it
/// stands in what they chose, what it is called there, and what reopens it.
///
/// # Errors
///
/// A file of a type the request does not accept, or content the store could not keep.
fn keep_chosen(
    path: String,
    reference: Option<std::path::PathBuf>,
    bytes: &[u8],
    request: &FileRequest,
    store: &ContentStore,
) -> Result<FileValue, String> {
    // Where the file stands in what the person chose: a path inside a folder they chose, or a
    // file they chose itself. Never a host path, which a sandboxed app has no way to use.
    let name = chosen_name(&path);
    let media = media_of_file(&name, bytes);
    if !accepts(&request.accept, &media, &name) {
        // The chooser filters by type; a host that answers another file anyhow is answered for
        // here, before anything is kept. Its size is no reason to refuse it: an app reads a file
        // of any size in pieces (`file.chunk`).
        return Err(format!("`{name}` is not a file this asks for"));
    }
    let hash = store
        .put(bytes)
        .map_err(|error| format!("`{name}` could not be kept: {error}"))?;
    // What reopens the file: the reference the chooser answered for a file the person chose
    // alone, or where it stands inside the folder they chose. A file the chooser opened for
    // writing is one the app saves back to; one it could only read is not.
    let editable = request.edit && reference.is_some();
    let place = reference.map_or(path, |reference| reference.to_string_lossy().into_owned());
    Ok(FileValue::new(
        name,
        media,
        i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        hash,
    )
    .with_path(place)
    .with_editable(editable))
}

/// The bytes of the file the chooser answered, read through the descriptor it opened, up to
/// `max_file` as the store keeps one, with what reopens the file and with its name.
fn read_opened(
    opened: OpenedFile,
    max_file: usize,
) -> Result<(String, Option<std::path::PathBuf>, Vec<u8>), String> {
    use std::io::Read as _;

    let name = opened.display_name().to_owned();
    let reference = opened.reference().map(std::path::Path::to_path_buf);
    let mut file = opened.into_file();
    let limit = u64::try_from(max_file).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    (&mut file)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("`{name}` could not be read: {error}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(format!(
            "`{name}` is larger than this device keeps one file"
        ));
    }
    Ok((name, reference, bytes))
}

/// Keep `bytes` in the content store as a file called `name`: what a program that holds bytes
/// makes of them, such as the files an archive a person chose holds, or a record's large value.
/// How large each may be is the runtime's to decide where it makes it (a file an action makes, an
/// archive it writes); the store keeps what it is handed.
///
/// # Errors
///
/// The store's failure.
pub fn keep(
    store: &ContentStore,
    name: &str,
    media: &str,
    bytes: &[u8],
) -> Result<FileValue, String> {
    let hash = store
        .put(bytes)
        .map_err(|error| format!("`{name}` could not be kept: {error}"))?;
    Ok(FileValue::new(
        name,
        media,
        i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        hash,
    ))
}

/// A preview of `file` no larger than `size` pixels a side, kept in the content store: what
/// `File.thumbnail` answers, generated once by the device's shared cache and byte for byte the
/// same on every call. `None` for a file that has no preview, which is no image (a badge is what
/// its list shows instead).
///
/// # Errors
///
/// Why there is no preview: a file that is not addressed content, or a preview that did not
/// encode or could not be kept.
pub fn thumbnail(
    store: &ContentStore,
    thumbnails: &thumbnail::ThumbnailService,
    file: &FileValue,
    size: u32,
) -> Result<Option<FileValue>, String> {
    let category = thumbnail::category_for_path(std::path::Path::new(&file.name));
    if !category.has_preview() {
        return Ok(None);
    }
    let edge = size.clamp(1, 4096);
    let dimension = thumbnail::ThumbSize::edge(edge);
    let Some(key) = thumbnail::ThumbKey::of_address(&file.hash, dimension) else {
        return Err(format!(
            "`{}` is not the address of content this device holds",
            file.name
        ));
    };
    let state = thumbnails.request(thumbnail::ThumbRequest::load(key, category, {
        let store = store.clone();
        let hash = file.hash.clone();
        move || store.read(&hash)
    }));
    let preview = match state {
        thumbnail::ThumbState::Ready(preview) => Some(preview),
        thumbnail::ThumbState::Badge(_) => None,
        thumbnail::ThumbState::Loading => {
            // The cache generates on its own workers; a preview is ready before the call
            // answers, as a file read is. One that never settles answers no preview.
            thumbnails.block_until_idle(Duration::from_secs(30));
            thumbnails
                .peek(&key)
                .and_then(|state| state.ready().cloned())
        }
    };
    let Some(preview) = preview else {
        return Ok(None);
    };
    let png = thumbnail::encode_png(&preview)
        .ok_or_else(|| format!("the preview of `{}` did not encode", file.name))?;
    let stem = std::path::Path::new(&file.name)
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("preview");
    keep(store, &format!("{stem}-{edge}.png"), "image/png", &png).map(Some)
}

/// A preview of the device file at `path`, no larger than `size` pixels a side, kept in the content
/// store: what `File.preview` answers, and how a folder of pictures lists with their previews
/// without the window reading every one. The device's shared cache keeps it under the file's path,
/// when it last changed and how large it is, so a file read again costs no decode.
///
/// # Errors
///
/// Why there is no preview: the file is gone or unreadable, or a preview that did not encode or
/// could not be kept.
pub fn preview(
    store: &ContentStore,
    thumbnails: &thumbnail::ThumbnailService,
    path: &std::path::Path,
    size: u32,
) -> Result<Option<FileValue>, String> {
    let category = thumbnail::category_for_path(path);
    if !category.has_preview() {
        return Ok(None);
    }
    let meta =
        std::fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !meta.is_file() {
        return Ok(None);
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let edge = size.clamp(1, 4096);
    let dimension = thumbnail::ThumbSize::edge(edge);
    let key = thumbnail::ThumbKey::of_path_meta(path, mtime, meta.len(), dimension);
    let state = thumbnails.request(thumbnail::ThumbRequest::file(
        key,
        category,
        path.to_path_buf(),
    ));
    let preview = match state {
        thumbnail::ThumbState::Ready(preview) => Some(preview),
        thumbnail::ThumbState::Badge(_) => None,
        thumbnail::ThumbState::Loading => {
            // The cache generates on its own workers; a preview is ready before the call answers,
            // as a file read is. One that never settles answers no preview.
            thumbnails.block_until_idle(Duration::from_secs(30));
            thumbnails
                .peek(&key)
                .and_then(|state| state.ready().cloned())
        }
    };
    let Some(preview) = preview else {
        return Ok(None);
    };
    let png = thumbnail::encode_png(&preview)
        .ok_or_else(|| format!("the preview of `{}` did not encode", path.display()))?;
    let stem = path
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("preview");
    keep(store, &format!("{stem}-{edge}.png"), "image/png", &png).map(Some)
}

/// Put `content` where the person says: what `file.save` runs, answering where it went or that
/// the chooser was closed.
///
/// # Errors
///
/// Why it was not written: the chooser refused, or the write failed.
pub fn save(
    chooser: &dyn FilePicker,
    request: &SaveRequest,
    content: &[u8],
) -> Result<Saved, String> {
    let title = format!("Save {}", request.name);
    // The confirm button reads Save, not the file's media type.
    let pick = PickRequest::save(&title, "", &request.name).thread_name("tilolang-save-file");
    match wait(&chooser.save_contents(pick, content.to_vec()))? {
        SaveOutcome::Saved { to, reference } => Ok(Saved::At { to, reference }),
        SaveOutcome::Cancelled => Ok(Saved::Cancelled),
        SaveOutcome::Failed(why) => Err(why),
    }
}

/// Write `bytes` over the file the person chose at `reference`, as saving a document back where it
/// was opened: the file is opened again for writing with the grant the choice made, written whole
/// and, where a host renames a save's file over it, replaced by it.
///
/// # Errors
///
/// Why it was not written: the reference is not a file this app was given to edit, it is gone, or
/// the write failed.
pub fn write_back(
    chooser: &dyn FilePicker,
    file: &FileValue,
    reference: &str,
    bytes: &[u8],
) -> Result<(), String> {
    if reference.trim().is_empty() {
        return Err(format!(
            "{} is not a file on this device: save it as a new file",
            file.name
        ));
    }
    let path = std::path::Path::new(reference);
    match wait(&chooser.reopen(path, true))? {
        OpenFileOutcome::Opened(opened) => {
            let mut held = opened.into_file();
            held.write_whole(bytes)
                .map_err(|error| format!("{} could not be saved: {error}", file.name))?;
            drop(held);
            wait(&chooser.commit_saved(path))?
                .map_err(|why| format!("{} could not be saved: {why}", file.name))
        }
        OpenFileOutcome::Cancelled => Err(format!(
            "{} could not be opened again to save it",
            file.name
        )),
        OpenFileOutcome::Failed(why) => Err(why),
    }
}

/// The name a chooser's filter shows for the types `accept` asks for.
fn filter_name(accept: &[String]) -> String {
    match accept.first().and_then(|media| media.split_once('/')) {
        Some(("image", _)) => "Images".to_owned(),
        Some(("text", _)) => "Text files".to_owned(),
        Some(("audio", _)) => "Audio".to_owned(),
        Some(("video", _)) => "Video".to_owned(),
        Some(_) => "Files".to_owned(),
        None => "Any file".to_owned(),
    }
}

/// How long a chooser may take before the answer is a failure: a person may look at their
/// files for a while, so it is generous, but a picker that never answers must not stop the
/// window for good.
const WAIT: Duration = Duration::from_secs(10 * 60);

/// The picker's answer, or why there is none.
fn wait<T>(answers: &std::sync::mpsc::Receiver<T>) -> Result<T, String> {
    answers
        .recv_timeout(WAIT)
        .map_err(|_| "the chooser did not answer".to_owned())
}

/// One entry of a folder, as `host.FileEntry` reads it.
pub use tilolang_tilo::runtime::files::{Entry, TrashEntry};

/// The entry `path` is, as `host.FileEntry` reads it: what its folder shows, its size, when its
/// content last changed, and whether its name is hidden.
fn entry(path: &std::path::Path) -> Result<Entry, String> {
    let meta = std::fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(described(
        name,
        path.to_string_lossy().into_owned(),
        Facts::of(&meta),
    ))
}

/// What an app's `File.list`, `File.stat`, `File.read` and `File.write` are told where the
/// session opened no chooser for it: the person's files are reached only through what they chose.
pub const NO_CHOSEN_FILES: &str =
    "nobody is at this computer to choose a folder for this app, so it reaches no files";

/// The file or folder at `path`, opened by the person's chooser: a reference the chooser answered
/// for this app, or a path inside a folder it answered. The chooser opens it only while the
/// person's grant to the app stands (a workspace's folder by the grant on its node), so nothing
/// else of this computer is reached, and a path it never answered is refused in its words. The
/// name is what the chooser calls it, which for a chosen folder is the folder's own name rather
/// than its reference.
fn chosen(
    chooser: &dyn FilePicker,
    path: &str,
    write: bool,
) -> Result<(std::fs::File, String), String> {
    match wait(&chooser.reopen(std::path::Path::new(path), write))? {
        OpenFileOutcome::Opened(opened) => {
            let name = opened.display_name().to_owned();
            Ok((opened.into_file().into_std(), name))
        }
        OpenFileOutcome::Failed(why) => Err(why),
        OpenFileOutcome::Cancelled => Err(format!("{path} was not opened")),
    }
}

/// Ask the person for a folder and answer the reference that reaches it again: what
/// `file.choose_folder` fills when the action takes the folder itself, and what `File.list`,
/// `File.read` and `File.watch` take. `None` when they dismissed the chooser.
///
/// # Errors
///
/// Why there is no folder: no chooser answers here, it refused, or it cannot name the folder
/// again.
pub fn choose_folder(
    chooser: &dyn FilePicker,
    request: &FileRequest,
) -> Result<Option<String>, String> {
    let pick = PickRequest::directory(&request.title, "").thread_name("tilolang-choose-folder");
    match wait(&chooser.open_handle(pick))? {
        OpenFileOutcome::Cancelled => Ok(None),
        OpenFileOutcome::Failed(why) => Err(why),
        OpenFileOutcome::Opened(opened) => opened
            .reference()
            .map(|reference| Some(reference.to_string_lossy().into_owned()))
            .ok_or_else(|| "the folder you chose cannot be opened again here".to_owned()),
    }
}

/// What a folder says of one of its entries.
#[derive(Clone, Copy)]
struct Facts {
    folder: bool,
    size: u64,
    /// When its content last changed, in Unix seconds.
    modified: i64,
}

impl Facts {
    fn of(meta: &std::fs::Metadata) -> Self {
        Self {
            folder: meta.is_dir(),
            size: meta.len(),
            modified: meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| {
                    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
                }),
        }
    }
}

/// The entry named `name` at `path`, as `facts` describe it.
fn described(name: String, path: String, facts: Facts) -> Entry {
    Entry {
        hidden: name.starts_with('.'),
        name,
        path,
        folder: facts.folder,
        size: if facts.folder {
            0
        } else {
            i64::try_from(facts.size).unwrap_or(i64::MAX)
        },
        modified: facts.modified,
    }
}

/// The last name of `path`, and the path of the folder it stands in.
fn split(path: &str) -> Option<(&str, &str)> {
    let path = path.trim_end_matches('/');
    let (folder, name) = path.rsplit_once('/')?;
    (!name.is_empty() && !folder.is_empty()).then_some((folder, name))
}

/// The entries of the folder `path` the person chose for the app, or of a folder inside it: what
/// `File.list` reads, in the order the disk answers. Each entry's path is the folder's own path
/// with its name after it, which the chooser opens again.
///
/// # Errors
///
/// The person never chose it for the app (or took the choice back), it is not a folder, or it is
/// gone.
pub fn list(chooser: &dyn FilePicker, path: &str) -> Result<Vec<Entry>, String> {
    let (folder, _) = chosen(chooser, path, false)?;
    let base = path.trim_end_matches('/');
    let mut entries = Vec::new();
    for (name, facts) in folder_entries(&folder, path)? {
        let at = format!("{base}/{name}");
        entries.push(described(name, at, facts));
    }
    Ok(entries)
}

/// The entries of the open folder `folder`, read through its descriptor: the app's sandbox has no
/// path to it, and nothing beneath it is opened to read them.
#[cfg(unix)]
fn folder_entries(folder: &std::fs::File, path: &str) -> Result<Vec<(String, Facts)>, String> {
    use std::os::fd::AsRawFd as _;
    if !folder
        .metadata()
        .map_err(|error| format!("{path}: {error}"))?
        .is_dir()
    {
        return Err(format!("{path} is not a folder"));
    }
    Ok(
        tilo_dialogs::portal::chosen_folder_entries(folder.as_raw_fd())?
            .into_iter()
            .map(|entry| {
                let facts = Facts {
                    folder: entry.kind == tilo_dialogs::portal::ChosenKind::Folder,
                    size: entry.size,
                    modified: entry.modified,
                };
                (entry.name.to_string_lossy().into_owned(), facts)
            })
            .collect(),
    )
}

#[cfg(not(unix))]
fn folder_entries(_folder: &std::fs::File, path: &str) -> Result<Vec<(String, Facts)>, String> {
    Err(format!(
        "{path}: a chosen folder is listed only on Linux and macOS"
    ))
}

/// The entry `path` is, or none when nothing is there: the folder the person chose for the app,
/// or anything inside it.
///
/// # Errors
///
/// The person never chose it, or the folder it stands in, for the app.
pub fn stat(chooser: &dyn FilePicker, path: &str) -> Result<Option<Entry>, String> {
    if let Some((folder, name)) = split(path)
        && let Ok(listed) = list(chooser, folder)
    {
        return Ok(listed.into_iter().find(|entry| entry.name == name));
    }
    // The folder the person chose itself: the folder it stands in was never theirs to give, and
    // the chooser names it as the person knows it (a workspace folder by its name, not its id).
    let (opened, name) = chosen(chooser, path, false)?;
    let meta = opened
        .metadata()
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(Some(described(name, path.to_owned(), Facts::of(&meta))))
}

/// The bytes of the file `path`, one the person chose for the app or one inside a folder they
/// chose: what `File.read` reads.
///
/// # Errors
///
/// The person never chose it for the app, it is a folder, or it is gone.
pub fn read_bytes(chooser: &dyn FilePicker, path: &str) -> Result<Vec<u8>, String> {
    let (mut file, _) = chosen(chooser, path, false)?;
    if file.metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(format!("{path} is a folder"));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(bytes)
}

/// Make the folder `path`, answering the entry it made.
///
/// # Errors
///
/// Why it cannot be made (it exists, its parent is not there, the name is empty).
pub fn mkdir(path: &str) -> Result<Entry, String> {
    let path = std::path::PathBuf::from(path);
    std::fs::create_dir(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    entry(&path)
}

/// Write `bytes` as the new file `path`, in a folder the person chose for the app to change:
/// what `File.write` writes, answering the entry it made.
///
/// # Errors
///
/// It exists, the person never chose its folder for the app to change, or the folder is gone.
pub fn write(chooser: &dyn FilePicker, path: &str, bytes: &[u8]) -> Result<Entry, String> {
    use std::io::Write as _;
    if stat(chooser, path)?.is_some() {
        return Err(format!("{path} already exists"));
    }
    let (mut file, _) = chosen(chooser, path, true)?;
    file.write_all(bytes)
        .map_err(|error| format!("{path}: {error}"))?;
    drop(file);
    stat(chooser, path)?.ok_or_else(|| format!("{path} was not written"))
}

/// Pack `paths`, each with its name and everything in it, into the new archive `to`: what
/// `File.compress` does. The name says the format: `.zip` or `.tar.zst`.
///
/// # Errors
///
/// Why it cannot be packed (the name is taken or names no format, a path cannot be read).
pub fn compress(paths: &[String], to: &str) -> Result<i64, String> {
    if paths.is_empty() {
        return Err("choose an entry to compress".to_owned());
    }
    let to = std::path::PathBuf::from(to);
    let named = to.to_string_lossy().to_ascii_lowercase();
    let packing = if std::path::Path::new(&named)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
    {
        tilo_archive::Packing::Zip
    } else if named.ends_with(".tar.zst") {
        tilo_archive::Packing::TarZst
    } else {
        return Err("name the archive `.zip` or `.tar.zst`".to_owned());
    };
    let sources: Vec<std::path::PathBuf> = paths.iter().map(std::path::PathBuf::from).collect();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&to)
        .map_err(|error| format!("{}: {error}", to.display()))?;
    match tilo_archive::create(&sources, file, packing, &()) {
        Ok(_) => Ok(i64::try_from(sources.len()).unwrap_or(i64::MAX)),
        Err(error) => {
            // A half-written archive is no archive: the caller sees the refusal, not a file.
            let _ = std::fs::remove_file(&to);
            Err(format!("{}: {error}", to.display()))
        }
    }
}

/// Extract the archive `from` into the new folder `to`: what `File.extract` does. Nothing is
/// written outside `to`, and an entry that would be is refused whole.
///
/// # Errors
///
/// Why it cannot be extracted (the folder is taken, the archive cannot be made one).
pub fn extract(from: &str, to: &str) -> Result<i64, String> {
    let from = std::path::PathBuf::from(from);
    let to = std::path::PathBuf::from(to);
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    std::fs::create_dir(&to).map_err(|error| format!("{}: {error}", to.display()))?;
    match tilo_archive::extract_into(&from, &to, &()) {
        Ok(done) => {
            let entries = done.files.saturating_add(done.directories);
            Ok(i64::try_from(entries).unwrap_or(i64::MAX))
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&to);
            Err(format!("{}: {error}", from.display()))
        }
    }
}

/// Rename the entry at `path` to `name` in its own folder.
///
/// # Errors
///
/// Why it cannot be renamed (the name is taken, it has no folder, it is gone).
pub fn rename(path: &str, name: &str) -> Result<Entry, String> {
    let path = std::path::PathBuf::from(path);
    let folder = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    let to = folder.join(name);
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    std::fs::rename(&path, &to).map_err(|error| format!("{}: {error}", path.display()))?;
    entry(&to)
}

/// The entry at `path` moved into `folder`, or copied there when `copy` is set.
fn place(path: &str, folder: &str, copy: bool) -> Result<Entry, String> {
    let from = std::path::PathBuf::from(path);
    let folder = std::path::PathBuf::from(folder);
    let name = from
        .file_name()
        .ok_or_else(|| format!("{} has no name", from.display()))?
        .to_owned();
    let to = folder.join(name);
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    if copy {
        copy_tree(&from, &to)?;
    } else if std::fs::rename(&from, &to).is_err() {
        // Across devices a move is a copy and a removal of what it left.
        copy_tree(&from, &to)?;
        remove_tree(&from)?;
    }
    entry(&to)
}

/// Copy the file or folder at `from` to `to`, which must not exist.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    copy_tree_told(from, to, &mut |_| true)
}

/// What [`copy_tree_told`] says when the one it tells asked it to stop.
pub(crate) const STOPPED: &str = "stopped";

/// How much a copy reads and writes at a time between telling how far it has got.
const COPY_CHUNK: usize = 1 << 20;

/// Copy the file or folder at `from` to `to`, which must not exist, telling `copied` each run of
/// bytes it wrote. `copied` answers whether to go on: when it says no the copy stops between
/// chunks with [`STOPPED`], leaving what it wrote so far for the caller to take away.
pub(crate) fn copy_tree_told(
    from: &std::path::Path,
    to: &std::path::Path,
    copied: &mut dyn FnMut(u64) -> bool,
) -> Result<(), String> {
    let meta = from
        .symlink_metadata()
        .map_err(|error| format!("{}: {error}", from.display()))?;
    if meta.is_dir() {
        std::fs::create_dir(to).map_err(|error| format!("{}: {error}", to.display()))?;
        let reading =
            std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))?;
        for item in reading {
            let item = item.map_err(|error| format!("{}: {error}", from.display()))?;
            copy_tree_told(&item.path(), &to.join(item.file_name()), copied)?;
        }
        Ok(())
    } else if meta.file_type().is_symlink() {
        let target =
            std::fs::read_link(from).map_err(|error| format!("{}: {error}", from.display()))?;
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(target, to);
        // Windows links a folder and a file each its own way: the link points as the original did.
        #[cfg(windows)]
        let linked = if std::fs::metadata(from).is_ok_and(|meta| meta.is_dir()) {
            std::os::windows::fs::symlink_dir(target, to)
        } else {
            std::os::windows::fs::symlink_file(target, to)
        };
        linked.map_err(|error| format!("{}: {error}", to.display()))
    } else {
        copy_file_told(from, to, meta.permissions(), copied)
    }
}

/// Copy one file's bytes a chunk at a time, telling `copied` after each.
fn copy_file_told(
    from: &std::path::Path,
    to: &std::path::Path,
    permissions: std::fs::Permissions,
    copied: &mut dyn FnMut(u64) -> bool,
) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut source =
        std::fs::File::open(from).map_err(|error| format!("{}: {error}", from.display()))?;
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|error| format!("{}: {error}", to.display()))?;
    let mut chunk = vec![0_u8; COPY_CHUNK];
    loop {
        let read = match source.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("{}: {error}", from.display())),
        };
        target
            .write_all(chunk.get(..read).unwrap_or_default())
            .map_err(|error| format!("{}: {error}", to.display()))?;
        if !copied(read as u64) {
            return Err(STOPPED.to_owned());
        }
    }
    target
        .set_permissions(permissions)
        .map_err(|error| format!("{}: {error}", to.display()))
}

/// Remove the file or folder at `path` for good.
pub(crate) fn remove_tree(path: &std::path::Path) -> Result<(), String> {
    let meta = path
        .symlink_metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(|error| format!("{}: {error}", path.display()))
}

/// Move the entry at `path` into `folder`.
///
/// # Errors
///
/// Why it cannot be moved (a name is taken, the folder is gone).
pub fn move_entry(path: &str, folder: &str) -> Result<Entry, String> {
    place(path, folder, false)
}

/// Copy the entry at `path` into `folder`, folder and all.
///
/// # Errors
///
/// Why it cannot be copied (a name is taken, the folder is gone).
pub fn copy(path: &str, folder: &str) -> Result<Entry, String> {
    place(path, folder, true)
}

/// Copy the entry at `path` to `to`, a path named whole: what `File.copy_to` does, so a paste
/// beside an entry whose name is taken keeps both.
///
/// # Errors
///
/// Why it cannot be copied (the name is taken, the folder is gone).
pub fn copy_to(path: &str, to: &str) -> Result<Entry, String> {
    let from = std::path::PathBuf::from(path);
    let to = std::path::PathBuf::from(to);
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    copy_tree(&from, &to)?;
    entry(&to)
}

/// Remove the entry at `path` for good, answering whether anything was there.
///
/// # Errors
///
/// Why it cannot be removed (it is in use, its parent is not writable).
pub fn remove(path: &str) -> Result<bool, String> {
    let path = std::path::PathBuf::from(path);
    match path.symlink_metadata() {
        Ok(_) => {
            remove_tree(&path)?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// This device's trash: the folders its files and their receipts stand in.
fn trash_dirs() -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|data| !data.is_empty())
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "this device has no data folder".to_owned())?;
    let root = data.join("Trash");
    let files = root.join("files");
    let info = root.join("info");
    for folder in [&files, &info] {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    Ok((files, info))
}

/// The date the freedesktop trash writes: the instant as `YYYY-MM-DDThh:mm:ss`, in UTC.
fn trash_date(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The days since 1970-01-01 as a calendar date (Howard Hinnant's civil calendar).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe
        .saturating_sub(doe / 1460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096))
        / 365;
    let y = yoe.saturating_add(era.saturating_mul(400));
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let d = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let m = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    (y.saturating_add(i64::from(m <= 2)), m, d)
}

/// The days since 1970-01-01 of a calendar date, as [`civil_from_days`] reads back.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y.saturating_sub(1) } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 {
        m.saturating_sub(3)
    } else {
        m.saturating_add(9)
    };
    let doy = (mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(d)
        .saturating_sub(1);
    let doe = yoe
        .saturating_mul(365)
        .saturating_add(yoe / 4)
        .saturating_sub(yoe / 100)
        .saturating_add(doy);
    era.saturating_mul(146_097)
        .saturating_add(doe)
        .saturating_sub(719_468)
}

/// Percent-encode a path as the freedesktop trash's `Path=` holds it.
fn trash_escape(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The byte a hex digit `digit` names, when it is one.
fn hex_digit(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|digit| u8::try_from(digit).ok())
}

/// The byte a percent-escaped pair `high` and `low` names, when both are hex digits.
fn hex_byte(high: u8, low: u8) -> Option<u8> {
    let high = hex_digit(high)?;
    let low = hex_digit(low)?;
    high.checked_mul(16).and_then(|high| high.checked_add(low))
}

/// Percent-decode the trash's `Path=`.
fn trash_unescape(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            // The byte the two digits after the `%` name, when both are there and are digits.
            let pair = bytes.get(at.saturating_add(1)..at.saturating_add(3));
            let decoded = pair.and_then(|pair| {
                let high = *pair.first()?;
                let low = *pair.get(1)?;
                hex_byte(high, low)
            });
            if let Some(decoded) = decoded {
                out.push(decoded);
                at = at.saturating_add(3);
                continue;
            }
        }
        out.push(byte);
        at = at.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The instant a trash receipt says the entry was deleted at, as seconds since the epoch; 0
/// when the receipt says nothing this reads.
fn deleted_at(receipt: &str) -> i64 {
    let Some(stamp) = receipt
        .lines()
        .find_map(|line| line.strip_prefix("DeletionDate="))
        .map(str::trim)
    else {
        return 0;
    };
    let Some((date, time)) = stamp.split_once('T') else {
        return 0;
    };
    let mut parts = date.split('-').map(str::parse::<i64>);
    let (Some(Ok(y)), Some(Ok(m)), Some(Ok(d))) = (parts.next(), parts.next(), parts.next()) else {
        return 0;
    };
    let mut clock = time.split(':').map(str::parse::<i64>);
    let (Some(Ok(hours)), Some(Ok(minutes)), Some(Ok(seconds))) =
        (clock.next(), clock.next(), clock.next())
    else {
        return 0;
    };
    days_from_civil(y, m, d)
        .saturating_mul(86_400)
        .saturating_add(hours.saturating_mul(3600))
        .saturating_add(minutes.saturating_mul(60))
        .saturating_add(seconds)
}

/// The receipt of the trashed entry `name`: where it came from and when.
fn receipt(info: &std::path::Path, name: &str) -> Option<(String, i64)> {
    let text = std::fs::read_to_string(info.join(format!("{name}.trashinfo"))).ok()?;
    let original = text
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .map(trash_unescape)?;
    Some((original, deleted_at(&text)))
}

/// The trashed entry `name` in `files`, `info` beside it.
fn trash_entry(files: &std::path::Path, info: &std::path::Path, name: &str) -> Option<TrashEntry> {
    let path = files.join(name);
    if path.symlink_metadata().is_err() {
        return None;
    }
    let (original, deleted) = receipt(info, name).unwrap_or_default();
    Some(TrashEntry {
        name: name.to_owned(),
        path: path.to_string_lossy().into_owned(),
        original,
        deleted,
    })
}

/// Put the entry at `path` in this device's trash, answering where it went.
///
/// # Errors
///
/// Why it cannot be trashed (it is gone, the trash cannot be reached, its receipt cannot be
/// written).
pub fn trash(path: &str) -> Result<TrashEntry, String> {
    let from = std::path::PathBuf::from(path);
    let name = from
        .file_name()
        .ok_or_else(|| format!("{} has no name", from.display()))?
        .to_string_lossy()
        .into_owned();
    let (files, info) = trash_dirs()?;
    let mut candidate = name.clone();
    let mut suffix = 1_u32;
    while files.join(&candidate).symlink_metadata().is_ok()
        || info.join(format!("{candidate}.trashinfo")).exists()
    {
        candidate = format!("{name}.{suffix}");
        suffix = suffix.saturating_add(1);
    }
    let original = from.to_string_lossy().into_owned();
    // The receipt is written before the entry moves, so an entry is never in the trash without
    // the place to put it back.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        });
    std::fs::write(
        info.join(format!("{candidate}.trashinfo")),
        format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            trash_escape(&original),
            trash_date(now)
        ),
    )
    .map_err(|error| error.to_string())?;
    if std::fs::rename(&from, files.join(&candidate)).is_err() {
        copy_tree(&from, &files.join(&candidate))?;
        remove_tree(&from)?;
    }
    Ok(TrashEntry {
        name: candidate.clone(),
        path: files.join(&candidate).to_string_lossy().into_owned(),
        original,
        deleted: now,
    })
}

/// What this device's trash holds, newest first.
///
/// # Errors
///
/// Why it cannot be read.
pub fn trash_entries() -> Result<Vec<TrashEntry>, String> {
    let (files, info) = trash_dirs()?;
    let reading =
        std::fs::read_dir(&info).map_err(|error| format!("{}: {error}", info.display()))?;
    let mut entries = Vec::new();
    for item in reading {
        let Ok(item) = item else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        let Some(name) = name.strip_suffix(".trashinfo") else {
            continue;
        };
        if let Some(entry) = trash_entry(&files, &info, name) {
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| a.name.cmp(&b.name)));
    Ok(entries)
}

/// Empties this device's trash for good: every entry it holds, and the receipt that would put it
/// back. What it removes nothing brings back. Answers how many entries it emptied.
///
/// # Errors
///
/// Why the trash cannot be read, or one of its entries cannot be removed.
pub fn empty_trash() -> Result<usize, String> {
    let (files, info) = trash_dirs()?;
    let emptied = trash_entries()?;
    for entry in &emptied {
        remove(&entry.path)?;
        let receipt = info.join(format!("{}.trashinfo", entry.name));
        if receipt.exists() {
            remove(&receipt.to_string_lossy())?;
        }
    }
    // A file the trash keeps with no receipt is emptied too: it is nothing a person can restore.
    if let Ok(reading) = std::fs::read_dir(&files) {
        for item in reading.flatten() {
            let left = &item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if !info.join(format!("{name}.trashinfo")).exists() {
                remove(&left.to_string_lossy())?;
            }
        }
    }
    Ok(emptied.len())
}

/// Restore the trashed entry `name` to where it came from, answering the entry it made there.
///
/// # Errors
///
/// Why it cannot be restored (it is gone, where it stood is taken, its receipt is unreadable).
pub fn restore(name: &str) -> Result<Entry, String> {
    let (files, info) = trash_dirs()?;
    let name = name.strip_suffix(".trashinfo").unwrap_or(name);
    let (original, _) =
        receipt(&info, name).ok_or_else(|| format!("{name} is not in this device's trash"))?;
    let to = std::path::PathBuf::from(&original);
    if to.symlink_metadata().is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    let from = files.join(name);
    if std::fs::rename(&from, &to).is_err() {
        copy_tree(&from, &to)?;
        remove_tree(&from)?;
    }
    let _ = std::fs::remove_file(info.join(format!("{name}.trashinfo")));
    entry(&to)
}

/// The folders this instance watches, and the action each runs when one changes.
///
/// A watch is the platform's own: `inotify` on Linux, `FSEvents` on macOS and
/// `ReadDirectoryChangesW` on Windows, through `notify`; a mount whose entries change without
/// passing through this kernel (FUSE, NFS, SMB) is polled, and so is a folder whose watcher cannot
/// be made. Every folder of a kind shares one platform watcher, and every watch shares one settle
/// thread: a workspace with hundreds of watched folders keeps a thread or two, not one a folder.
/// The settle thread folds the several events one change makes into one announcement, waking the
/// host at the earliest watch whose burst has ended, and the frame that follows runs its action.
/// Nothing is polled or woken while nothing changes, and the thread ends with the registry.
pub struct Watches {
    inner: std::sync::Arc<std::sync::Mutex<Inner>>,
    /// What wakes the host when a watched folder changes.
    wake: tilolang_tilo::background::Waker,
}

#[derive(Default)]
struct Inner {
    next: u64,
    /// Every watch, by its id.
    watches: std::collections::BTreeMap<u64, Watched>,
    /// The watches on each folder: one platform watch stands for all of them.
    folders: std::collections::HashMap<std::path::PathBuf, FolderWatch>,
    /// The platform's own watcher, made when a folder first needs one, and the poll for a mount
    /// whose entries change without passing through this kernel or a folder it cannot watch:
    /// one instance of each watches every folder of its kind.
    native: Option<notify::RecommendedWatcher>,
    poll: Option<notify::PollWatcher>,
    /// Where the watchers' threads tell the settle thread what changed, made with the first
    /// watch and closed when the registry goes.
    events: Option<std::sync::mpsc::Sender<Settled>>,
}

/// A folder the platform watches, and the watches standing on it.
struct FolderWatch {
    /// The watches on it, by id.
    ids: Vec<u64>,
    /// The platform polls it: the native watcher cannot see every change there.
    polled: bool,
}

/// What a watcher's thread tells the settle thread: one folder's event, or the registry going.
enum Settled {
    Changed(std::path::PathBuf),
    Stop,
}

/// The registry's state, read even if a thread panicked while holding it: a watch that failed
/// somewhere else must not make every later read fail.
fn locked<T>(inner: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Watched {
    /// The action run when it changes, by its name in the package.
    run: String,
    /// The member it runs for.
    actor: String,
    /// The folder it watches.
    folder: std::path::PathBuf,
    /// Set by the settle thread when the folder changed, and taken by the frame that runs the
    /// action.
    changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When the current burst of its folder's events ends: the settle thread announces the
    /// change then, and waits for the earliest of these.
    due: Option<std::time::Instant>,
}

impl Watches {
    /// Watches waking `wake` when a folder they watch changes.
    #[must_use]
    pub fn new(wake: tilolang_tilo::background::Waker) -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(Inner::default())),
            wake,
        }
    }

    /// Watch `path` for the action `run`, run as `actor`, and answer the token that names the
    /// watch.
    ///
    /// # Errors
    ///
    /// Why it cannot be watched (it is not a folder, the sandbox refuses it, no watcher can be
    /// made for it).
    pub fn watch(&self, path: &str, run: &str, actor: &str) -> Result<String, String> {
        let folder = std::path::PathBuf::from(path);
        let meta = std::fs::metadata(&folder).map_err(|error| format!("{path}: {error}"))?;
        if !meta.is_dir() {
            return Err(format!("{path} is not a folder"));
        }
        let mut inner = locked(&self.inner);
        // The settle thread and the platform's watchers are made once, by the first watch that
        // needs them: a workspace with many watched folders keeps a thread or two, never one a
        // folder.
        if inner.events.is_none() {
            let (events, settled) = std::sync::mpsc::channel::<Settled>();
            let settling = std::sync::Arc::clone(&self.inner);
            let settle_wake = std::sync::Arc::clone(&self.wake);
            std::thread::Builder::new()
                .name("tilolang-watch-settle".to_owned())
                .spawn(move || settle(&settled, &settling, &*settle_wake))
                .map_err(|error| format!("no thread settles watched folders: {error}"))?;
            inner.events = Some(events);
        }
        let events = inner
            .events
            .as_ref()
            .ok_or_else(|| "the settle thread is not running".to_owned())?
            .clone();
        // One platform watch per folder; a second watch on it joins the first.
        if !inner.folders.contains_key(&folder) {
            let polled = !tilo_files::native::watch_sees_every_change(&folder);
            watch_folder(&mut inner, &folder, polled, events)?;
            inner.folders.insert(
                folder.clone(),
                FolderWatch {
                    ids: Vec::new(),
                    polled,
                },
            );
        }
        inner.next = inner.next.saturating_add(1);
        let id = inner.next;
        if let Some(on) = inner.folders.get_mut(&folder) {
            on.ids.push(id);
        }
        inner.watches.insert(
            id,
            Watched {
                run: run.to_owned(),
                actor: actor.to_owned(),
                folder,
                changed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                due: None,
            },
        );
        drop(inner);
        Ok(format!("watch-{id}"))
    }

    /// Stop the watch `token` names.
    pub fn unwatch(&self, token: &str) {
        let Some(id) = token.strip_prefix("watch-") else {
            return;
        };
        let Some(id) = tilo_failure::ignored!(
            "a token no watch of this registry made names no watch",
            id.parse::<u64>().ok()
        ) else {
            return;
        };
        let mut inner = locked(&self.inner);
        let Some(watched) = inner.watches.remove(&id) else {
            return;
        };
        let empty = match inner.folders.get_mut(&watched.folder) {
            Some(on) => {
                on.ids.retain(|held| *held != id);
                on.ids.is_empty()
            }
            None => false,
        };
        if empty && let Some(on) = inner.folders.remove(&watched.folder) {
            // The last watch on the folder goes: the platform watch goes with it.
            if on.polled {
                if let Some(watcher) = inner.poll.as_mut() {
                    let _ = watcher.unwatch(&watched.folder);
                }
            } else if let Some(watcher) = inner.native.as_mut() {
                let _ = watcher.unwatch(&watched.folder);
            }
        }
        drop(inner);
    }

    /// Whether anything is watched.
    #[must_use]
    pub fn watching(&self) -> bool {
        let inner = locked(&self.inner);
        let watching = !inner.watches.is_empty();
        drop(inner);
        watching
    }

    /// The watches whose folder changed since they last ran, each with the action to run and the
    /// member it runs for, their changes taken up to now.
    #[must_use]
    pub fn take_changed(&self) -> Vec<(String, String)> {
        let inner = locked(&self.inner);
        let mut due = Vec::new();
        for watched in inner.watches.values() {
            if watched
                .changed
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                due.push((watched.run.clone(), watched.actor.clone()));
            }
        }
        drop(inner);
        due
    }
}

impl Drop for Watches {
    fn drop(&mut self) {
        // The settle thread holds the registry's state alive; tell it to end, and the platform
        // watchers go with it.
        let inner = locked(&self.inner);
        let events = inner.events.clone();
        drop(inner);
        if let Some(events) = events {
            let _ = events.send(Settled::Stop);
        }
    }
}

/// How long one change's events are folded together: a write alerts the platform's watcher as
/// the entry it made and the bytes written into it, and a copy alerts it entry by entry. The
/// action that follows reads the folder as it is now, so the events of one burst are one run.
const WATCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(100);

/// Announce every watch whose burst has ended, once each, and wake the host: the frame that
/// follows runs each watch's action.
fn announce_due(inner: &std::sync::Mutex<Inner>, wake: &(dyn Fn() + Send + Sync)) {
    let now = std::time::Instant::now();
    let mut announced = false;
    {
        let mut inner = locked(inner);
        for watched in inner.watches.values_mut() {
            if watched.due.is_some_and(|due| due <= now) {
                watched.due = None;
                watched
                    .changed
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                announced = true;
            }
        }
        drop(inner);
    }
    if announced {
        wake();
    }
}

/// Settle every watch's events on one thread for the whole registry. Each arrival pushes its
/// folder's watches to the end of that burst; the loop then sleeps until the earliest of them,
/// announces the watches whose burst has ended, and sleeps again. A folder's write is one
/// change however many events it makes, and an event after the burst is a change of its own.
/// The loop ends when the registry goes.
fn settle(
    events: &std::sync::mpsc::Receiver<Settled>,
    inner: &std::sync::Arc<std::sync::Mutex<Inner>>,
    wake: &(dyn Fn() + Send + Sync),
) {
    loop {
        let earliest = {
            let inner = locked(inner);
            let earliest = inner
                .watches
                .values()
                .filter_map(|watched| watched.due)
                .min();
            drop(inner);
            earliest
        };
        let settled = if let Some(due) = earliest {
            let wait = due.saturating_duration_since(std::time::Instant::now());
            if wait.is_zero() {
                announce_due(inner, wake);
                continue;
            }
            match events.recv_timeout(wait) {
                Ok(settled) => settled,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    announce_due(inner, wake);
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match events.recv() {
                Ok(settled) => settled,
                Err(_) => return,
            }
        };
        match settled {
            Settled::Changed(path) => {
                let now = std::time::Instant::now();
                let mut inner = locked(inner);
                let Inner {
                    folders, watches, ..
                } = &mut *inner;
                // The folder an event is in: its own directory, or the folder the platform
                // names as changed.
                let mut due: Vec<u64> = Vec::new();
                for folder in [path.parent(), Some(path.as_path())].into_iter().flatten() {
                    if let Some(on) = folders.get(folder) {
                        due.extend(on.ids.iter().copied());
                    }
                }
                for id in due {
                    if let Some(watched) = watches.get_mut(&id) {
                        watched.due = Some(now.checked_add(WATCH_DEBOUNCE).unwrap_or(now));
                    }
                }
                drop(inner);
            }
            Settled::Stop => return,
        }
    }
}

/// Watch `folder` through the registry's shared watcher of its kind, making that watcher when
/// the first folder needs it: every folder of a kind goes through one platform instance.
fn watch_folder(
    inner: &mut Inner,
    folder: &std::path::Path,
    polled: bool,
    events: std::sync::mpsc::Sender<Settled>,
) -> Result<(), String> {
    // A read of an entry's metadata is not a change of the folder's listing.
    let handler = move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if matches!(event.kind, notify::EventKind::Access(_)) {
            return;
        }
        for path in event.paths {
            if events.send(Settled::Changed(path)).is_err() {
                return;
            }
        }
    };
    if polled {
        if inner.poll.is_none() {
            let poll = notify::PollWatcher::new(
                handler,
                notify::Config::default().with_poll_interval(std::time::Duration::from_secs(2)),
            )
            .map_err(|error| error.to_string())?;
            inner.poll = Some(poll);
        }
        inner
            .poll
            .as_mut()
            .ok_or_else(|| "the poll watcher is not running".to_owned())?
            .watch(folder, notify::RecursiveMode::NonRecursive)
            .map_err(|error| error.to_string())
    } else {
        if inner.native.is_none() {
            let native = notify::recommended_watcher(handler).map_err(|error| error.to_string())?;
            inner.native = Some(native);
        }
        inner
            .native
            .as_mut()
            .ok_or_else(|| "the platform's watcher is not running".to_owned())?
            .watch(folder, notify::RecursiveMode::NonRecursive)
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use tilo_dialogs::portal::{
        LaunchChannel, LaunchRequest, MultiChannel, OpenFileChannel, PickRequest, PortalChannel,
    };

    use super::*;

    /// A channel nothing will answer: the requests a test never makes.
    fn unanswered<T>() -> std::sync::mpsc::Receiver<T> {
        std::sync::mpsc::channel().1
    }

    #[test]
    fn a_choosers_filter_is_named_for_what_it_offers() {
        assert_eq!(filter_name(&[]), "Any file");
        assert_eq!(filter_name(&["image/png".to_owned()]), "Images");
        assert_eq!(filter_name(&["text/markdown".to_owned()]), "Text files");
        assert_eq!(filter_name(&["application/pdf".to_owned()]), "Files");
    }

    /// A chooser that answers with files on disk, at the descriptors a real chooser opens: the
    /// person picking a file, several, or a folder, without a desktop.
    struct Picks {
        root: tempfile::TempDir,
        /// The files in the root, by their path inside it.
        files: Vec<(&'static str, &'static [u8])>,
        asked: std::sync::Mutex<Option<PickRequest>>,
    }

    impl Picks {
        fn new(name: &'static str, bytes: &'static [u8]) -> Self {
            Self::several(vec![(name, bytes)])
        }

        fn several(files: Vec<(&'static str, &'static [u8])>) -> Self {
            let root = tempfile::tempdir().expect("a folder to choose from");
            for (name, bytes) in &files {
                let path = root.path().join(name);
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).expect("the file's folder");
                }
                std::fs::write(path, bytes).expect("the file a person might choose");
            }
            Self {
                root,
                files,
                asked: std::sync::Mutex::new(None),
            }
        }

        fn path(&self, name: &str) -> std::path::PathBuf {
            self.root.path().join(name)
        }
    }

    impl FilePicker for Picks {
        fn pick(&self, _: PickRequest) -> PortalChannel {
            unanswered()
        }

        fn pick_multiple(&self, request: PickRequest) -> MultiChannel {
            *self.asked.lock().unwrap() = Some(request);
            let (sender, receiver) = std::sync::mpsc::channel();
            let paths = self.files.iter().map(|(name, _)| self.path(name)).collect();
            let _ = sender.send(MultiOutcome::Selected(paths));
            receiver
        }

        fn open_handle(&self, request: PickRequest) -> OpenFileChannel {
            *self.asked.lock().unwrap() = Some(request.clone());
            let (sender, receiver) = std::sync::mpsc::channel();
            let answered = if request.is_directory() {
                match tilo_dialogs::portal::open_directory_handle(self.root.path()) {
                    Ok(folder) => OpenFileOutcome::Opened(OpenedFile::at(folder, self.root.path())),
                    Err(error) => OpenFileOutcome::Failed(error.to_string()),
                }
            } else {
                let path = self.path(self.files[0].0);
                match std::fs::File::open(&path) {
                    Ok(file) => OpenFileOutcome::Opened(OpenedFile::at(file, &path)),
                    Err(error) => OpenFileOutcome::Failed(error.to_string()),
                }
            };
            let _ = sender.send(answered);
            receiver
        }

        fn reopen(&self, reference: &std::path::Path, _write: bool) -> OpenFileChannel {
            let (sender, receiver) = std::sync::mpsc::channel();
            let answered = match std::fs::File::open(reference) {
                Ok(file) => OpenFileOutcome::Opened(OpenedFile::at(file, reference)),
                Err(error) => OpenFileOutcome::Failed(error.to_string()),
            };
            let _ = sender.send(answered);
            receiver
        }

        fn launch(&self, _: LaunchRequest) -> LaunchChannel {
            unanswered()
        }
    }

    #[test]
    fn a_chosen_file_is_kept_in_the_store_the_instance_holds() {
        let store = ContentStore::memory();
        let chooser = Picks::new("Lisbon.md", b"# Lisbon in May\n");
        let chosen = choose(
            &store,
            &chooser,
            &FileRequest {
                title: "Import Markdown".to_owned(),
                name: String::new(),
                accept: vec!["text/markdown".to_owned()],
                ..FileRequest::default()
            },
        )
        .expect("the chooser answered");
        assert_eq!(chosen.len(), 1, "one file was chosen");
        let chosen = &chosen[0];
        assert_eq!(chosen.name, "Lisbon.md");
        assert_eq!(
            chosen.path,
            chooser.path("Lisbon.md").to_string_lossy().into_owned(),
            "the choice names the file it chose, which opens it again"
        );
        assert_eq!(chosen.media, "text/markdown");
        let asked = chooser
            .asked
            .lock()
            .unwrap()
            .take()
            .expect("the chooser was asked");
        assert_eq!(
            (asked.title(), asked.accept_label(), asked.filter_names()),
            ("Import Markdown", "", vec!["Text files"]),
            "the types name the filter; the confirm button keeps the chooser's own Open"
        );
        assert_eq!(
            store.read(&chosen.hash).as_deref(),
            Some(&b"# Lisbon in May\n"[..]),
            "the bytes the person chose are in the instance's own store"
        );
    }

    #[test]
    fn a_file_another_type_is_refused_before_it_is_kept() {
        let store = ContentStore::memory();
        let chooser = Picks::new("photo.png", b"\x89PNG");
        let refused = choose(
            &store,
            &chooser,
            &FileRequest {
                title: "Import Markdown".to_owned(),
                name: String::new(),
                accept: vec!["text/markdown".to_owned()],
                ..FileRequest::default()
            },
        );
        assert_eq!(
            refused,
            Err("`photo.png` is not a file this asks for".to_owned())
        );
        assert!(
            !store.has(&tilo_content::hash_bytes(b"\x89PNG")),
            "nothing was kept"
        );
    }

    #[test]
    fn several_files_and_a_folders_files_are_kept_with_their_paths() {
        let store = ContentStore::memory();
        let chooser = Picks::several(vec![
            ("trip/one.md", b"# One\n"),
            ("trip/two.md", b"# Two\n"),
        ]);
        let chosen = choose(
            &store,
            &chooser,
            &FileRequest {
                title: "Import notes".to_owned(),
                accept: vec!["text/markdown".to_owned()],
                multiple: true,
                ..FileRequest::default()
            },
        )
        .expect("the chooser answered");
        assert_eq!(
            chosen
                .iter()
                .map(|file| (file.name.clone(), file.path.clone()))
                .collect::<Vec<_>>(),
            [
                (
                    "one.md".to_owned(),
                    chooser.path("trip/one.md").to_string_lossy().into_owned()
                ),
                (
                    "two.md".to_owned(),
                    chooser.path("trip/two.md").to_string_lossy().into_owned()
                )
            ],
            "each file keeps its name and the place it stands in what the person chose"
        );
        let asked = chooser.asked.lock().unwrap().take().expect("asked");
        assert!(asked.is_multiple(), "the person may choose several");

        let chooser = Picks::several(vec![("trip/photo.png", b"png")]);
        let chosen = choose(
            &store,
            &chooser,
            &FileRequest {
                title: "Import a folder".to_owned(),
                accept: vec!["image/*".to_owned()],
                folder: true,
                ..FileRequest::default()
            },
        )
        .expect("the chooser answered");
        assert_eq!(chosen.len(), 1);
        let asked = chooser.asked.lock().unwrap().take().expect("asked");
        assert!(asked.is_directory(), "the person chooses a folder");
    }

    #[test]
    fn a_preview_comes_from_the_devices_cache_and_keeps_a_file_of_its_own() {
        let image = thumbnail::RgbaThumb {
            rgba: [20_u8, 40, 60, 255].repeat(32 * 16),
            width: 32,
            height: 16,
        };
        let png = thumbnail::encode_png(&image).expect("the fixture encodes");
        let store = ContentStore::memory();
        let hash = store.put(&png).expect("the fixture is kept");
        let file = FileValue::new(
            "photo.png",
            "image/png",
            i64::try_from(png.len()).unwrap_or(i64::MAX),
            hash,
        );
        let service = thumbnail::ThumbnailService::ephemeral(1);
        let preview = thumbnail(&store, &service, &file, 16)
            .expect("the preview generated")
            .expect("an image has a preview");
        assert_eq!(preview.name, "photo-16.png");
        assert_eq!(preview.media, "image/png");
        let bytes = store.read(&preview.hash).expect("the preview is kept");
        let decoded = thumbnail::decode_png(&bytes).expect("the preview is a PNG");
        assert_eq!(decoded.width.max(decoded.height), 16);

        // A file that is no image has none: its list shows a badge instead.
        let text = FileValue::new(
            "plan.md",
            "text/markdown",
            4,
            store.put(b"# P\n").expect("the text is kept"),
        );
        assert!(
            thumbnail(&store, &service, &text, 16)
                .expect("no preview is no error")
                .is_none()
        );
    }

    /// The person at the computer, choosing the folder the test put in front of them.
    #[cfg(unix)]
    struct ChoosesFolder(std::path::PathBuf);

    #[cfg(unix)]
    impl tilo_dialogs::chooser_service::Person for ChoosesFolder {
        #[expect(
            clippy::panic_in_result_fn,
            reason = "the stand-in person fails the test when the app asks the wrong question"
        )]
        fn choose(
            &self,
            _caller: &tilo_dialogs::chooser_service::Caller,
            _handle: String,
            question: &tilo_dialogs::chooser_service::Question,
        ) -> Result<Vec<std::path::PathBuf>, tilo_dialogs::chooser_service::Asked> {
            assert!(question.directory, "the app asked for a folder");
            Ok(vec![self.0.clone()])
        }
    }

    /// The person's grants as a host keeps them: each choice is the app's that asked for it, and
    /// a reference opens again only for that app.
    #[cfg(unix)]
    #[derive(Default)]
    struct GrantsByApp(std::sync::Mutex<Vec<(String, tilo_dialogs::chooser_service::Granted)>>);

    #[cfg(unix)]
    impl tilo_dialogs::chooser_service::Grants for GrantsByApp {
        fn grant(
            &self,
            caller: &tilo_dialogs::chooser_service::Caller,
            chosen: &std::path::Path,
            choice: tilo_dialogs::chooser_service::Choice,
        ) -> Result<tilo_dialogs::chooser_service::Granted, String> {
            let name = chosen
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .ok_or_else(|| "the choice names no folder".to_owned())?;
            let granted = tilo_dialogs::chooser_service::Granted {
                reference: std::path::Path::new(tilo_dialogs::chosen::CHOSEN_ROOT)
                    .join("records/token")
                    .join(&name),
                name,
                host: chosen.to_path_buf(),
                choice,
                save_sibling: None,
            };
            self.0
                .lock()
                .unwrap()
                .push((caller.app.clone(), granted.clone()));
            Ok(granted)
        }

        fn document(
            &self,
            caller: &tilo_dialogs::chooser_service::Caller,
            reference: &std::path::Path,
        ) -> Option<tilo_dialogs::chooser_service::Granted> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .find(|(app, granted)| {
                    *app == caller.app && reference.starts_with(&granted.reference)
                })
                .map(|(_, granted)| granted.clone())
        }
    }

    #[cfg(unix)]
    struct OpensNothing;

    #[cfg(unix)]
    impl tilo_dialogs::chooser_service::Opens for OpensNothing {
        fn open(&self, _workspace: &str, _uri: &str) -> Result<Option<()>, String> {
            Ok(None)
        }
    }

    /// An app lists, reads and writes the folder the person chose for it, through the chooser
    /// service that holds the person's grant, and through nothing else: no home folder, no host
    /// path, nothing above the folder, and nothing of it for an app it was not chosen for.
    #[cfg(unix)]
    #[test]
    fn an_app_reaches_the_folder_chosen_for_it_and_no_other_app_does() {
        use tilo_dialogs::chooser_service::{NOT_CHOSEN, Serving, pair};
        let root = tempfile::tempdir().unwrap();
        let projects = root.path().join("Projects");
        std::fs::create_dir_all(projects.join("site")).unwrap();
        std::fs::write(projects.join("plan.md"), b"Spring planting").unwrap();
        std::fs::write(root.path().join("secret.txt"), b"never chosen").unwrap();
        let grants = std::sync::Arc::new(GrantsByApp::default());
        let picker = |app: &str| {
            let serving = Serving {
                person: Some(std::sync::Arc::new(ChoosesFolder(projects.clone()))),
                grants: std::sync::Arc::clone(&grants) as _,
                opens: std::sync::Arc::new(OpensNothing),
            };
            let stream = pair(serving, app, "5ba25f73-87c5-447f-a5a6-880dc4249a81").unwrap();
            tilo_dialogs::shell::picker(stream, tilo_dialogs::unavailable_picker()).unwrap()
        };
        let git = picker("so.tilo.git-client");
        let notes = picker("so.tilo.notes");

        // Nothing is reached before the person chooses: not a home folder, not a host path.
        let host = root.path().to_str().unwrap().to_owned();
        for path in ["~", "~/Projects", "/etc", host.as_str()] {
            assert_eq!(list(&*git, path).unwrap_err(), NOT_CHOSEN, "{path}");
        }

        // The person chooses the folder for the git client, to change too.
        let OpenFileOutcome::Opened(opened) = git
            .open_handle(PickRequest::writable_directory("Open a repository", ""))
            .recv_timeout(tilo_test_env::hang_bound())
            .unwrap()
        else {
            panic!("the chosen folder was not handed over");
        };
        let folder = opened.reference().unwrap().to_str().unwrap().to_owned();
        let plan = format!("{folder}/plan.md");

        let mut listed: Vec<(String, String, bool)> = list(&*git, &folder)
            .unwrap()
            .into_iter()
            .map(|entry| (entry.name, entry.path, entry.folder))
            .collect();
        listed.sort();
        assert_eq!(
            listed,
            vec![
                ("plan.md".to_owned(), plan.clone(), false),
                ("site".to_owned(), format!("{folder}/site"), true),
            ],
            "the folder's entries, each by a path the chooser opens again"
        );
        assert_eq!(read_bytes(&*git, &plan).unwrap(), b"Spring planting");
        assert_eq!(stat(&*git, &plan).unwrap().unwrap().size, 15);
        assert!(stat(&*git, &folder).unwrap().unwrap().folder);
        assert!(stat(&*git, &format!("{folder}/gone")).unwrap().is_none());
        assert!(list(&*git, &format!("{folder}/site")).unwrap().is_empty());
        assert!(
            read_bytes(&*git, &folder).is_err(),
            "a folder is not a file"
        );
        assert!(
            read_bytes(&*git, &format!("{folder}/../secret.txt")).is_err(),
            "nothing above the chosen folder"
        );

        let page = format!("{folder}/site/index.html");
        let written = write(&*git, &page, b"<h1>Hello</h1>").unwrap();
        assert_eq!((written.name.as_str(), written.size), ("index.html", 14));
        assert_eq!(
            std::fs::read(projects.join("site/index.html")).unwrap(),
            b"<h1>Hello</h1>"
        );
        assert!(
            write(&*git, &page, b"again").is_err(),
            "a new file, never over one"
        );

        // The folder is the git client's: another app is refused every bit of it.
        assert_eq!(list(&*notes, &folder).unwrap_err(), NOT_CHOSEN);
        assert_eq!(read_bytes(&*notes, &plan).unwrap_err(), NOT_CHOSEN);
        assert!(stat(&*notes, &plan).is_err());
        assert!(write(&*notes, &format!("{folder}/note.md"), b"x").is_err());
        assert!(!projects.join("note.md").exists());
    }

    #[test]
    fn a_watched_folder_that_gains_an_entry_wakes_and_runs_its_action() {
        let dir = tempfile::tempdir().unwrap();
        let (woken, woke) = std::sync::mpsc::channel::<()>();
        let woken = std::sync::Mutex::new(woken);
        let watches = Watches::new(std::sync::Arc::new(move || {
            let _ = woken.lock().unwrap().send(());
        }));
        let token = watches
            .watch(dir.path().to_str().unwrap(), "scan", "person")
            .expect("the folder is watched");
        assert!(watches.watching());
        // Nothing changed: nothing wakes the app, and no action is due.
        assert!(
            woke.recv_timeout(std::time::Duration::from_millis(300))
                .is_err(),
            "an idle watch does not wake the app"
        );
        assert!(watches.take_changed().is_empty(), "nothing changed yet");
        std::fs::write(dir.path().join("new.epub"), b"EPUB").unwrap();
        woke.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the new entry wakes the app");
        assert_eq!(
            watches.take_changed(),
            vec![("scan".to_owned(), "person".to_owned())],
            "the action runs for the member"
        );
        assert!(
            watches.take_changed().is_empty(),
            "a change runs its action once"
        );
        watches.unwatch(&token);
        assert!(!watches.watching());
    }

    #[test]
    fn a_burst_of_folder_events_is_one_change() {
        let folder = std::path::PathBuf::from("/watched");
        let inner = std::sync::Arc::new(std::sync::Mutex::new(Inner::default()));
        {
            let mut inner = locked(&inner);
            inner.watches.insert(
                7,
                Watched {
                    run: "scan".to_owned(),
                    actor: "person".to_owned(),
                    folder: folder.clone(),
                    changed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    due: None,
                },
            );
            inner.folders.insert(
                folder.clone(),
                FolderWatch {
                    ids: vec![7],
                    polled: false,
                },
            );
        }
        let (events, arrivals) = std::sync::mpsc::channel::<Settled>();
        let (woken, woke) = std::sync::mpsc::channel::<()>();
        let waker: tilolang_tilo::background::Waker = std::sync::Arc::new(move || {
            let _ = woken.send(());
        });
        let settling = std::sync::Arc::clone(&inner);
        let thread = std::thread::spawn(move || settle(&arrivals, &settling, &*waker));
        // The two events a write makes, the entry and its bytes.
        events
            .send(Settled::Changed(folder.join("new.epub")))
            .unwrap();
        events
            .send(Settled::Changed(folder.join("new.epub")))
            .unwrap();
        woke.recv_timeout(std::time::Duration::from_secs(5))
            .expect("the burst wakes the host once");
        let changed = |inner: &std::sync::Mutex<Inner>| {
            let mut inner = locked(inner);
            inner
                .watches
                .get_mut(&7)
                .expect("the watch")
                .changed
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        };
        assert!(changed(&inner));
        assert!(
            woke.recv_timeout(std::time::Duration::from_millis(300))
                .is_err(),
            "the same burst wakes the host once"
        );
        // An event after the burst ends is a change of its own.
        events
            .send(Settled::Changed(folder.join("other.epub")))
            .unwrap();
        woke.recv_timeout(std::time::Duration::from_secs(5))
            .expect("a later event wakes the host again");
        assert!(changed(&inner));
        events.send(Settled::Stop).unwrap();
        thread.join().unwrap();
    }

    /// How many threads this process runs, as Linux counts them.
    #[cfg(target_os = "linux")]
    fn threads_running() -> usize {
        std::fs::read_to_string("/proc/self/status")
            .expect("the process's status")
            .lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .and_then(|count| count.trim().parse().ok())
            .expect("the process counts its threads")
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_thousand_watches_stand_on_one_settle_thread() {
        let dir = tempfile::tempdir().unwrap();
        let before = threads_running();
        let watches = Watches::new(std::sync::Arc::new(|| {}));
        let mut tokens = Vec::new();
        for folder in 0..50 {
            let path = dir.path().join(format!("folder-{folder}"));
            std::fs::create_dir(&path).unwrap();
            for _ in 0..20 {
                tokens.push(
                    watches
                        .watch(path.to_str().unwrap(), "scan", "person")
                        .expect("the folder is watched"),
                );
            }
        }
        assert_eq!(tokens.len(), 1_000);
        let after = threads_running();
        assert!(
            after <= before + 3,
            "1,000 watches over 50 folders stand on one settle thread and one platform watcher: \
             {before} then {after} threads"
        );
        assert!(watches.watching());
    }

    #[test]
    fn bytes_a_program_makes_are_kept_too() {
        let store = ContentStore::memory();
        let kept = keep(&store, "note.md", "text/markdown", b"hello").expect("kept");
        assert_eq!(store.read(&kept.hash).as_deref(), Some(&b"hello"[..]));
        // A record's value or an archive an action writes is larger than the text one value
        // holds, and is kept whole.
        let large = vec![7_u8; tilolang_tilo::runtime::blob::MAX_CHOSEN * 4];
        let kept = keep(&store, "output", "application/octet-stream", &large).expect("kept");
        assert_eq!(store.read(&kept.hash).map(|b| b.len()), Some(large.len()));
    }
}
