//! A live document outlives its app connection. The shell names the local item it
//! expects on a replacement connection. The old and new instances must independently
//! name that item and its local person before the engine can change hands.

use super::{AppWindow, Connection, ToApp, Value, t, wire};
use std::sync::Arc;
use tilo_page_engine::codec::{self, Ask};
use tilo_ui_base::LocalState;
use tilo_webview::PageActor;
use ui::widget::{
    Banner, BannerNotice, Image,
    arrange::{Fit, Stack},
};

/// The ordinary page on the last local draw. Hold the engine's existing
/// allocation without making a copy each frame or keeping a second engine.
struct DrawnPage {
    engine: std::sync::Weak<dyn tilo_webview::WebViewEngine>,
    address: String,
    frame: tilo_webview::Frame,
}

#[derive(Default, PartialEq, Eq)]
enum Document {
    #[default]
    Unopened,
    Opening(PageActor),
    Serving(PageActor, String),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Binding {
    document: Document,
    /// The host's check of this connection's actual peer. A socket may have
    /// unread commands even though its sender has already exited.
    closed: Option<Box<dyn Fn() -> bool>>,
    /// On the replacement only. It owns no page until both sides match.
    expected: Option<(PageActor, String)>,
    /// Unsubmitted text the host has never seen. Escape restores its own value.
    pub(super) draft: Option<String>,
    drawn: Option<DrawnPage>,
    paused: Option<LocalState<Option<BannerNotice>>>,
    /// A picker thread holds this until it has answered its own engine.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) choosing: Arc<()>,
}

fn owner(by: &wire::PageInvoker) -> Option<PageActor> {
    if !by.local_owner
        || by.device.is_some()
        || by.access != wire::PageAccess::Operate
        || by.actor.person_id().is_none_or(str::is_empty)
    {
        return None;
    }
    PageActor::handle(&by.actor)
}

/// Both the page URI and the address field can carry a literal or
/// an optional text value. Compare the exact committed address.
fn address_text(value: &Value) -> Option<&str> {
    let value = match value {
        Value::Opt(Some(inner)) => inner.as_ref(),
        other => other,
    };
    match value {
        Value::Text(address) if !address.is_empty() => Some(address),
        _ => None,
    }
}

impl Binding {
    pub(super) fn refuse(&mut self) {
        self.document = Document::Unavailable;
    }

    /// Only an ordinary opening requests the person's profile. Neither the app's
    /// JSON nor a later call by someone working the page identifies the owner.
    pub(super) fn observe(&mut self, request: &str, by: Option<&wire::PageInvoker>) {
        if self.document != Document::Unopened {
            return;
        }
        self.document = match (by.and_then(owner), codec::decode(request)) {
            (Some(member), Ok(Ask::SignIns)) => Document::Opening(member),
            _ => Document::Unavailable,
        };
    }

    /// A replacement has no opening action. Its host names its verified owner
    /// and item once, before the ordinary in-place view binds that item.
    pub(super) fn resume(&mut self, item: &str, by: &wire::PageInvoker) -> bool {
        if let Some((expected, held)) = self.expected.as_ref()
            && held == item
            && self.document == Document::Unopened
            && owner(by).as_ref() == Some(expected)
        {
            self.document = Document::Opening(expected.clone());
            return true;
        }
        self.refuse();
        false
    }

    pub(super) fn named(&mut self, item: &str, beside: bool) {
        if beside && self.expected.is_none() {
            return;
        }
        match &self.document {
            Document::Opening(member) if !beside => {
                self.document = Document::Serving(member.clone(), item.to_owned());
            }
            Document::Serving(_, held) if self.expected.is_none() && held == item => {}
            _ => self.refuse(),
        }
    }

    pub(super) fn confirmed(&self) -> bool {
        matches!(
            (&self.document, &self.expected),
            (Document::Serving(owner, item), Some((member, held))) if owner == member && item == held
        )
    }
}

/// Whether a replacement can now take the place of a window's previous instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRecovery {
    /// Still waiting for the replacement's document and view.
    Waiting,
    /// Keep the old window and its engine. No acknowledgment was sent.
    Refused,
    /// This view now holds the original live page.
    Resumed,
}

impl AppWindow {
    /// Pin the current pixels for the duration of the draw. A frame that
    /// arrived after the view drew is not yet one the person has seen.
    pub(super) fn drawing_page(&self) -> Option<tilo_webview::Frame> {
        if self.connection != Connection::Live
            || self.page_binding.closed.is_none()
            || !matches!(self.page_binding.document, Document::Serving(..))
        {
            return None;
        }
        let held = self.page.borrow();
        let page = held.as_ref()?;
        page.continuable_address()?;
        let frames = page.engine().frames();
        frames.lock().ok().and_then(|slot| slot.clone())
    }

    /// Keep a frame only while this window shows its own ordinary document.
    pub(super) fn remember_page_frame(&mut self, drawing: Option<tilo_webview::Frame>) {
        let Some(frame) = drawing else {
            self.page_binding.drawn = None;
            return;
        };
        let held = self.page.borrow();
        let Some(page) = held.as_ref() else {
            self.page_binding.drawn = None;
            return;
        };
        let Some(address) = page
            .continuable_address()
            .filter(|_| self.detail.is_none() && !self.capture_protected() && !page.asks().loading)
        else {
            self.page_binding.drawn = None;
            return;
        };
        if !page.showed_frame(&frame) {
            return;
        }
        let frames = page.engine().frames();
        if !frames.lock().ok().is_some_and(|slot| {
            slot.as_ref()
                .is_some_and(|latest| Arc::ptr_eq(&latest.rgba, &frame.rgba))
        }) {
            return;
        }
        if let Some(previous) = &mut self.page_binding.drawn
            && previous.address == address
            && previous.engine.ptr_eq(&Arc::downgrade(page.engine()))
        {
            previous.frame = frame;
            return;
        }
        self.page_binding.drawn = Some(DrawnPage {
            engine: Arc::downgrade(page.engine()),
            address: address.to_owned(),
            frame,
        });
    }

    pub(super) fn paused_page(&self) -> bool {
        self.page_binding.paused.is_some()
    }

    /// Keep only the already drawn article on screen. Removing the live
    /// widget also withdraws its continuation offer and all input routes.
    /// The original session and the address draft stay in the window.
    pub(super) fn pause_page(&mut self) -> bool {
        let Some(drawn) = self.page_binding.drawn.take() else {
            return false;
        };
        if self.ordinary_address() != Some(drawn.address.as_str())
            || !self.page.borrow_mut().as_mut().is_some_and(|page| {
                page.can_resume(&drawn.address)
                    && drawn.engine.ptr_eq(&Arc::downgrade(page.engine()))
                    && page.pause_picture(&drawn.frame)
            })
        {
            return false;
        }
        let frame = drawn.frame;
        if frame.width == 0 || frame.height == 0 {
            return false;
        }
        let Some(pane) = self.shell_pane() else {
            return false;
        };
        let reason = t("tilolang-page-paused");
        let notice = LocalState::new(Some(BannerNotice::warning(reason.clone())));
        let article = Image::from_rgba(Arc::from(frame.rgba.as_slice()), frame.width, frame.height)
            .with_alt(t("tilolang-page-paused-image"))
            .filling();
        pane.set(Box::new(
            Stack::stack()
                .fill_width()
                .fill_height()
                .push(Box::new(Banner::from_state(&notice)))
                .push_fit(Box::new(article), Fit::fill(1.0)),
        ));
        tilo_ui_webview::paint::set_share_watched(false);
        self.page_binding.paused = Some(notice);
        self.built = None;
        self.structure_dirty = true;
        self.failed = Some(reason);
        true
    }

    /// The retained page's host can check the socket without consuming the
    /// messages in front of EOF. Its check belongs to this patch connection.
    pub fn watch_page_peer(&mut self, closed: impl Fn() -> bool + 'static) {
        self.page_binding.closed = Some(Box::new(closed));
    }

    pub(super) fn retire_closed_page_peer(&mut self) -> bool {
        if self.connection == Connection::Live
            && self
                .page_binding
                .closed
                .as_ref()
                .is_some_and(|closed| closed())
        {
            self.connection = Connection::Ended;
            self.fail(&tilo_render_protocol::WireError::Closed.to_string());
            return true;
        }
        false
    }

    /// The single ordinary main page this view declares. Never substitute a
    /// side panel, an isolated profile, or an address from a different document.
    fn ordinary_address(&self) -> Option<&str> {
        let Document::Serving(_, item) = &self.page_binding.document else {
            return None;
        };
        let root = self.root.as_ref()?;
        let (document, id) = item.split_once('/')?;
        if !document.starts_with("root-")
            || document != root.target.id
            || id.is_empty()
            || id.contains('/')
            || self.detail.is_some()
            || self.capture_protected()
            || self.ask.is_some()
            || self.form.is_some()
            || self.keys.composing
            || !self.page_asks.is_empty()
        {
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if Arc::strong_count(&self.page_binding.choosing) != 1 {
            return None;
        }
        let pages = root.tree.of_kind("ui.WebView");
        let [page] = pages.as_slice() else {
            return None;
        };
        if page.props.get("continuable") != Some(&Value::Bool(true))
            || !matches!(page.props.get("surface"), None | Some(Value::Opt(None)))
        {
            return None;
        }
        address_text(page.props.get("uri")?)
    }

    /// Stage the session's recovery of this same bound window. A normal move
    /// between running app versions never takes this path.
    #[must_use]
    pub fn begin_page_recovery(&mut self, shown: &Self, item: String) -> bool {
        let Document::Serving(member, held) = &shown.page_binding.document else {
            return false;
        };
        if self.app_id.is_empty()
            || self.app_id != shown.app_id
            || self.page.borrow().is_some()
            || self.root.is_some()
            || held != &item
        {
            return false;
        }
        let Some(address) = shown.ordinary_address() else {
            return false;
        };
        if !shown
            .page
            .borrow()
            .as_ref()
            .is_some_and(|page| page.can_resume(address))
        {
            return false;
        }
        self.page_binding.expected = Some((member.clone(), item));
        true
    }

    #[must_use]
    pub fn recovering_page(&self) -> bool {
        self.recovering_item().is_some()
    }

    /// Which item this provisional connection is waiting to serve, if any.
    #[must_use]
    pub fn recovering_item(&self) -> Option<&str> {
        self.page_binding
            .expected
            .as_ref()
            .map(|(_, item)| item.as_str())
    }

    /// Finish the handover on the window thread, immediately before the old
    /// view goes away. There is always just one reader of the engine.
    #[must_use]
    pub fn resume_page(&mut self, shown: &mut Self) -> PageRecovery {
        self.retire_closed_page_peer();
        let Some((_, item)) = self.page_binding.expected.as_ref() else {
            return PageRecovery::Refused;
        };
        if self.connection == Connection::Ended
            || self.failed.is_some()
            || self.page_binding.document == Document::Unavailable
            || self.page.borrow().is_some()
        {
            return PageRecovery::Refused;
        }
        let Document::Serving(..) = &self.page_binding.document else {
            return PageRecovery::Waiting;
        };
        if !self.page_binding.confirmed()
            || self.page_binding.document != shown.page_binding.document
            || self.app_id != shown.app_id
        {
            return PageRecovery::Refused;
        }
        // The new daemon can be ready before the old host lets go. Its
        // proposal remains provisional until the original wire really ends.
        shown.retire_closed_page_peer();
        if shown.connection != Connection::Ended
            || shown
                .page_binding
                .closed
                .as_ref()
                .is_some_and(|closed| !closed())
        {
            return PageRecovery::Waiting;
        }
        if self
            .root
            .as_ref()
            .is_none_or(|root| root.tree.first_of_kind("ui.WebView").is_none())
        {
            return PageRecovery::Waiting;
        }
        let Some(address) = self.ordinary_address().map(str::to_owned) else {
            return PageRecovery::Refused;
        };
        if self.root_target() != shown.root_target()
            || shown.ordinary_address() != Some(address.as_str())
        {
            return PageRecovery::Refused;
        }
        let draft = self.address_draft(shown, &address);
        let mut page = shown.page.borrow_mut();
        let Some(session) = page.as_mut() else {
            return PageRecovery::Refused;
        };
        let accepted = ToApp::PageResumed { item: item.clone() };
        if !session.resume(&address, || {
            wire::encode_batch(&[accepted])
                .and_then(|batch| self.transport.send(batch))
                .is_ok()
                && !self.transport.waits_for_room()
        }) {
            return PageRecovery::Refused;
        }
        #[cfg(not(target_arch = "wasm32"))]
        session.set_vault(crate::page_runner::vault());
        *self.page.borrow_mut() = page.take();
        self.page_asks.keep_authors(&mut shown.page_asks);
        if let Some((key, draft)) = draft {
            // The field shows the draft, but its next edit still starts at the
            // new host's text. No keystroke, splice or submit is replayed.
            self.page_binding.draft = Some(key.clone());
            self.bound.borrow_mut().insert(key, draft);
        }
        self.out.clear();
        drop(self.events.take());
        self.page_binding.expected = None;
        self.compose();
        PageRecovery::Resumed
    }

    /// Retain a half-typed address only in the same ordinary, unambiguous view
    /// field. A fresh value the new host provided takes priority over the draft.
    fn address_draft(&self, shown: &Self, address: &str) -> Option<(String, Value)> {
        let field = |view: &Self| {
            let fields = view.root.as_ref()?.tree.of_kind("ui.TextInput");
            let [input] = fields.as_slice() else {
                return None;
            };
            let binding = input.binding.as_ref()?;
            let is_address = match input.props.get("web_address") {
                None | Some(Value::Opt(None)) => crate::reconcile::flag(input, "verbatim"),
                Some(value) => address_text(value) == Some(address),
            };
            (binding.field.is_none() && !crate::reconcile::flag(input, "secret") && is_address)
                .then(|| (input.key.clone(), binding.clone()))
        };
        let (key, binding) = field(self)?;
        let (previous, was) = field(shown)?;
        if previous != key || was != binding || self.bound_value(&key)? != Value::text(address) {
            return None;
        }
        let draft = shown.bound_value(&key)?;
        matches!(&draft, Value::Text(text) if text != address).then_some((key, draft))
    }

    /// A replacement was refused. A live view keeps showing its document, and
    /// an ended connection no longer offers a button that cannot reach its app.
    pub fn page_recovery_refused(&mut self) {
        let reason = t("tilolang-page-reopen");
        if let Some(notice) = &self.page_binding.paused {
            notice.set(Some(BannerNotice::warning(reason.clone())));
            self.failed = Some(reason);
        } else if self.connection == Connection::Ended {
            self.failed = None;
            self.app_gone(&reason);
        } else {
            self.say_notice(&reason, wire::NoticeKind::Error);
        }
    }
}
