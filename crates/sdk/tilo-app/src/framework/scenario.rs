//! What the app is built for — a window someone uses, a past version, a
//! screenshot — and what its launch handed it.
//!
//! A view is built in one [`RunMode`]. Only a [`Live`](RunMode::Live) view
//! starts work that reaches outside the process: a mail engine, a socket, a
//! journal reader, a hardware probe. History rebuilds the same view for every
//! past version it previews ([`Past`](RunMode::Past)), and a screenshot
//! ([`Capture`](RunMode::Capture)) must come out the same on every machine,
//! so neither may.

use std::any::Any;
use std::rc::Rc;

/// What a view is built for. See the module docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMode {
    /// A window someone uses: real sources, and the work that keeps them
    /// current.
    Live,
    /// A past version, previewed read-only in History mode. The view is
    /// built again for every version shown; it starts nothing.
    Past,
    /// A screenshot (`--shots`, `--shots-dir`, `--responsive-matrix`): the
    /// scenario's fixtures instead of devices, networks and clocks, and
    /// nothing that reaches outside the process.
    Capture,
}

impl RunMode {
    /// Whether the view may start work that reaches outside the process.
    pub fn is_live(self) -> bool {
        self == Self::Live
    }
}

/// The arguments, the app's own options, the file and the playback handoff
/// a launch handed the
/// app.
#[derive(Default)]
pub(crate) struct Launched {
    /// The record selected by the host for this launch.
    pub(crate) record: Option<ui_app::resource::DocumentId>,
    pub(crate) arguments: Vec<String>,
    /// The services the host that mounts the app in-process lent it.
    pub(crate) lent: Lent,
    /// The item the launch asked to show ([`LaunchTarget::Record`]'s
    /// `reveal`), until a view that opens items has shown it.
    ///
    /// [`LaunchTarget::Record`]: ui_app::application::LaunchTarget::Record
    pub(crate) reveal: std::cell::RefCell<Option<String>>,
}

/// What an in-process host lent the app
/// ([`ProcessContext::lend`](ui_app::application::ProcessContext::lend)), each
/// taken once by the view or surface that uses it.
#[derive(Default)]
pub(crate) struct Lent(std::cell::RefCell<Vec<Box<dyn Any>>>);

impl Lent {
    pub(crate) fn new(services: Vec<Box<dyn Any>>) -> Self {
        Self(std::cell::RefCell::new(services))
    }

    /// The lent service of type `T`, once.
    pub(crate) fn take<T: 'static>(&self) -> Option<T> {
        let mut services = self.0.borrow_mut();
        let index = services.iter().position(|service| service.is::<T>())?;
        services
            .remove(index)
            .downcast::<T>()
            .ok()
            .map(|service| *service)
    }
}

/// What a root's views are built for and with.
#[derive(Clone)]
pub(crate) struct Run {
    pub(crate) mode: RunMode,
    /// The content store the host lent the window.
    content: Option<tilo_content::ContentStore>,
    /// What the launch that opened the window named.
    pub(crate) launched: Rc<Launched>,
    /// A private window: a profile thrown away with the process.
    pub(crate) private: bool,
    /// A view another app's window embeds, not a window of its own.
    pub(crate) embedded: bool,
    /// The names of the members, as the host's roster has them.
    pub(crate) people: super::People,
    /// Opens another record in this window, in a window someone uses.
    pub(crate) opener: Option<super::launch::OpenHere>,
}

impl Run {
    pub(crate) fn live(content: Option<tilo_content::ContentStore>) -> Self {
        Self {
            mode: RunMode::Live,
            content,
            launched: Rc::default(),
            private: false,
            embedded: false,
            people: super::People::new(None),
            opener: None,
        }
    }

    pub(crate) fn past() -> Self {
        Self {
            mode: RunMode::Past,
            ..Self::live(None)
        }
    }

    pub(crate) fn capture(content: Option<tilo_content::ContentStore>) -> Self {
        Self {
            mode: RunMode::Capture,
            ..Self::live(content)
        }
    }

    pub(crate) fn in_private(mut self, private: bool) -> Self {
        self.private = private;
        self
    }

    pub(crate) fn in_embedded(mut self, embedded: bool) -> Self {
        self.embedded = embedded;
        self
    }

    pub(crate) fn opening_with(mut self, opener: Option<super::launch::OpenHere>) -> Self {
        self.opener = opener;
        self
    }

    pub(crate) fn for_member(mut self, me: Option<&tilo_resource::MemberId>) -> Self {
        self.people = super::People::new(me);
        self
    }

    pub(crate) fn launched(mut self, launched: Launched) -> Self {
        self.launched = Rc::new(launched);
        self
    }

    pub(crate) fn content(&self) -> Option<tilo_content::ContentStore> {
        self.content.clone()
    }
}
