//! Run only in the disposable OS container of the codec qualification check.
//! Supply an unpublished manifest at its exact feed URL. The installed image's
//! catalogue, key, RPM database and upstream downloads are still authoritative.
#[path = "../tests/support/response.rs"]
mod response;

use std::fs;
use std::path::Path;
use std::process::ExitCode;
use tilo_extension::{Catalogue, Host, HttpError, Layout, Response, System, base_packages_sha256};

struct Candidate {
    url: String,
    manifest: Vec<u8>,
    signature: Vec<u8>,
}

impl Host for Candidate {
    fn http_open(&self, url: &str, offset: u64) -> Result<Box<dyn Response>, HttpError> {
        let bytes = if url == self.url {
            &self.manifest
        } else if url == format!("{}.sig", self.url) {
            &self.signature
        } else {
            return System.http_open(url, offset);
        };
        Ok(response::from_bytes(bytes, offset))
    }
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    if !Path::new("/run/.containerenv").exists() || Path::new("/run/systemd/system").exists() {
        return Err(
            "requires a disposable Podman container without a running system manager".into(),
        );
    }
    let layout = Layout::default();
    let catalogue = Catalogue::parse(
        &fs::read(layout.catalogue_dir().join("media-codecs.json"))?,
        "media-codecs",
    )?;
    let fingerprint = base_packages_sha256(&System.rpm_query_all(&layout)?);
    let candidate = Candidate {
        url: catalogue.manifest_url(&System.machine(), &fingerprint),
        manifest: fs::read("/candidate/media-codecs.json")?,
        signature: fs::read("/candidate/media-codecs.json.sig")?,
    };
    let code = tilo_extension::main(&candidate, &layout, &["install:media-codecs".into()]);
    Ok(ExitCode::from(u8::try_from(code)?))
}
