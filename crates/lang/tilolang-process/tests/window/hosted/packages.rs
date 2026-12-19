//! The app packages the tests open: where each lives, and the one build of it this process keeps.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use tilolang_tilo::bundle::Bundle;

use super::{
    CHAT, DETAILBOX, DIRTYBOX, FIELDBOX, GALLERY, HANDMADE, JOBPRESS, NOTES, OPENBY, RICHBODY,
    SIGNED, SIZES, SOUND, STATEBOX, TASKS, TODAY,
};

/// The package in `dir` (from this crate's), built with the packages it uses.
///
/// Built once for the process, as an app is built once when it is installed: a window opens the
/// bundle the install left on the disk and compiles no source, so a test that opens the app again
/// compiles none either, and what it measures is the window's opening rather than the compiler's.
pub(super) fn package(dir: &'static str) -> Arc<Bundle> {
    static BUILT: OnceLock<Mutex<std::collections::HashMap<&'static str, Arc<Bundle>>>> =
        OnceLock::new();
    let built = BUILT.get_or_init(Default::default);
    let mut built = built.lock().expect("the packages' build cache");
    Arc::clone(built.entry(dir).or_insert_with(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        let (dirs, platform) = ordered(&path);
        let compiled =
            tilolang::source::compile_dirs(&dirs, &platform, &mut tilolang::OsEntropy::default())
                .expect("the packages compile");
        let (package, used) = compiled.split_last().expect("the package is built last");
        Arc::new(Bundle::new(
            &package.compiled,
            used.iter().map(|used| &used.compiled),
        ))
    }))
}

/// A later build of the package in `dir`, compiled again with `edit` applied to its source
/// against its ids lock: what `tilolang dev` hands a running window when the source is saved.
pub(super) fn later(dir: &'static str, edit: impl Fn(&str) -> String) -> Bundle {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let (dirs, platform) = ordered(&path);
    let (dir, used) = dirs.split_last().expect("the package is built last");
    let mut entropy = tilolang::OsEntropy::default();
    let used = tilolang::source::compile_dirs(used, &platform, &mut entropy).expect("they compile");
    let mut source = tilolang::PackageSource::read_dir(dir).expect("the package reads");
    for file in &mut source.files {
        file.text = edit(&file.text);
    }
    let imports: Vec<_> = platform
        .into_iter()
        .chain(used.iter().map(|used| used.compiled.meta.clone()))
        .collect();
    let ids = tilolang::source::read_ids(dir).expect("the ids lock reads");
    let compiled = tilolang::compile_package_source_with(&source, &ids, &imports, &mut entropy)
        .unwrap_or_else(|diagnostics| panic!("the edit compiles: {diagnostics:?}"));
    Bundle::new(&compiled, used.iter().map(|used| &used.compiled))
}

/// The package directories `path` needs, dependencies first, and the platform's packages its
/// imports name where no directory holds them: an app is built against those as an install
/// builds it.
fn ordered(path: &Path) -> (Vec<std::path::PathBuf>, Vec<tilolang::PackageMeta>) {
    let mut platform = tilolang_tilo::platform::platform_packages().expect("the platform reads");
    // The apps beside them that are not tilolang sources: a native app's committed surface is
    // what a package naming it compiles against, as an install builds it (a device's migrations).
    let apps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl");
    for native in tilolang_tilo::catalogue::native_apps(&[apps]).expect("the native apps read") {
        if !platform.iter().any(|known| known.app == native.app) {
            platform.push(native);
        }
    }
    let dirs =
        tilolang::source::dependency_order_with(path, &[], &tilolang::source::apps_of(&platform))
            .expect("the packages resolve");
    (dirs, platform)
}

/// Where the package of the app `app` is, from this crate's: the apps the tests open are
/// shipped with it, and the rich body is their `tests/` one.
pub(super) fn package_of(app: &str) -> &'static str {
    match app {
        NOTES => "../../../apps/tl/notes",
        RICHBODY => "tests/window/richbody",
        SIGNED => "tests/window/signed",
        FIELDBOX => "tests/window/fieldbox",
        DIRTYBOX => "tests/window/dirtybox",
        DETAILBOX => "tests/window/detailbox",
        STATEBOX => "tests/window/statebox",
        "so.tilo.typst-editor" => "../../../apps/tl/typst-editor",
        OPENBY => "tests/window/openby",
        HANDMADE => "tests/window/handmade",
        JOBPRESS => "tests/window/jobpress",
        SOUND => "tests/window/sound",
        SIZES => "tests/window/sizes",
        "so.tilo.lang.prefs" => "tests/window/prefs",
        TASKS => "../../../apps/tl/tasks",
        GALLERY => "../../../apps/tl/gallery",
        CHAT => "../../../apps/tl/chat",
        "so.tilo.assistant" => "../../../apps/tl/assistant",
        TODAY => "../../../apps/tl/today",
        "so.tilo.lang.discussion" => "../../../apps/tl/discussion",
        "so.tilo.lang.counter" => "../../../apps/tl/counter",
        "so.tilo.terminal" => "../../../apps/tl/terminal",
        "so.tilo.lang.board" => "../../../apps/tl/board",
        "so.tilo.mail" => "../../../apps/tl/mail",
        "so.tilo.camera" => "../../../apps/tl/camera",
        "so.tilo.calendar" => "../../../apps/tl/calendar",
        "so.tilo.contacts" => "../../../apps/tl/contacts",
        "so.tilo.remote" => "../../../apps/tl/remote",
        "so.tilo.word-processor" => "../../../apps/tl/word-processor",
        "so.tilo.ebook" => "../../../apps/tl/ebook",
        "so.tilo.pdf-viewer" => "../../../apps/tl/pdf",
        "so.tilo.diffmerge" => "../../../apps/tl/diffmerge",
        "so.tilo.hex-editor" => "../../../apps/tl/hex-editor",
        "so.tilo.code-editor" => "../../../apps/tl/code-editor",
        "so.tilo.shortcuts" => "../../../apps/tl/shortcuts",
        "so.tilo.db-client" => "../../../apps/tl/db-client",
        "so.tilo.lang.views" => "../../../apps/tl/views",
        "so.tilo.lang.grid" => "tests/window/grid",
        "so.tilo.lang.asking" => "tests/window/asking",
        "so.tilo.lang.reaching" => "tests/window/reaching",
        "so.tilo.lang.interaction" => "tests/window/interaction",
        "so.tilo.lang.mentions" => "tests/window/mentions",
        "so.tilo.lang.ticking" => "tests/window/ticking",
        "so.tilo.lang.private-places" => "tests/window/private_places",
        "test.letters" => "../tilolang/tests/fixtures/letters",
        "t.totp" => "tests/window/secret",
        "so.tilo.poker" => "../../../apps/tl/poker",
        "so.tilo.calculator" => "../../../apps/tl/calculator",
        "so.tilo.slides" => "../../../apps/tl/slides",
        "so.tilo.passwords" => "../../../apps/tl/passwords",
        "so.tilo.store" => "../../../apps/tl/store",
        "so.tilo.photos" => "../../../apps/tl/photos",
        other => panic!("no test package is {other}"),
    }
}
