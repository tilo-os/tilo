//! A clipboard operation belongs to the focused field's current key. Never
//! install the session connection as a default for a process hosting pages.

use super::AppWindow;
use std::sync::{Arc, Mutex, mpsc};
use tilo_process_services::clipboard::{ClipboardBackend, ClipboardTarget};
use tilo_process_services::process;
use ui::winit::event::{ElementState, KeyEvent, WindowEvent};

/// The session replies in request order. Windows sharing its connection
/// must take turns until the outstanding request has an answer.
#[derive(Clone)]
pub struct PageClipboard {
    session: Arc<Mutex<Arc<dyn ClipboardBackend>>>,
    serial: fn(&KeyEvent) -> Option<u32>,
}

impl PageClipboard {
    /// Wrap the connection once with the host's reader for the serial of
    /// this exact key event, then give each window a clone.
    #[must_use]
    pub fn new(clipboard: Arc<dyn ClipboardBackend>, serial: fn(&KeyEvent) -> Option<u32>) -> Self {
        Self {
            session: Arc::new(Mutex::new(clipboard)),
            serial,
        }
    }
}

impl AppWindow {
    /// The clipboard the session handed this page's native controls. A viewer,
    /// a visitor and the web document itself never receive this connection.
    pub fn set_page_clipboard(&mut self, clipboard: PageClipboard) {
        self.page_clipboard = Some(clipboard);
    }

    pub(super) fn clipboard_press(&self, event: &WindowEvent) -> Option<process::ProcessScope> {
        let session = self.page_clipboard.as_ref()?;
        let WindowEvent::KeyboardInput {
            event: key,
            is_synthetic: false,
            ..
        } = event
        else {
            return None;
        };
        let serial = (session.serial)(key)?;
        if key.state != ElementState::Pressed
            || key.repeat
            || !self.held.command
            || self.held.alt
            || self.held.shift
            || self.keys.composing
            || serial == 0
            || self.input_press() != Some(serial)
        {
            return None;
        }
        let operation = match key.logical_key.to_text()?.to_ascii_lowercase().as_str() {
            "c" | "x" => Operation::Copy,
            "v" => Operation::Paste,
            _ => return None,
        };
        let field = self.focused_field()?;
        let node = super::node_at(self.built.as_ref()?, &field)?;
        if node.kind != crate::adapter::kind("TextInput") || crate::reconcile::flag(node, "secret")
        {
            return None;
        }
        let page = self.page.borrow();
        let page = page.as_ref()?;
        if page.is_private() && !page.withholds_captures() {
            return None;
        }
        let once = Press {
            session: Arc::clone(&session.session),
            operation,
            private: self.capture_protected(),
            used: std::sync::atomic::AtomicBool::new(false),
        };
        Some(process::enter(
            &process::current().with_clipboard(Arc::new(once)),
        ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Copy,
    Paste,
}

struct Press {
    session: Arc<Mutex<Arc<dyn ClipboardBackend>>>,
    operation: Operation,
    private: bool,
    used: std::sync::atomic::AtomicBool,
}

impl Press {
    fn take(&self, target: ClipboardTarget, operation: Operation) -> bool {
        target == ClipboardTarget::Clipboard
            && self.operation == operation
            && !self.used.swap(true, std::sync::atomic::Ordering::AcqRel)
    }
}

impl ClipboardBackend for Press {
    fn set_text(&self, target: ClipboardTarget, text: &str) -> bool {
        if !self.take(target, Operation::Copy) {
            return false;
        }
        // The acknowledgement decides whether the field may cut its selection.
        // Never wait behind a paste from another process or use a local fallback.
        let Ok(session) = self.session.try_lock() else {
            return false;
        };
        if self.private {
            session.set_secret_text(text)
        } else {
            session.set_text(target, text)
        }
    }

    fn text(&self, _: ClipboardTarget) -> Option<String> {
        None
    }

    fn request_text(&self, target: ClipboardTarget) -> mpsc::Receiver<Option<String>> {
        let (reply, received) = mpsc::channel();
        if self.take(target, Operation::Paste) {
            // The window may move, lose focus or close before the clipboard
            // owner answers. The field then drops the receiver and no later
            // press can receive this text.
            let session = Arc::clone(&self.session);
            let wake = tilo_process_services::wake::WakeHandle::new();
            let started = std::thread::Builder::new()
                .name("tilo-page-paste".to_owned())
                .spawn(move || {
                    let text = session.try_lock().ok().and_then(|held| held.text(target));
                    let _ = reply.send(text);
                    wake.wake();
                });
            if let Err(error) = started {
                tracing::warn!(%error, "the clipboard could not be read");
            }
        }
        received
    }

    fn name(&self) -> &'static str {
        "field clipboard"
    }
}
