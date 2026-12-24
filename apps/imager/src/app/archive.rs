//! A checksum file is an optional integrity check for a local archive.
//! It conveys no authority to install an OS or to read any other path.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::release::{DownloadControl, HeldImage, expand_local_image};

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

fn expected(file: File, name: &str) -> Option<[u8; 32]> {
    const LIMIT: u64 = 64 * 1024;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    if file.take(LIMIT + 1).read_to_string(&mut text).ok()? as u64 > LIMIT {
        return None;
    }
    let mut entries = text.lines().filter_map(|line| {
        let (hash, filename) = line.split_once("  ")?;
        (filename == name).then_some(hash)
    });
    let mut digest = [0; 32];
    hex::decode_to_slice(entries.next()?, &mut digest).ok()?;
    entries.next().is_none().then_some(digest)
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
    progress: impl FnMut(u64),
) -> Result<HeldImage, Failure> {
    let Some(manifest) = manifest else {
        return expand_local_image(file, control, progress).map_err(Failure::Unpack);
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Failure::Manifest)?;
    let digest = expected(manifest, name).ok_or(Failure::Manifest)?;
    // Hash the same bytes the decoder consumes, through the held descriptor.
    let mut archive = HashingArchive {
        file,
        hash: Sha256::new(),
    };
    let image = expand_local_image(&mut archive, control, progress).map_err(Failure::Unpack)?;
    if archive.hash.finalize()[..] != digest {
        return Err(Failure::Mismatch);
    }
    Ok(image)
}
