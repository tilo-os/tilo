//! Packages that run another app's code: each pins the exact module it was built against, ships
//! without it, and every package pinning one build shares one stored copy.

use std::collections::BTreeMap;
use std::io::Read;

use package_store::{Admission, BlobFetcher, PackageStore, StoreError};
use tilo_app_package::{BlobHash, BlobSink, BlobSource, Packed, SigningIdentity, pack};

use crate::support::{bytes, full_tapp, manifest, scratch};

const CHAT: &str = "so.tilo.chat";

#[allow(
    clippy::unnecessary_wraps,
    reason = "the store's admission callback returns a Result; this one never refuses"
)]
fn admit_all(_meta: &tilo_app_package::PackageMeta) -> Result<Admission, String> {
    Ok(Admission::default())
}

/// Chat at `version`, its module `module`.
fn chat(identity: &SigningIdentity, version: &str, module: &[u8]) -> (tempfile::TempDir, Packed) {
    packed(
        identity,
        CHAT,
        version,
        &BTreeMap::from([("bin/app", bytes(9, 2_000)), ("app.wasm", module.to_vec())]),
        None,
    )
}

/// The app `id`, built against Chat's module `chat_module`: it carries that module as its import
/// and its manifest pins it.
fn importer(
    identity: &SigningIdentity,
    id: &str,
    seed: u8,
    chat_module: &[u8],
) -> (tempfile::TempDir, Packed) {
    packed(
        identity,
        id,
        "1.0.0",
        &BTreeMap::from([
            ("bin/app", bytes(seed, 2_000)),
            ("app.wasm", bytes(seed.wrapping_add(1), 40_000)),
            ("imports/so.tilo.chat.wasm", chat_module.to_vec()),
        ]),
        Some(BlobHash::of(chat_module)),
    )
}

fn packed(
    identity: &SigningIdentity,
    id: &str,
    version: &str,
    files: &BTreeMap<&str, Vec<u8>>,
    pins_chat: Option<BlobHash>,
) -> (tempfile::TempDir, Packed) {
    let dir = scratch();
    for (rel, content) in files {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let mut manifest = manifest(identity, id, version);
    if let Some(pin) = pins_chat {
        manifest.uses.insert(CHAT.to_owned(), pin.to_hex());
    }
    let packed = pack(dir.path(), &manifest, identity).unwrap();
    (dir, packed)
}

/// The `.tapp` an importer is published as: its own payload, without the module it pins.
fn published(packed: &Packed) -> Vec<u8> {
    tilo_app_package::tapp::to_bytes_own(&packed.meta, packed).unwrap()
}

fn import_of(store: &PackageStore, id: &str) -> std::path::PathBuf {
    store
        .registry()
        .unwrap()
        .find(id)
        .unwrap()
        .payload_root
        .join("imports/so.tilo.chat.wasm")
}

/// Serves the blobs of the packages it holds, as a registry serves those of the packages it
/// reviewed; asking for any other fails, as a registry's 404 does.
struct Registry<'a> {
    holds: Vec<&'a Packed>,
    asked: std::sync::Mutex<Vec<BlobHash>>,
}

impl BlobFetcher for Registry<'_> {
    fn fetch(&self, hashes: &[BlobHash], sink: &mut dyn BlobSink) -> std::io::Result<()> {
        self.asked.lock().unwrap().extend_from_slice(hashes);
        for hash in hashes {
            let blob = self
                .holds
                .iter()
                .find_map(|packed| packed.open_blob(hash).ok().flatten())
                .ok_or_else(|| std::io::Error::other(format!("the registry has no blob {hash}")))?;
            sink.accept(hash, blob.len, &mut blob.reader.take(blob.len))?;
        }
        Ok(())
    }
}

tilo_test_env::scenario! {
    fn imports_are_pinned_fetched_and_shared;

    phase an_importer_keeps_running_the_build_it_pins_after_the_used_app_updates;
    {
        let root = scratch();
        let store = PackageStore::at(root.path());
        let identity = SigningIdentity::generate();
        let first = bytes(1, 60_000);
        let second = bytes(2, 64_000);
        let (_chat1_dir, chat1) = chat(&identity, "1.0.0", &first);
        let (_calendar_dir, calendar) = importer(&identity, "so.tilo.calendar", 10, &first);
        let (_settings_dir, settings) = importer(&identity, "so.tilo.settings", 20, &first);
        let published_calendar = published(&calendar);
        assert!(
            published_calendar.len() < full_tapp(&calendar).len(),
            "the published package leaves Chat's module out"
        );
        store.install(full_tapp(&chat1).as_slice(), admit_all, None).unwrap();
        // Chat's build is in the store already, so nothing is fetched.
        let installed = store.install(published_calendar.as_slice(), admit_all, None).unwrap();
        assert_eq!(installed.blobs_fetched, 0);
        store.install(published(&settings).as_slice(), admit_all, None).unwrap();

        // One file holds that build of Chat, and both importers run it.
        let shared = store.layout().module(&BlobHash::of(&first));
        assert_eq!(std::fs::read(&shared).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let inode = std::fs::metadata(&shared).unwrap().ino();
            for id in ["so.tilo.calendar", "so.tilo.settings"] {
                assert_eq!(
                    std::fs::metadata(import_of(&store, id)).unwrap().ino(),
                    inode,
                    "{id} links the one stored copy"
                );
            }
        }

        // Chat updates. Calendar still runs the build it was made with, unchanged on disk and
        // still the bytes its signature names.
        let (_chat2_dir, chat2) = chat(&identity, "2.0.0", &second);
        store.install(full_tapp(&chat2).as_slice(), admit_all, None).unwrap();
        store.collect_garbage().unwrap();
        for id in ["so.tilo.calendar", "so.tilo.settings"] {
            assert_eq!(std::fs::read(import_of(&store, id)).unwrap(), first, "{id}");
            let row = store.registry().unwrap().find(id).cloned().unwrap();
            let report = package_store::integrity::verify(&row, &row.payload_root).unwrap();
            assert!(report.faults.is_empty() && report.unexpected.is_empty(), "{id}: {report:?}");
        }
        assert!(shared.exists(), "the build two installed apps pin stays");

        // Once nothing pins that build, it goes.
        store.remove("so.tilo.calendar", true).unwrap();
        store.collect_garbage().unwrap();
        assert!(shared.exists(), "Settings still pins it");
        store.remove("so.tilo.settings", true).unwrap();
        store.collect_garbage().unwrap();
        assert!(!shared.exists(), "no package pins it any more");
    }

    phase a_missing_import_fails_the_install_naming_the_app_and_its_build;
    {
        let root = scratch();
        let store = PackageStore::at(root.path());
        let identity = SigningIdentity::generate();
        let module = bytes(3, 50_000);
        let (_chat_dir, chat1) = chat(&identity, "1.0.0", &module);
        let (_calendar_dir, calendar) = importer(&identity, "so.tilo.calendar", 30, &module);
        let tapp = published(&calendar);
        let pin = BlobHash::of(&module);

        // No registry to fetch it from, and not in the store.
        let error = store.install(tapp.as_slice(), admit_all, None).unwrap_err();
        let StoreError::MissingImport { package, used, module: missing, .. } = &error else {
            panic!("not a missing import: {error}");
        };
        assert_eq!((package.as_str(), used.as_str(), *missing), ("so.tilo.calendar", CHAT, pin));
        let said = error.to_string();
        assert!(
            said.contains("so.tilo.calendar")
                && said.contains(CHAT)
                && said.contains(&pin.to_hex())
                && said.contains("is not installed"),
            "{said}"
        );
        assert!(store.registry().unwrap().find("so.tilo.calendar").is_none(), "nothing is selected");

        // A registry that does not offer that build: the same refusal, with its reason.
        let (_other_dir, other) = chat(&identity, "2.0.0", &bytes(4, 50_000));
        let elsewhere = Registry { holds: vec![&other], asked: std::sync::Mutex::default() };
        let error = store.install(tapp.as_slice(), admit_all, Some(&elsewhere)).unwrap_err();
        assert!(
            matches!(&error, StoreError::MissingImport { used, .. } if used == CHAT),
            "{error}"
        );
        assert!(error.to_string().contains("fetching it failed"), "{error}");
        assert!(store.registry().unwrap().find("so.tilo.calendar").is_none());

        // The registry that reviewed that build of Chat serves it, and the install fetches it,
        // and nothing else: the package carries the rest itself.
        let reviewed = Registry { holds: vec![&chat1], asked: std::sync::Mutex::default() };
        let installed = store.install(tapp.as_slice(), admit_all, Some(&reviewed)).unwrap();
        assert_eq!(*reviewed.asked.lock().unwrap(), vec![pin]);
        assert_eq!(installed.blobs_fetched, 1);
        assert_eq!(std::fs::read(import_of(&store, "so.tilo.calendar")).unwrap(), module);
    }
}
