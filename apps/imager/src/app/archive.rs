//! A checksum file is an optional integrity check for a local archive.
//! It conveys no authority to install an OS or to read any other path.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::release::{DownloadControl, HeldImage, expand_local_image};

/// Native windows deliver a drag as one event per file. Keep the granted
/// handle, never reopen the first path when the second file arrives.
pub(super) struct DropPart {
    pub path: PathBuf,
    pub file: File,
    pub consecutive: bool,
}

impl DropPart {
    pub fn is_archive(&self) -> bool {
        crate::model::is_image_archive(&self.path)
    }
}

pub(super) fn dropped(files: &[PathBuf]) -> Option<(&Path, Option<&Path>)> {
    match files {
        [image] => Some((image, None)),
        [first, second] => {
            let (image, sums) = if crate::model::is_image_archive(first) {
                (first, second)
            } else {
                (second, first)
            };
            (crate::model::is_image_archive(image) && sums.file_name()? == "SHA256SUMS")
                .then_some((image, Some(sums)))
        }
        _ => None,
    }
}

pub(super) enum Failure {
    Manifest,
    Mismatch,
    Unpack(io::Error),
}

struct Checksums {
    archive: [u8; 32],
    sidecar: Option<[u8; 32]>,
}

fn expected(file: File, name: &str, raw: &str) -> Option<Checksums> {
    const LIMIT: u64 = 64 * 1024;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    if file.take(LIMIT + 1).read_to_string(&mut text).ok()? as u64 > LIMIT {
        return None;
    }
    let sidecar_name = format!("{raw}.sha256");
    let mut archive = None;
    let mut sidecar = None;
    for (hash, filename) in text.lines().filter_map(|line| line.split_once("  ")) {
        let entry = if filename == name {
            &mut archive
        } else if filename == sidecar_name {
            &mut sidecar
        } else {
            continue;
        };
        let mut digest = [0; 32];
        hex::decode_to_slice(hash, &mut digest).ok()?;
        if entry.replace(digest).is_some() {
            return None;
        }
    }
    Some(Checksums {
        archive: archive?,
        sidecar,
    })
}

struct HashingArchive {
    file: File,
    hash: Sha256,
}

impl Read for HashingArchive {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

pub(super) fn prepare(
    file: File,
    manifest: Option<File>,
    path: &Path,
    control: &DownloadControl,
    mut progress: impl FnMut(u64),
) -> Result<HeldImage, Failure> {
    let Some(manifest) = manifest else {
        return expand_local_image(file, control, |written, _| progress(written))
            .map_err(Failure::Unpack);
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Failure::Manifest)?;
    let raw = path
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or(Failure::Manifest)?;
    let checksums = expected(manifest, name, raw).ok_or(Failure::Manifest)?;
    // Hash the same bytes the decoder consumes, through the held descriptor.
    let mut archive = HashingArchive {
        file,
        hash: Sha256::new(),
    };
    let mut expanded = checksums.sidecar.map(|expected| (Sha256::new(), expected));
    let image = expand_local_image(&mut archive, control, |written, chunk| {
        // Include zeroes even when the temporary file stores them as holes.
        if let Some((hash, _)) = &mut expanded {
            hash.update(chunk);
        }
        progress(written);
    })
    .map_err(Failure::Unpack)?;
    if archive.hash.finalize()[..] != checksums.archive {
        return Err(Failure::Mismatch);
    }
    if let Some((hash, expected)) = expanded {
        // board-media.sh lists the hash of the .img.sha256 file. Recreate its
        // exact bytes without opening another path or rereading the disk.
        let line = format!("{}  {raw}\n", hex::encode(hash.finalize()));
        if Sha256::digest(line)[..] != expected {
            return Err(Failure::Mismatch);
        }
    }
    Ok(image)
}
