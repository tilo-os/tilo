//! One desktop picker per process. The daemon keeps the grants and sends only the question.
//! macOS needs a main thread for its panel. On Linux the portal must be able to identify
//! the calling process, while the daemon keeps its identity and memory private.

use crate::portal::{FileFilter, PickKind, PickRequest};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const MAX_LINE: u64 = 64 * 1024;

#[cfg(target_os = "macos")]
use crate::macos::show_modal;

#[cfg(target_os = "linux")]
fn show_modal(request: &PickRequest) -> Result<Option<Vec<PathBuf>>, String> {
    use crate::portal::MultiOutcome;
    // The request specifies whether more than one file may be selected.
    match crate::system_picker().pick_multiple(request.clone()).recv() {
        Ok(MultiOutcome::Selected(paths)) => Ok(Some(paths)),
        Ok(MultiOutcome::Cancelled) => Ok(None),
        Ok(MultiOutcome::Failed(error)) => Err(error),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Picked(Vec<Picked>),
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub path: PathBuf,
    pub tokens: Vec<String>,
}

pub fn encode_request(request: &PickRequest) -> String {
    let mut record = url::form_urlencoded::Serializer::new(String::new());
    match &request.kind {
        PickKind::Open { multiple: false } => record.append_pair("kind", "open"),
        PickKind::Open { multiple: true } => record.append_pair("kind", "open-multiple"),
        PickKind::Directory if request.is_writable_directory() => {
            record.append_pair("kind", "writable-folder")
        }
        PickKind::Directory => record.append_pair("kind", "folder"),
        PickKind::Save { suggested_name } => record
            .append_pair("kind", "save")
            .append_pair("name", suggested_name),
    };
    record
        .append_pair("title", &request.title)
        .append_pair("accept", &request.accept_label);
    for glob in request.filters.iter().flat_map(|filter| &filter.globs) {
        record.append_pair("glob", glob);
    }
    for mime in request.filters.iter().flat_map(|filter| &filter.mimetypes) {
        record.append_pair("mime", mime);
    }
    record.finish()
}

pub fn decode_request(line: &str) -> io::Result<PickRequest> {
    let mut kind = None;
    let (mut title, mut accept, mut name) = (String::new(), String::new(), String::new());
    let mut filter = FileFilter::new("Files");
    for (key, value) in url::form_urlencoded::parse(line.trim_end().as_bytes()) {
        match &*key {
            "kind" => kind = Some(value.into_owned()),
            "title" => title = value.into_owned(),
            "accept" => accept = value.into_owned(),
            "name" => name = value.into_owned(),
            "mime" => filter = filter.mimetype(&value),
            "glob" => filter = filter.glob(&value),
            _ => {}
        }
    }
    let request = match kind.as_deref() {
        Some("open") => PickRequest::open(&title, &accept),
        Some("open-multiple") => PickRequest::open_multiple(&title, &accept),
        Some("folder") => PickRequest::directory(&title, &accept),
        Some("writable-folder") => PickRequest::writable_directory(&title, &accept),
        Some("save") => PickRequest::save(&title, &accept, &name),
        _ => return Err(invalid("a chooser request names no known kind")),
    };
    Ok(if filter.globs.is_empty() && filter.mimetypes.is_empty() {
        request
    } else {
        request.filter(filter)
    })
}

impl Answer {
    pub fn encode(&self) -> String {
        let mut record = url::form_urlencoded::Serializer::new(String::new());
        match self {
            Answer::Picked(picked) => {
                record.append_pair("outcome", "picked");
                for item in picked {
                    record.append_pair("path", &item.path.to_string_lossy());
                    for token in &item.tokens {
                        record.append_pair("token", token);
                    }
                }
            }
            Answer::Cancelled => {
                record.append_pair("outcome", "cancelled");
            }
            Answer::Failed(reason) => {
                record
                    .append_pair("outcome", "failed")
                    .append_pair("reason", reason);
            }
        }
        record.finish()
    }

    pub fn decode(line: &str) -> io::Result<Self> {
        let mut outcome = None;
        let mut reason = String::new();
        let mut picked: Vec<Picked> = Vec::new();
        for (key, value) in url::form_urlencoded::parse(line.trim_end().as_bytes()) {
            match &*key {
                "outcome" => outcome = Some(value.into_owned()),
                "reason" => reason = value.into_owned(),
                "path" => picked.push(Picked {
                    path: PathBuf::from(&*value),
                    tokens: Vec::new(),
                }),
                "token" => picked
                    .last_mut()
                    .ok_or_else(|| invalid("a token names no path"))?
                    .tokens
                    .push(value.into_owned()),
                _ => {}
            }
        }
        match outcome.as_deref() {
            Some("picked") if !picked.is_empty() => Ok(Answer::Picked(picked)),
            Some("cancelled") => Ok(Answer::Cancelled),
            Some("failed") => Ok(Answer::Failed(reason)),
            _ => Err(invalid("not a chooser answer")),
        }
    }
}

pub(super) fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

pub(super) fn read_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    let read = io::Read::take(&mut *reader, MAX_LINE).read_line(&mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(invalid("a chooser line is too long or truncated"));
    }
    Ok(Some(line))
}

pub fn run_chooser_helper() -> io::Result<()> {
    let line = read_line(&mut io::stdin().lock())?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no chooser request"))?;
    let answer = match decode_request(&line) {
        Ok(request) => match show_modal(&request) {
            Ok(Some(paths)) if paths.iter().any(|path| path.to_str().is_none()) => {
                Answer::Failed("The selected path is not valid UTF-8.".into())
            }
            Ok(Some(paths)) if !paths.is_empty() => Answer::Picked(
                paths
                    .into_iter()
                    .map(|path| Picked {
                        path,
                        tokens: Vec::new(),
                    })
                    .collect(),
            ),
            Ok(_) => Answer::Cancelled,
            Err(reason) => Answer::Failed(reason),
        },
        Err(error) => Answer::Failed(error.to_string()),
    };
    let mut stdout = io::stdout().lock();
    stdout.write_all(answer.encode().as_bytes())?;
    stdout.write_all(b"\n")
}

pub fn show_in_helper(
    mut command: std::process::Command,
    request: &PickRequest,
) -> Result<Option<Vec<PathBuf>>, String> {
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("the file chooser could not start: {error}"))?;
    let asked = child
        .stdin
        .take()
        .ok_or("the file chooser has no input")
        .map_err(str::to_string)
        .and_then(|mut stdin| {
            writeln!(stdin, "{}", encode_request(request)).map_err(|error| error.to_string())
        });
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    asked?;
    let answer = Answer::decode(&String::from_utf8_lossy(&output.stdout))
        .map_err(|error| format!("the file chooser answered nothing usable: {error}"))?;
    match answer {
        Answer::Picked(picked) => Ok(Some(paths(picked))),
        Answer::Cancelled => Ok(None),
        Answer::Failed(reason) => Err(reason),
    }
}

pub(super) fn paths(picked: Vec<Picked>) -> Vec<PathBuf> {
    picked.into_iter().map(|item| item.path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_and_answers_survive_the_wire() {
        let requests = [
            PickRequest::open("Open a\nbook", "Open & read")
                .filter(FileFilter::new("Books").mimetype("application/epub+zip")),
            PickRequest::open_multiple("Pick", "Add").filter(FileFilter::new("Img").glob("*.png")),
            PickRequest::directory("Folder", "Choose"),
            PickRequest::writable_directory("Import into folder", "Import here"),
            PickRequest::save("Save", "Save", "notes=1&x.txt"),
        ];
        for request in requests {
            let line = encode_request(&request);
            assert!(!line.contains('\n'));
            let decoded = decode_request(&line).unwrap();
            assert_eq!(encode_request(&decoded), line);
            assert_eq!(decoded.suggested_name(), request.suggested_name());
            assert_eq!(
                decoded.is_writable_directory(),
                request.is_writable_directory()
            );
        }
        assert!(decode_request("kind=format-disk").is_err());

        let answers = [
            Answer::Picked(vec![
                Picked {
                    path: PathBuf::from("/Users/u/a b&c.txt"),
                    tokens: vec!["t0k;en".into(), "sib&ling".into()],
                },
                Picked {
                    path: PathBuf::from("/Users/u/d"),
                    tokens: Vec::new(),
                },
            ]),
            Answer::Cancelled,
            Answer::Failed("no\nway".into()),
        ];
        for answer in answers {
            let line = answer.encode();
            assert!(!line.contains('\n'));
            assert_eq!(Answer::decode(&line).unwrap(), answer);
        }
        assert!(Answer::decode("outcome=picked").is_err());
    }
}
