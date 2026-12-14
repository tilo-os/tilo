//! Choosers for an app Seatbelt confines (macOS).
//!
//! A panel the app opened itself would run inside its sandbox: it would show the
//! disk, and the app could then open nothing it picked. So the runtime that
//! launched the app shows the panel outside the sandbox and answers every picked
//! path with a sandbox extension token, which admits exactly that path to the
//! app's profile.

use std::ffi::{CStr, CString, c_char};
use std::io::{self, BufReader, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use crate::portal::{
    LaunchChannel, LaunchRequest, MultiChannel, MultiOutcome, OpenFileChannel, OpenFileOutcome,
    PickKind, PickRequest, PortalChannel, PortalOutcome, open_selected_uri,
};

pub const PICKER_FD_ENV: &str = "TILO_FILE_PICKER_FD";

pub const EXTENSION_CLASS: &str = "com.apple.app-sandbox.read-write";

pub use crate::chooser_helper::{
    Answer, Picked, decode_request, encode_request, run_chooser_helper, show_in_helper,
};
use crate::chooser_helper::{invalid, paths, read_line};

unsafe extern "C" {
    fn sandbox_extension_issue_file(
        class: *const c_char,
        path: *const c_char,
        flags: u32,
    ) -> *mut c_char;
    fn sandbox_extension_consume(token: *const c_char) -> i64;
}

pub fn issue_extension(path: &Path) -> io::Result<String> {
    let class = CString::new(EXTENSION_CLASS).map_err(|_| invalid("extension class"))?;
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| invalid("path has a NUL"))?;
    unsafe {
        let token = sandbox_extension_issue_file(class.as_ptr(), path.as_ptr(), 0);
        if token.is_null() {
            return Err(io::Error::last_os_error());
        }
        let owned = CStr::from_ptr(token).to_string_lossy().into_owned();
        libc::free(token.cast());
        Ok(owned)
    }
}

fn consume_extension(token: &str) -> io::Result<()> {
    let token = CString::new(token).map_err(|_| invalid("token has a NUL"))?;
    if unsafe { sandbox_extension_consume(token.as_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn serve(
    stream: UnixStream,
    show: impl Fn(&PickRequest) -> Result<Option<Vec<PathBuf>>, String>,
) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    while let Some(line) = read_line(&mut reader)? {
        let answer = match decode_request(&line) {
            Ok(request) => answer(&request, show(&request)),
            Err(error) => Answer::Failed(error.to_string()),
        };
        writer.write_all(answer.encode().as_bytes())?;
        writer.write_all(b"\n")?;
    }
    Ok(())
}

fn answer(request: &PickRequest, shown: Result<Option<Vec<PathBuf>>, String>) -> Answer {
    let paths = match shown {
        Ok(Some(paths)) if !paths.is_empty() => paths,
        Ok(_) => return Answer::Cancelled,
        Err(reason) => return Answer::Failed(reason),
    };
    let mut picked = Vec::with_capacity(paths.len());
    for path in paths {
        let mut granted = vec![path.clone()];
        if request.suggested_name().is_some() {
            if let Err(error) = create_destination(&path) {
                return Answer::Failed(format!("could not create {}: {error}", path.display()));
            }
            match crate::portal::save_sibling(&path) {
                Some(sibling) => granted.push(sibling),
                None => return Answer::Failed(format!("{} names no file", path.display())),
            }
        }
        let mut tokens = Vec::with_capacity(granted.len());
        for grant in &granted {
            match issue_extension(grant) {
                Ok(token) => tokens.push(token),
                Err(error) => {
                    return Answer::Failed(format!("could not grant {}: {error}", grant.display()));
                }
            }
        }
        picked.push(Picked { path, tokens });
    }
    Answer::Picked(picked)
}

fn create_destination(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map(drop)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consent {
    pub message: String,
    pub detail: String,
    pub allow: String,
    pub deny: String,
}

impl Consent {
    fn encode(&self) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("message", &self.message)
            .append_pair("detail", &self.detail)
            .append_pair("allow", &self.allow)
            .append_pair("deny", &self.deny)
            .finish()
    }

    fn decode(line: &str) -> Option<Self> {
        let (mut message, mut detail, mut allow, mut deny) = (None, None, None, None);
        for (key, value) in url::form_urlencoded::parse(line.trim_end().as_bytes()) {
            let slot = match &*key {
                "message" => &mut message,
                "detail" => &mut detail,
                "allow" => &mut allow,
                "deny" => &mut deny,
                _ => continue,
            };
            *slot = Some(value.into_owned());
        }
        Some(Self {
            message: message?,
            detail: detail?,
            allow: allow?,
            deny: deny?,
        })
    }
}

pub fn run_consent_helper() -> io::Result<()> {
    let line = read_line(&mut io::stdin().lock())?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no consent question"))?;
    let consent = Consent::decode(&line).ok_or_else(|| invalid("not a consent question"))?;
    let allowed = crate::macos::ask_modal(
        &consent.message,
        &consent.detail,
        &consent.allow,
        &consent.deny,
    )
    .map_err(io::Error::other)?;
    writeln!(
        io::stdout().lock(),
        "{}",
        if allowed { "allow" } else { "deny" }
    )
}

pub fn ask_consent_in_helper(
    mut command: std::process::Command,
    consent: &Consent,
) -> Result<bool, String> {
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("the consent prompt could not start: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", consent.encode());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "allow")
}

pub(crate) fn from_env() -> Option<Arc<ConfinedFilePicker>> {
    static PICKER: std::sync::OnceLock<Option<Arc<ConfinedFilePicker>>> =
        std::sync::OnceLock::new();
    PICKER.get_or_init(|| take_env().map(Arc::new)).clone()
}

fn take_env() -> Option<ConfinedFilePicker> {
    let fd: i32 = std::env::var(PICKER_FD_ENV).ok()?.parse().ok()?;
    let open = unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        libc::fstat(fd, &raw mut stat) == 0
    };
    if !open {
        return None;
    }
    let stream = UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
    Some(ConfinedFilePicker {
        runtime: Arc::new(Mutex::new(BufReader::new(stream))),
    })
}

pub(crate) struct ConfinedFilePicker {
    runtime: Arc<Mutex<BufReader<UnixStream>>>,
}

impl ConfinedFilePicker {
    fn ask<T: Send + 'static>(
        &self,
        request: &PickRequest,
        finish: fn(Answer) -> T,
    ) -> Receiver<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = tilo_rt::wake::WakeHandle::new();
        let runtime = Arc::clone(&self.runtime);
        let line = encode_request(request);
        let refused = tx.clone();
        let spawned =
            tilo_rt::background::Background::current().spawn("tilo-confined-chooser", move || {
                let answer = exchange(&runtime, &line).unwrap_or_else(|error| {
                    Answer::Failed(format!("the runtime's chooser failed: {error}"))
                });
                if tx.send(finish(granted(answer))).is_ok() {
                    wake.wake();
                }
            });
        if spawned.is_err() {
            let _ = refused.send(finish(Answer::Failed(
                "this host cannot run a chooser in the background".into(),
            )));
        }
        rx
    }
}

fn exchange(runtime: &Mutex<BufReader<UnixStream>>, line: &str) -> io::Result<Answer> {
    let mut runtime = runtime
        .lock()
        .map_err(|_| io::Error::other("an earlier chooser request panicked"))?;
    runtime.get_mut().write_all(line.as_bytes())?;
    runtime.get_mut().write_all(b"\n")?;
    let answer = read_line(&mut *runtime)?;
    drop(runtime);
    Answer::decode(
        &answer
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "the runtime hung up"))?,
    )
}

fn granted(answer: Answer) -> Answer {
    let Answer::Picked(picked) = answer else {
        return answer;
    };
    for item in &picked {
        let consumed = if item.tokens.is_empty() {
            Err(invalid("no token"))
        } else {
            item.tokens
                .iter()
                .try_for_each(|token| consume_extension(token))
        };
        if let Err(error) = consumed {
            return Answer::Failed(format!(
                "{} could not be opened to this app: {error}",
                item.path.display()
            ));
        }
    }
    Answer::Picked(picked)
}

impl crate::FilePicker for ConfinedFilePicker {
    fn pick(&self, request: PickRequest) -> PortalChannel {
        self.ask(&request, |answer| match answer {
            Answer::Picked(picked) => paths(picked)
                .into_iter()
                .next()
                .map_or(PortalOutcome::Cancelled, PortalOutcome::Opened),
            Answer::Cancelled => PortalOutcome::Cancelled,
            Answer::Failed(reason) => PortalOutcome::Failed(reason),
        })
    }

    fn pick_multiple(&self, request: PickRequest) -> MultiChannel {
        self.ask(&request, |answer| match answer {
            Answer::Picked(picked) => MultiOutcome::Selected(paths(picked)),
            Answer::Cancelled => MultiOutcome::Cancelled,
            Answer::Failed(reason) => MultiOutcome::Failed(reason),
        })
    }

    /// The picked file, opened after the runtime's sandbox extension admits exactly it: what the
    /// person chose, with the rights the token carries and nothing else.
    fn open_handle(&self, request: PickRequest) -> OpenFileChannel {
        if !matches!(request.kind, PickKind::Open { multiple: false }) {
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = tx.send(OpenFileOutcome::Failed(
                "a handle request must be a single-file Open or a folder chooser".to_string(),
            ));
            return rx;
        }
        self.ask(&request, |answer| match answer {
            Answer::Picked(picked) => {
                paths(picked)
                    .first()
                    .map_or(
                        OpenFileOutcome::Cancelled,
                        |path| match url::Url::from_file_path(path) {
                            Ok(uri) => open_selected_uri(&uri),
                            Err(()) => OpenFileOutcome::Failed(format!(
                                "not a local file: {}",
                                path.display()
                            )),
                        },
                    )
            }
            Answer::Cancelled => OpenFileOutcome::Cancelled,
            Answer::Failed(reason) => OpenFileOutcome::Failed(reason),
        })
    }

    fn launch(&self, request: LaunchRequest) -> LaunchChannel {
        crate::macos::PanelFilePicker.launch(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FilePicker as _;

    #[test]
    fn the_runtime_grants_what_was_picked_and_nothing_when_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let existing = root.join("book.epub");
        std::fs::write(&existing, b"book").unwrap();
        let destination = root.join("new.txt");

        let (app, runtime) = UnixStream::pair().unwrap();
        let shown = {
            let (existing, destination) = (existing.clone(), destination.clone());
            move |request: &PickRequest| match request.suggested_name() {
                Some("cancel") => Ok(None),
                Some(_) => Ok(Some(vec![destination.clone()])),
                None => Ok(Some(vec![existing.clone()])),
            }
        };
        let server = std::thread::spawn(move || serve(runtime, shown));
        let picker = ConfinedFilePicker {
            runtime: Arc::new(Mutex::new(BufReader::new(app))),
        };

        assert_eq!(
            picker
                .pick(PickRequest::open("Open", "Open"))
                .recv()
                .unwrap(),
            PortalOutcome::Opened(existing)
        );
        assert_eq!(
            picker
                .pick(PickRequest::save("Save", "Save", "new.txt"))
                .recv()
                .unwrap(),
            PortalOutcome::Opened(destination.clone())
        );
        assert!(
            destination.is_file(),
            "the Save destination was not created"
        );
        assert_eq!(
            picker
                .pick(PickRequest::save("Save", "Save", "cancel"))
                .recv()
                .unwrap(),
            PortalOutcome::Cancelled
        );
        match picker
            .open_handle(PickRequest::open("Open", "Open"))
            .recv()
            .unwrap()
        {
            OpenFileOutcome::Opened(file) => assert_eq!(file.display_name(), "book.epub"),
            other => panic!("{other:?}"),
        }
        drop(picker);
        server.join().unwrap().unwrap();
    }

    #[test]
    fn a_save_is_replaced_through_its_one_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("notes.txt");
        assert_eq!(
            crate::portal::save_sibling(&destination),
            Some(dir.path().join(".notes.txt.tilo-save"))
        );
        std::fs::write(&destination, b"old").unwrap();
        crate::portal::replace_saved(&destination, b"new").unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(crate::portal::save_sibling(Path::new("/")).is_none());
    }

    #[test]
    fn a_consent_question_survives_the_wire_and_only_allow_allows() {
        let consent = Consent {
            message: "Video & Co=1 möchte die Kamera verwenden?".into(),
            detail: "keeps\nthis".into(),
            allow: "Erlauben".into(),
            deny: "Nicht erlauben".into(),
        };
        assert_eq!(Consent::decode(&consent.encode()), Some(consent.clone()));
        assert_eq!(Consent::decode("message=x&allow=y"), None);
        let answer = |script: &str| {
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", script]);
            ask_consent_in_helper(command, &consent).unwrap()
        };
        assert!(answer("read q; echo allow"));
        assert!(!answer("read q; echo deny"));
        assert!(!answer("read q; echo allowed"));
        assert!(!answer("exit 1"));
    }

    #[test]
    fn a_path_that_cannot_be_granted_is_a_failure_not_a_path() {
        let request = PickRequest::open("Open", "Open");
        let missing = PathBuf::from("/nonexistent/tilo-chooser-test");
        assert!(matches!(
            answer(&request, Ok(Some(vec![missing]))),
            Answer::Failed(reason) if reason.contains("could not grant")
        ));
        assert!(matches!(
            granted(Answer::Picked(vec![Picked {
                path: PathBuf::from("/x"),
                tokens: Vec::new(),
            }])),
            Answer::Failed(_)
        ));
    }
}
