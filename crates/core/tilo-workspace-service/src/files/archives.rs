//! Files' `compress` and `extract` on a workspace's own folder: entries of the tree packed into
//! one archive written beside them, and an archive of the tree unpacked into a new folder.
//!
//! Both read and keep content before the tree is touched, so a name an archive may not hold, a
//! piece the workspace lacks, or a workspace with no room left refuses the call with the tree as
//! it was; the tree then takes the result as one change.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Map, Value, json};
use tilo_archive::{Compression, Flow, Format, Kind, Packing};
use tilo_fs::namespace::{FileToPut, MOST_LISTED, Namespace};
use tilo_server_protocol::WorkspaceId;

use super::changes::{COMPRESS, EXTRACT, TreeChange, folder, listed, word};
use super::written::read_by_archive;
use super::{OpenedFiles, Putting, put_scope};
use tilo_broker_core::services::FilesConfirm;

/// `folder/name`, or `name` in the workspace's own folder.
pub(super) fn joined(folder: &str, name: &str) -> String {
    match folder.trim_matches('/') {
        "" => name.to_owned(),
        folder => format!("{folder}/{name}"),
    }
}

/// The folder above `path` and its last name.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// What the tree holds at a path: a folder, or a file and the address its content is kept
/// under, `None` for an empty one.
enum Held {
    Folder,
    File(Option<String>),
}

/// Each folder and file at `path` and below it, by its path under `rel`.
fn held(
    tree: &mut Namespace,
    path: &str,
    rel: &str,
    out: &mut Vec<(String, Held)>,
) -> Result<(), String> {
    if let Ok(file) = tree.file_at(path) {
        out.push((rel.to_owned(), Held::File(file.content)));
        return Ok(());
    }
    out.push((rel.to_owned(), Held::Folder));
    let mut from = 0;
    loop {
        let page = tree.list_folder(path, from, MOST_LISTED)?;
        for row in &page.entries {
            held(tree, &row.path, &joined(rel, &row.name), out)?;
        }
        match page.next {
            Some(next) => from = next,
            None => return Ok(()),
        }
    }
}

/// What a scratch file on this device refuses with.
fn scratch(error: impl std::fmt::Display) -> String {
    format!("this device has no room to work on the archive: {error}")
}

impl OpenedFiles {
    /// `bytes` kept as content of `workspace`, named `named` to a person when there is no room.
    fn kept(&self, workspace: WorkspaceId, bytes: &[u8], named: &str) -> Result<String, String> {
        let hash = tilo_content::hash_bytes(bytes);
        self.shelf
            .keep(&put_scope(workspace), &hash, bytes)
            .map_err(|error| format!("the workspace has no room left for {named}: {error}"))?;
        Ok(hash)
    }

    /// The archive `compress` writes: the `entries` of `folder`, each under its own name with
    /// everything in it, packed as `name` says (`.zip`, or `.tar.zst`) and kept as content. What
    /// `confirm` answers the caller may not read is packed as if it were not there.
    pub(super) fn compressed(
        &self,
        workspace: WorkspaceId,
        arguments: &Map<String, Value>,
        confirm: &FilesConfirm<'_>,
    ) -> Result<Putting, String> {
        let dir = folder(arguments, "folder")?;
        let name = word(arguments, "name")?;
        let packing = match Format::of_name(&name) {
            Some(Format::Zip) => Packing::Zip,
            Some(Format::Tar(Compression::Zstd)) => Packing::TarZst,
            _ => {
                return Err(format!(
                    "{name:?} is no archive: end it in .zip or .tar.zst"
                ));
            }
        };
        let entries = listed(arguments, "entries")?;
        let mut found = Vec::new();
        tilo_rt::app()
            .block_on(self.workspaces.puts().read(workspace, &mut |tree| {
                let packed = read_by_archive(tree, COMPRESS, arguments);
                let mut tree = packed.confirmed(tree, confirm)?;
                for entry in &entries {
                    let path = joined(&dir, entry);
                    held(&mut tree, &path, split(&path).1, &mut found)?;
                }
                Ok(Value::Null)
            }))
            .map_err(|error| error.to_string())??;
        let room = tempfile::tempdir().map_err(scratch)?;
        for (rel, file) in &found {
            let at = room.path().join(rel);
            match file {
                Held::Folder => std::fs::create_dir_all(&at).map_err(scratch)?,
                Held::File(content) => {
                    let bytes = match content {
                        Some(address) => self.content(workspace, address)?,
                        None => Vec::new(),
                    };
                    std::fs::write(&at, bytes).map_err(scratch)?;
                }
            }
        }
        let tops: BTreeSet<PathBuf> = entries
            .iter()
            .map(|entry| room.path().join(split(entry.trim_matches('/')).1))
            .collect();
        let packed = tempfile::NamedTempFile::new().map_err(scratch)?;
        let tops: Vec<PathBuf> = tops.into_iter().collect();
        let out = packed.reopen().map_err(scratch)?;
        tilo_archive::create(&tops, out, packing, &()).map_err(scratch)?;
        let bytes = std::fs::read(packed.path()).map_err(scratch)?;
        let hash = self.kept(workspace, &bytes, &format!("{name:?}"))?;
        Ok(Putting {
            content: format!("tilo.content:{hash}"),
            hash,
            dir,
            name,
        })
    }

    /// What `extract` puts into the tree: the new folder `to` names, each file of the archive
    /// `entry` of `folder` below it, kept as content, and each folder it holds. An archive with a
    /// name that climbs out of its folder, or that names one path twice, refuses the whole. An
    /// archive `confirm` answers the caller may not read is one that is not there.
    pub(super) fn extracted(
        &self,
        workspace: WorkspaceId,
        arguments: &Map<String, Value>,
        confirm: &FilesConfirm<'_>,
    ) -> Result<(String, Vec<Putting>, Vec<String>), String> {
        let path = joined(&folder(arguments, "folder")?, &word(arguments, "entry")?);
        let into = word(arguments, "to")?.trim_matches('/').to_owned();
        let mut found = None;
        tilo_rt::app()
            .block_on(self.workspaces.puts().read(workspace, &mut |tree| {
                let archive = read_by_archive(tree, EXTRACT, arguments);
                let mut tree = archive.confirmed(tree, confirm)?;
                found = Some(tree.file_at(&path)?.content);
                Ok(Value::Null)
            }))
            .map_err(|error| error.to_string())??;
        let bytes = match found.flatten() {
            Some(address) => self.content(workspace, &address)?,
            None => Vec::new(),
        };
        let room = tempfile::tempdir().map_err(scratch)?;
        // Named as the archive is, so its kind is read from its name before its first bytes.
        let archive = room.path().join(split(&path).1);
        std::fs::write(&archive, bytes).map_err(scratch)?;
        let (mut puttings, mut folders, mut seen) = (Vec::new(), Vec::new(), BTreeSet::new());
        let mut refused = None;
        let walked = tilo_archive::walk(&archive, &(), &mut |entry, reader| {
            let Some(rel) = entry.path.to_str().map(|rel| rel.trim_end_matches('/')) else {
                refused = Some(format!(
                    "“{}” is no name a file may have",
                    entry.path.display()
                ));
                return Ok(Flow::Stop);
            };
            let at = joined(&into, rel);
            if !seen.insert(at.clone()) {
                refused = Some(format!("the archive names {rel:?} twice"));
                return Ok(Flow::Stop);
            }
            match entry.kind {
                Kind::Directory => folders.push(at),
                Kind::File => {
                    let mut bytes = Vec::new();
                    reader.read_to_end(&mut bytes)?;
                    let hash = match self.kept(workspace, &bytes, &format!("{rel:?}")) {
                        Ok(hash) => hash,
                        Err(why) => {
                            refused = Some(why);
                            return Ok(Flow::Stop);
                        }
                    };
                    let (dir, name) = split(&at);
                    puttings.push(Putting {
                        content: format!("tilo.content:{hash}"),
                        hash,
                        dir: dir.to_owned(),
                        name: name.to_owned(),
                    });
                }
                // The tree holds no links: an archive's link is left out, as a device's
                // extract leaves out what would point elsewhere.
                _ => {}
            }
            Ok(Flow::Continue)
        });
        if let Some(why) = refused {
            return Err(why);
        }
        walked.map_err(|error| format!("{path:?} does not unpack: {error}"))?;
        let files: BTreeSet<String> = puttings
            .iter()
            .map(|putting| joined(&putting.dir, &putting.name))
            .collect();
        let in_the_way = |made: &String| {
            made.match_indices('/')
                .any(|(at, _)| made.get(..at).is_some_and(|above| files.contains(above)))
        };
        if let Some(made) = folders.iter().find(|made| in_the_way(made)) {
            return Err(format!(
                "the archive names a file where {made:?} has a folder"
            ));
        }
        Ok((into, puttings, folders))
    }

    /// `extract`'s change of the tree: the new folder with every file and folder of the archive
    /// in it, put as one change once the content is kept ([`Self::extracted`]), refused while
    /// something is at that path already.
    pub(super) fn extract_change(
        &self,
        workspace: WorkspaceId,
        arguments: &Map<String, Value>,
        (now, invocation): (u64, Option<tilo_actions::InvocationId>),
        confirm: &FilesConfirm<'_>,
    ) -> Result<TreeChange<'static>, String> {
        let (into, puttings, folders) = self.extracted(workspace, arguments, confirm)?;
        let sealing = self.sealing(workspace)?;
        let named = self.named_for_the_tree(workspace, sealing.as_ref(), puttings)?;
        self.same_keys(workspace, sealing.as_ref())?;
        Ok(Box::new(move |tree| {
            if tree.entry_at(&into).is_some() {
                return Err(format!("{into:?} is there already"));
            }
            let files: Vec<FileToPut<'_>> = named
                .iter()
                .map(|(putting, manifest, size)| FileToPut {
                    to: &putting.dir,
                    name: &putting.name,
                    hash: manifest,
                    size: *size,
                    mtime: now,
                })
                .collect();
            // Checked whole before anything is written; the folders after it are made
            // where no file of the archive is in the way.
            let placed = tree.put_files(&files)?;
            for made in std::iter::once(&into).chain(&folders) {
                let (parent, name) = made.rsplit_once('/').unwrap_or(("", made));
                tree.make_folder(parent, name, now)?;
            }
            Ok(json!({
                "action": EXTRACT,
                "into": into,
                "files": placed.len(),
                "invocation": invocation.map(|invocation| invocation.0.to_string()),
            }))
        }))
    }
}
