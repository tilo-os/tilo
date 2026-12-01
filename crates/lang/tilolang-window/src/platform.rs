//! The platform a window with nothing on screen stands on: the packages it loads, the words its
//! window speaks, the clock and zone it reads and the content its apps keep. `tilolang
//! layout-check` lays its windows out on it, a browser page runs its apps on it, and the cost
//! example runs its instances on it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tilo_clipboard::{ClipboardBackend, ClipboardImage, ClipboardTarget};
use tilo_content::ContentStore;
use tilolang_runtime::blob::FileValue;
use tilolang_tilo::host::Host;
use tilolang_tilo::instance::{GlobalLocale, Locale, Platform, Publication};
use tilolang_tilo::publish::{Planner, Publications};
use tilolang_tilo::tilolang::Compiled;

/// A window with nothing on screen shares the toolkit's catalogues, language and region formats
/// on its thread. It runs no desktop settings watcher and reads no on-disk language packs, so
/// `words_revision` reflects only in-process `I18nManager` or region-format changes and cannot
/// notice an external catalogue changing while running.
static WEB_LOCALE: GlobalLocale = tilo_app_window::platform_locale!(GlobalLocale);

/// The compiled packages an instance loads: the app and what it uses, the app last; and the
/// packages it uses as metadata: the native apps' it calls (`use so.tilo.session as session`),
/// whose actions run at their own action APIs, and the platform's (the device's, Settings') whose
/// published resources it reads.
pub struct Packages {
    pub compiled: Rc<Vec<Compiled>>,
    pub platform: Vec<tilolang_tilo::tilolang::PackageMeta>,
    /// The clipboard its apps copy to and paste from: the browser's on a page, the page's own in
    /// memory when nothing lays it out.
    clipboard: Arc<dyn ClipboardBackend>,
    /// The content its apps keep and read: the file an action makes of what it holds
    /// (`File.of_text`), kept in memory, as a window laid out or run with nothing on disk holds
    /// it.
    content: ContentStore,
    /// The instant its windows read `now` as, for a run that measures against one moment; `None`
    /// reads the device's.
    now: Option<String>,
    /// Whether it publishes what its host holds while its windows run, as an app host does.
    publish: bool,
    /// The providers each window runs beside its app ([`crate::services`]), made fresh for it.
    services: Vec<crate::services::MakeService>,
    /// The capabilities each app's package asks for, by app: the grants a provider admits its
    /// calls by.
    grants: std::collections::HashMap<String, Vec<String>>,
}

impl Packages {
    /// The packages a window of a page runs, with the page's browser clipboard.
    #[must_use]
    pub fn new(
        compiled: Rc<Vec<Compiled>>,
        platform: Vec<tilolang_tilo::tilolang::PackageMeta>,
    ) -> Self {
        Self {
            compiled,
            platform,
            clipboard: page_clipboard(),
            content: ContentStore::memory(),
            now: None,
            publish: false,
            services: Vec::new(),
            grants: std::collections::HashMap::new(),
        }
    }

    /// The same packages, each window of them running the providers `services` make beside its
    /// app, as the session runs them for a person: what its app changes of theirs, through their
    /// own actions, it reads back from them.
    #[must_use]
    pub fn serving(mut self, services: Vec<crate::services::MakeService>) -> Self {
        self.services = services;
        self
    }

    /// The same packages, `app`'s package asking for the capabilities `grants` (as its manifest
    /// declares them), which a provider admits that app's calls by.
    #[must_use]
    pub fn granting(mut self, app: &str, grants: Vec<String>) -> Self {
        self.grants.insert(app.to_owned(), grants);
        self
    }

    /// The providers a window of `app` runs beside it: `None` when its package uses no platform
    /// package. A package that uses one carries what it calls of it even where no provider
    /// stands here for that package, so the window has an invoker and its presses carry.
    pub(crate) fn served(
        &self,
        app: &str,
    ) -> Result<Option<crate::services::Providers>, String> {
        let uses = self
            .compiled
            .iter()
            .find(|compiled| compiled.meta.app == app)
            .map(|compiled| compiled.meta.uses.clone())
            .unwrap_or_default();
        let grants = self.grants.get(app).map_or(&[][..], Vec::as_slice);
        Ok(
            crate::services::Served::new(app, &uses, grants, &self.services)?
                .map(crate::services::Providers::new),
        )
    }

    /// The same packages, with `clipboard` in place of the page's: what a test hands a page to
    /// see what its apps copy and paste.
    #[must_use]
    pub fn with_clipboard(mut self, clipboard: Arc<dyn ClipboardBackend>) -> Self {
        self.clipboard = clipboard;
        self
    }

    /// The same packages, reading `now` as every window's current instant, for a run that
    /// measures against one moment.
    #[must_use]
    pub fn with_now(mut self, now: impl Into<String>) -> Self {
        self.now = Some(now.into());
        self
    }

    /// The same packages, publishing what its host holds while its windows run, as an app host
    /// does: what a run that measures an open app's cost counts.
    #[must_use]
    pub fn publishing(mut self) -> Self {
        self.publish = true;
        self
    }
}

/// What a window publishes while it runs: the workspace's documents and their actions, kept up to
/// date change by change.
struct Published {
    host: Host,
    planner: Arc<dyn Planner>,
    publications: RefCell<Publications>,
}

impl Publication for Published {
    fn update(&self) {
        self.publications
            .borrow_mut()
            .update(&self.host, &self.planner);
    }

    fn pending(&self) -> bool {
        // Nothing is read off the frame: the store answers every read as it is made.
        false
    }

    fn behind(&self) -> bool {
        self.publications.borrow().behind(&self.host)
    }
}

/// The clipboard a page copies to: the browser's, the one the Rust apps of the page copy to
/// and paste from ([`tilo_clipboard::system`]); a page laid out with no browser keeps it in its
/// own memory, so laying a window out never touches a person's clipboard.
fn page_clipboard() -> Arc<dyn ClipboardBackend> {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        tilo_clipboard::system()
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        Arc::new(tilo_clipboard::InProcessClipboard::default())
    }
}

/// What a pasted image's media type is, from the type the selection offers.
fn image_of(image: &ClipboardImage) -> (String, Vec<u8>) {
    (image.mime.to_owned(), image.bytes.clone())
}

impl Platform for Packages {
    /// A page's home is the workspace's, and stands empty until it is served: `~` answers an
    /// empty folder, so Files opens on it rather than on the refusal a host with no files gives.
    fn list_files(&self, path: &str) -> Result<Vec<tilolang_runtime::files::Entry>, String> {
        if path.trim_end_matches('/') == "~" {
            return Ok(Vec::new());
        }
        Err(tilolang_runtime::files::NO_FILES.to_owned())
    }
    fn load(&self, host: &Host) -> u64 {
        // A page runs no session: nothing of the platform's apps is published here, so each
        // reads as its type starts — a view over the sound, the battery or the drives lays out
        // as it does on a computer without them, and draws the empty state the app writes for
        // one, rather than waiting for a reading no host here hands in.
        for meta in &self.platform {
            if let Err(error) = host.runtime().load_foreign(meta.clone()) {
                eprintln!("tilolang: a platform package did not load: {error}");
            }
            host.runtime().set_app_absent(&meta.app);
        }
        for (published, ty) in tilolang_tilo::platform::platform_roots() {
            if !self
                .platform
                .iter()
                .any(|meta| ty.starts_with(&format!("{}#", meta.app)))
            {
                continue;
            }
            // What a new install starts from is a reading the page does have (a language and a
            // region), and it stands over the app's absence.
            let reading = tilolang_tilo::platform::platform_root_defaults(&published);
            if reading == "{}" {
                continue;
            }
            match tilolang_tilo::runtime::ResourceRef::parse_id(&published, &ty) {
                // A root the host reads in its own workspace (its members) reads as it is there.
                Some(target) if host.reads_in_workspace(&target) => {}
                Some(target) => {
                    if let Err(error) = host.runtime().set_reading(&target, reading) {
                        eprintln!("tilolang: `{published}` reads nothing: {error}");
                    }
                }
                None => eprintln!("tilolang: `{published}` names no resource"),
            }
        }
        for compiled in self.compiled.iter() {
            if let Err(error) = host.load_compiled(compiled) {
                eprintln!("tilolang: a package did not load: {error}");
            }
        }
        0
    }

    fn locale(&self) -> Option<&dyn Locale> {
        Some(&WEB_LOCALE)
    }

    fn phrase(&self, id: &str, args: &[(String, String)]) -> String {
        tilo_app_window::i18n::phrase(id, args)
    }

    /// The words of the window that speaks `language`: a workspace's page draws several windows
    /// on one thread, each in the language its own package ships.
    fn phrase_in(&self, language: &str, id: &str, args: &[(String, String)]) -> String {
        tilo_app_window::i18n::phrase_in(language, id, args)
    }

    fn now(&self) -> String {
        self.now
            .clone()
            .unwrap_or_else(tilolang_tilo::instance::wall_now)
    }

    fn moment(&self) -> tilolang_tilo::instance::Zoned {
        tilolang_tilo::instance::wall_moment()
    }

    /// `clipboard.copy` and `clipboard.copy_image`: the browser offers a page a text copy inside
    /// the person's click and nothing else, so a text is offered as the person's copy and an image
    /// answers false, as a device that carries no image does.
    fn copy_clipboard(&self, mime: &str, bytes: &[u8]) -> bool {
        if mime != "text/plain" {
            return false;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        self.clipboard.set_text(ClipboardTarget::Clipboard, text)
    }

    /// `clipboard.copy_secret`: the browser's clipboard as the page's secret copy, as a Rust app's
    /// on the web is. A page can neither mark it nor wait to take it off again, so it pastes as
    /// the person copied it and stays until the next copy.
    fn copy_secret_clipboard(&self, text: &str, clear_after: std::time::Duration) -> bool {
        let _ = clear_after;
        self.clipboard.set_secret_text(text)
    }

    /// `clipboard.paste` and `clipboard.paste_image`: what the person's selection holds, read
    /// from the browser's clipboard events; outside one a read answers nothing, as a page that
    /// was not granted it does.
    fn paste_clipboard(&self, types: &[&str]) -> Option<(String, Vec<u8>)> {
        for wanted in types {
            if *wanted == "text/plain" {
                if let Some(text) = self.clipboard.text(ClipboardTarget::Clipboard) {
                    return Some(((*wanted).to_owned(), text.into_bytes()));
                }
                continue;
            }
            if let Some(image) = self.clipboard.image()
                && wanted.eq_ignore_ascii_case(image.mime)
            {
                return Some(image_of(&image));
            }
        }
        None
    }

    /// The content at `hash`, when this host holds it: a file an action reads (`.text()`), and a
    /// scenario's file a view shows.
    fn read_content(&self, hash: &str) -> Option<Vec<u8>> {
        self.content.read(hash)
    }

    /// A piece of the content at `hash`, read only: the store opens from the chunk the piece
    /// begins in, never the whole file for one piece.
    fn read_content_range(&self, hash: &str, from: u64, length: u64) -> Option<Vec<u8>> {
        self.content
            .read_range(hash, from, length)
            .ok()
            .map(|(_, bytes)| bytes)
    }

    /// `File.of_text` and what else makes a file of what it holds: its bytes are kept in this
    /// host's own store, so a file a scenario makes is one its views read.
    fn keep_content(&self, name: &str, media: &str, bytes: &[u8]) -> Result<FileValue, String> {
        let hash = self
            .content
            .put(bytes)
            .map_err(|error| format!("`{name}` could not be kept: {error}"))?;
        Ok(FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }

    /// `file.save`: the page downloads the bytes under the name the app offers, as the page's
    /// Rust apps save. A browser grants a page a picker inside the person's click and nowhere
    /// else, so a save is the browser's download and never a chooser to wait for.
    ///
    /// # Errors
    ///
    /// Why the browser did not start the download, or that this window saves nothing at all.
    fn save_file(
        &self,
        request: &tilolang_tilo::runtime::blob::SaveRequest,
        content: &[u8],
    ) -> Result<tilolang_tilo::runtime::blob::Saved, String> {
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return tilo_dialogs::download(&request.name, content).map(|()| {
            tilolang_tilo::runtime::blob::Saved::At {
                to: String::new(),
                reference: None,
            }
        });
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            let _ = (request, content);
            Err("a window laid out with nothing on disk saves no files".to_owned())
        }
    }

    /// `file.choose`: a page cannot answer one. The browser's picker answers a promise, and the
    /// runtime asks for the chosen files before the action that asked can go on: a file reaches
    /// a page by the person dropping it on the window, or is read from the page's own content.
    ///
    /// # Errors
    ///
    /// Always, saying what a page offers instead.
    fn choose_files(
        &self,
        request: &tilolang_tilo::runtime::blob::FileRequest,
    ) -> Result<Vec<FileValue>, String> {
        let _ = request;
        Err("a browser page cannot open a file chooser here: drop the file on the window, or open it from the workspace's files".to_owned())
    }

    fn waker(&self) -> tilolang_tilo::background::Waker {
        Arc::new(|| {})
    }

    fn publish(&self, host: &Host) -> Option<Box<dyn Publication>> {
        if !self.publish {
            return None;
        }
        let planner: Arc<dyn Planner> = Arc::new(host.handle());
        let mut publications = Publications::new(host);
        publications.update(host, &planner);
        Some(Box::new(Published {
            host: host.clone(),
            planner,
            publications: RefCell::new(publications),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Restores thread-local region formats, clock zone and i18n state (including an unset
    /// `person_locale` override) even if an assertion fails.
    struct ThreadLocaleGuard {
        prev_locale: String,
        prev_person: Option<String>,
    }

    impl ThreadLocaleGuard {
        fn enter(person: Option<&str>) -> Self {
            tilo_app_window::i18n::ensure();
            Self {
                prev_locale: tilo_ui_base::i18n::I18nManager::current_locale(),
                prev_person: tilo_ui_base::i18n::set_person_locale(person),
            }
        }
    }

    impl Drop for ThreadLocaleGuard {
        fn drop(&mut self) {
            let _ = tilo_ui_base::i18n::set_person_locale(self.prev_person.as_deref());
            tilo_ui_base::i18n::I18nManager::set_locale(&self.prev_locale);
            tilo_ui_base::format::region::install_here(None, None);
        }
    }

    /// The web / layout-check host agrees with every other host on the shared table of dates,
    /// times, clocks, week starts and German typed dates, and moves `words_revision` on
    /// in-process display locale changes.
    #[test]
    fn a_web_packages_dates_week_and_language_agree_with_every_other_host() {
        use tilolang_tilo::instance::testing::{
            LocalAgreementHost, assert_platform_agrees, compile_probe,
        };

        let _guard = ThreadLocaleGuard::enter(Some("en-US"));
        tilo_ui_base::i18n::I18nManager::set_locale("en-US");

        let (compiled, actions) = compile_probe();
        let platform = Rc::new(Packages::new(Rc::new(vec![compiled]), Vec::new()));
        let utc = tilo_ui_base::clock::Zone::of(tilo_ui_base::format::TimeZone::UTC);
        let mut harness = LocalAgreementHost::open(
            "Packages",
            Rc::clone(&platform) as Rc<dyn Platform>,
            move |formats| {
                tilo_ui_base::format::region::install_here(Some(formats), Some(utc.clone()));
            },
            |locale| {
                let _ = tilo_ui_base::i18n::set_person_locale(Some(locale));
            },
        );
        assert_platform_agrees(&mut harness, &actions);

        let catalog_rev = || {
            platform
                .words_revision()
                .wrapping_sub(tilo_ui_base::format::region::revision())
        };
        let rev_before = catalog_rev();
        tilo_ui_base::i18n::I18nManager::set_locale("de-DE");
        assert_ne!(
            catalog_rev(),
            rev_before,
            "switching display locale moves words_revision"
        );
    }

    /// A clipboard the browser refused: nothing written, nothing read back, as a page outside
    /// the person's click.
    #[derive(Default)]
    struct Refusing;

    impl ClipboardBackend for Refusing {
        fn set_text(&self, _: ClipboardTarget, _: &str) -> bool {
            false
        }

        fn text(&self, _: ClipboardTarget) -> Option<String> {
            None
        }

        fn name(&self) -> &'static str {
            "refusing"
        }
    }

    /// A selection holding one image, as a screenshot or a picture copied in a browser.
    struct Holding(ClipboardImage);

    impl ClipboardBackend for Holding {
        fn set_text(&self, _: ClipboardTarget, _: &str) -> bool {
            false
        }

        fn text(&self, _: ClipboardTarget) -> Option<String> {
            None
        }

        fn image(&self) -> Option<ClipboardImage> {
            Some(ClipboardImage {
                mime: self.0.mime,
                bytes: self.0.bytes.clone(),
            })
        }

        fn name(&self) -> &'static str {
            "holding"
        }
    }

    fn page(clipboard: Arc<dyn ClipboardBackend>) -> Packages {
        Packages::new(Rc::new(Vec::new()), Vec::new()).with_clipboard(clipboard)
    }

    #[test]
    fn a_page_copies_text_and_pastes_it_back() {
        let packages = page(Arc::new(tilo_clipboard::InProcessClipboard::default()));
        assert!(
            packages.copy_clipboard("text/plain", "42".as_bytes()),
            "the app's text is the person's copy"
        );
        assert_eq!(
            packages.paste_clipboard(&["text/plain"]),
            Some(("text/plain".to_owned(), b"42".to_vec()))
        );
        assert!(
            !packages.copy_clipboard("image/png", b"\x89PNG"),
            "a page offers a text copy and no image"
        );
    }

    #[test]
    fn a_copy_the_browser_refuses_answers_false_and_a_paste_nothing() {
        let packages = page(Arc::new(Refusing));
        assert!(
            !packages.copy_clipboard("text/plain", "42".as_bytes()),
            "a copy outside the person's click is refused, and the action is told so"
        );
        assert_eq!(
            packages.paste_clipboard(&["text/plain", "image/png"]),
            None,
            "a read outside a clipboard event is granted nothing"
        );
    }

    #[test]
    fn an_image_the_selection_holds_pastes_under_its_media_type() {
        let packages = page(Arc::new(Holding(ClipboardImage {
            mime: "image/png",
            bytes: vec![0x89, b'P', b'N', b'G'],
        })));
        assert_eq!(
            packages.paste_clipboard(&["image/png", "image/jpeg"]),
            Some(("image/png".to_owned(), vec![0x89, b'P', b'N', b'G'])),
            "an image pastes as its bytes under the type it was offered as"
        );
    }
}
