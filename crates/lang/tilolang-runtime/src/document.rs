//! Document files: a Word, `OpenDocument`, RTF, EPUB, HTML or Markdown file read as the Markdown
//! an editor shows, and Markdown written as a file of one of those formats or as a PDF.
//!
//! The work is the engine's ([`tilo_doc_codecs::convert`], and `tilo-doc-pdf` for a PDF), not
//! the language's and not an app's: every package that opens or saves a document reaches the
//! same code, so a file reads the same whichever app asked. A call reads the content bytes it
//! was given and nothing outside them, so an action that only reads a document declares no
//! `uses`, as one reading a file as text does.

use crate::abi::Imp;
use crate::core::{Args, Core, HResult, trap};
use crate::engine::Wasm;
use crate::value::Value;

impl Core {
    /// `file.markdown()` and `File.of_document(name, markdown, format)`.
    pub(crate) fn document_import(&self, imp: Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        match imp {
            Imp::FileMarkdown => {
                let file = self.file_arg(a.h(0)?)?;
                let answer = self.file_bytes(&file).and_then(|bytes| {
                    tilo_doc_codecs::convert::markdown_of(&extension(&file.name), &bytes)
                        .map_err(|why| why.to_string())
                });
                self.result(answer.map(Value::text))
            }
            Imp::FileOfDocument => {
                let name = self.text(a.h(0)?)?;
                let markdown = self.text(a.h(1)?)?;
                let format = self.text(a.h(2)?)?;
                match written(&markdown, &format) {
                    Ok(bytes) => match self.keep_bytes(&name, media_of(&format), &bytes) {
                        Ok(file) => self.ret_h(Value::file(file)),
                        Err(why) => trap(why),
                    },
                    Err(why) => trap(why),
                }
            }
            // `File.of_rich_document(name, rich, format, kept, comments, tracks: yes)`: the
            // editor's text written as a document of that format, its comments and tracked
            // changes with it, the parts of the file it was read from kept, the comments the page
            // made written as the file's own, and whether the file goes on recording changes.
            Imp::FileOfRichDocument => {
                let name = self.text(a.h(0)?)?;
                let rich = self.rich_arg(a.h(1)?)?;
                let format = self.text(a.h(2)?)?;
                let kept = self.text(a.h(3)?)?;
                let comments = self.text(a.h(4)?)?;
                let tracks = a.h(5)? != 0;
                let format = format.trim().trim_start_matches('.').to_ascii_lowercase();
                let threads = threads_of(&comments);
                let blocks = tilo_doc_codecs::rich::stamp_threads(&rich.blocks, &threads);
                let blobs = self.blobs.borrow();
                let kept = kept_bytes(blobs.as_deref(), &kept);
                let bytes = if format == "pdf" {
                    tilo_doc_codecs::rich::document_from_blocks_with_styles(
                        &blocks,
                        rich.styles.as_ref(),
                    )
                    .map_err(|why| why.to_string())
                    .and_then(|document| {
                        tilo_doc_pdf::render_pdf(
                            &document.as_ref().materialize(),
                            &tilo_content::NoContent,
                        )
                        .map_err(|why| format!("{why:?}"))
                    })
                } else {
                    let pictures = Blobs(blobs.as_deref());
                    tilo_doc_codecs::rich::document_written_full(
                        &blocks,
                        rich.styles.as_ref(),
                        &format,
                        kept.as_deref(),
                        &pictures,
                        Some(tracks),
                    )
                    .map_err(|why| why.to_string())
                };
                match bytes {
                    Ok(bytes) => match self.keep_bytes(&name, media_of(&format), &bytes) {
                        Ok(file) => self.ret_h(Value::file(file)),
                        Err(why) => trap(why),
                    },
                    Err(why) => trap(format!("a document cannot be written as .{format}: {why}")),
                }
            }
            // `file.tracks_changes()`: whether the document records the changes its writers make,
            // as its own settings say: what a page opened from it goes on doing.
            Imp::FileTracksChanges => {
                let file = self.file_arg(a.h(0)?)?;
                let ext = extension(&file.name);
                let answer = self
                    .file_bytes(&file)
                    .map(|bytes| tilo_doc_codecs::rich::tracks_changes(&ext, &bytes));
                self.result(answer.map(Value::Bool))
            }
            // `File.overwrite(path, file)`: the bytes of `file` written over the file the person
            // chose at `path`, as saving a document back where it was opened. A file that was not
            // chosen cannot be written back to: it names no place on this device.
            Imp::FileOverwrite => {
                let path = self.text(a.h(0)?)?;
                let file = self.file_arg(a.h(1)?)?;
                let answer = if path.trim().is_empty() {
                    Err(
                        "this document is not a file on this device: save it as a new file"
                            .to_owned(),
                    )
                } else {
                    match self.file_bytes(&file) {
                        Ok(bytes) => match self.blobs.borrow().as_ref() {
                            Some(blobs) => blobs.write_back(&file, &path, &bytes),
                            None => Err("this host writes no files".to_owned()),
                        },
                        Err(why) => Err(why),
                    }
                };
                self.result(answer.map(|()| Value::Unit))
            }
            _ => trap("not a document import"),
        }
    }
}

/// The workspace's content, as the pictures of a document read their bytes through it: what the
/// page placed, beside what the file it was read from carried.
struct Blobs<'a>(Option<&'a dyn crate::blob::BlobHost>);

impl tilo_content::ContentSource for Blobs<'_> {
    fn content(&self, hash: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0?.read(hash).map(std::borrow::Cow::Owned)
    }
}

/// The bytes of the file a save writes into, when the page names one: what it was opened from,
/// so the parts the editor never shows are written back as the file had them. A page that names
/// none, and a file whose bytes this device no longer holds, leave the save writing the page's
/// words alone.
fn kept_bytes(blobs: Option<&dyn crate::blob::BlobHost>, address: &str) -> Option<Vec<u8>> {
    let hash = address.trim().strip_prefix(crate::blob::SCHEME)?;
    blobs?.read(hash).filter(|bytes| !bytes.is_empty())
}

/// One comment the page made, as `File.of_rich_document`'s `comments` says it: the id the mark
/// that anchors it holds, who wrote it, when, what it says and the answers under it, as JSON.
#[derive(serde::Deserialize)]
struct Thread {
    /// The id the mark that anchors the comment holds, as a page names it (`thread_id`: a field
    /// called `id` is refused by the language, so an app names the id it holds).
    #[serde(rename = "thread_id")]
    id: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    replies: Vec<Answer>,
}

/// One answer under a comment the page made.
#[derive(serde::Deserialize)]
struct Answer {
    #[serde(default)]
    author: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    text: String,
}

/// The comments the page made, by the id the mark that anchors each holds, as a file writes a
/// comment. JSON that is not a list of threads names none: a document without comments is written
/// without them.
fn threads_of(
    comments: &str,
) -> std::collections::BTreeMap<String, tilo_doc_codecs::rich::CommentStamp> {
    let Ok(threads) = serde_json::from_str::<Vec<Thread>>(comments) else {
        return std::collections::BTreeMap::new();
    };
    threads
        .into_iter()
        .map(|thread| {
            let stamp = tilo_doc_codecs::rich::CommentStamp {
                author: thread.author,
                date: thread.date.unwrap_or_default(),
                blocks: paragraph(&thread.text),
                replies: thread
                    .replies
                    .into_iter()
                    .map(|answer| tilo_doc_codecs::rich::ReplyStamp {
                        author: answer.author,
                        date: answer.date.unwrap_or_default(),
                        blocks: paragraph(&answer.text),
                    })
                    .collect(),
            };
            (thread.id, stamp)
        })
        .collect()
}

/// `text` as the one paragraph a comment says it in, or no block for words there are none.
fn paragraph(text: &str) -> Vec<tilo_doc::snapshot::BlockView> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![tilo_doc::snapshot::BlockView {
        id: String::new(),
        kind: "paragraph".to_owned(),
        text: text.to_owned(),
        marks: Vec::new(),
        attrs: std::collections::BTreeMap::new(),
        children: Vec::new(),
    }]
}

/// Markdown written as a file of `format`, its extension without the dot.
fn written(markdown: &str, format: &str) -> Result<Vec<u8>, String> {
    let format = format.trim().trim_start_matches('.').to_ascii_lowercase();
    let said = |why: tilo_doc_codecs::CodecError| {
        format!("a document cannot be written as .{format}: {why}")
    };
    if format == "pdf" {
        let (document, inputs) =
            tilo_doc_codecs::convert::import("md", markdown.as_bytes()).map_err(said)?;
        return tilo_doc_pdf::render_pdf(&document.as_ref().materialize(), &inputs)
            .map_err(|why| format!("a document cannot be written as a PDF: {why:?}"));
    }
    tilo_doc_codecs::convert::from_markdown(markdown, &format).map_err(said)
}

/// The extension a file's name ends in, lowercased, without the dot: `Letter.docx` reads `docx`.
fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or_else(|| name.to_owned(), |(_, ext)| ext.to_owned())
        .to_ascii_lowercase()
}

/// The media type a document written as `format` is: what a host keeps the file under.
fn media_of(format: &str) -> &'static str {
    match format
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "md" | "markdown" => "text/markdown",
        "txt" | "text" => "text/plain",
        "html" | "htm" => "text/html",
        "rtf" => "application/rtf",
        "odt" => "application/vnd.oasis.opendocument.text",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "epub" => "application/epub+zip",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}
