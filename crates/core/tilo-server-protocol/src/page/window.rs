//! What a device asks of a window it shows on a web page, and what the window answers: the link
//! between the device that serves a hosted page and the window process that lays the view out.
//!
//! A hosted page is a view the device opens on the app's own process for whoever opened the
//! page, as any window is shown elsewhere. Its window runs in a sandboxed window process of its
//! own that nobody draws: it lays the view out, answers the page's markup, and takes what the
//! person did on the page as the view's semantic actions. The device holds the other end of this
//! link and asks one thing at a time, so every answer follows the ask it answers.
//!
//! Each message is one frame of JSON on a stream socket, framed as a page's stream frames its
//! messages: a page whole is larger than a packet carries.

use std::io::{Read, Write};

use serde::{Deserialize, Serialize};
#[cfg(any(unix, windows))]
use tilo_socket::Stream;

use super::{PageAction, PagePatch, PointerEvent};

fn framing() -> wire_frame::Framing {
    wire_frame::Framing::little_endian(super::MAX_PAGE_FRAME_BYTES)
}

/// What the device asks the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowAsk {
    /// The page whole, after the view opens what `show` names, when the page's address names
    /// something it shows.
    Open { show: Option<String> },
    /// What the person did on the element numbered `id`, at the semantic `target` it carries:
    /// under `signed`, the call they signed for it, as the member `invoker` names, when they
    /// signed one. Each change the act makes keeps it.
    Act {
        id: u32,
        target: Option<String>,
        action: PageAction,
        signed: Option<Box<tilo_actions::remote::SignedCall>>,
        invoker: Option<String>,
        /// The serial of the press the device attests the act is, when it is the page's own
        /// person's: the window handles the act as that press.
        #[serde(default)]
        press: Option<u32>,
    },
    /// What changed on the page since the window last answered.
    Changed,
    /// The desktop the page shows, as its person reads it now: the layout (its `read` answer),
    /// which the view reads as a shell reads the layout its session keeps, and what the page
    /// shows in each of its wells, by the place each shows — where the view leaves a window to
    /// the device (a desktop's windows), that window's own page, shown in the well as the
    /// compositor shows its surface on a device. Answered with what changed and what the view
    /// asked of the desktop since ([`WindowAnswer::Desktop`]).
    Desktop {
        layout: serde_json::Value,
        wells: std::collections::BTreeMap<String, String>,
    },
    /// The pointer, in the window's own logical pixels: a press, a move or a release, carried
    /// into the view's widgets as a device's pointer is. Answered with what changed.
    Pointer(PointerEvent),
    /// Draw the window in the light or dark look `dark` names, as a window follows the system it
    /// runs on. Answered with the page whole.
    Appearance { dark: bool },
}

/// What the window answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowAnswer {
    /// The page whole: the window's name, the theme's stylesheet and the body.
    Shown {
        title: String,
        css: String,
        body: String,
    },
    /// What changed: elements replaced, put in or taken out, outermost first.
    Changed(Vec<PagePatch>),
    /// What changed once the page shows the desktop [`WindowAsk::Desktop`] handed it, and the
    /// layout's actions its view asked the device to carry out since it was last asked, oldest
    /// first: the device carries each out as the page's person, as their session would.
    Desktop {
        changed: Vec<PagePatch>,
        asked: Vec<DesktopAsk>,
    },
    /// The ask was not carried out: the page numbers no element it named, so nothing was drawn
    /// from it. The device answers it as a refusal, never as an empty change.
    Unheard {
        /// Why the page could not take it, in words its person reads.
        reason: String,
    },
}

/// One of the layout's actions a page's view asked the device to carry out on its desktop: a
/// window's Close, the launcher's Open, a drag that moves or sizes a window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopAsk {
    /// The layout's action, as it publishes it (`close`, `place`, `position`, ...).
    pub action: String,
    /// Its argument.
    pub argument: serde_json::Map<String, serde_json::Value>,
}

/// Write `message` as one frame on `stream`.
///
/// # Errors
/// The message does not encode, is over [`super::MAX_PAGE_FRAME_BYTES`], or the stream refuses it.
pub fn send<T: Serialize>(stream: &mut impl Write, message: &T) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(message).map_err(std::io::Error::other)?;
    framing()
        .write(stream, &bytes)
        .map_err(std::io::Error::other)?;
    stream.flush()
}

/// The next message on `stream`; `None` once the other side is gone.
///
/// # Errors
/// The stream's error, or a frame that is not one message.
pub fn receive<T: serde::de::DeserializeOwned>(
    stream: &mut impl Read,
) -> std::io::Result<Option<T>> {
    let Some(bytes) = framing().read(stream).map_err(std::io::Error::other)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(std::io::Error::other)
}

/// The device's end of a page's window: one ask at a time, each answered before the next. The
/// link is a local stream — a Unix socket, or a named pipe on Windows.
#[cfg(any(unix, windows))]
pub struct WindowLink {
    stream: Stream,
    /// The instance of its app the window shows, when the device started one for it.
    pub instance: Option<u64>,
    /// The device's end of the line its instance asks over, when it shows a person their own
    /// records on another member's computer ([`super::carried`]): what the device that serves
    /// the page answers.
    pub carried: Option<Stream>,
}

#[cfg(any(unix, windows))]
impl WindowLink {
    /// The window at the other end of `stream`.
    #[must_use]
    pub const fn over(stream: Stream) -> Self {
        Self {
            stream,
            instance: None,
            carried: None,
        }
    }

    fn ask(&mut self, ask: &WindowAsk) -> std::io::Result<WindowAnswer> {
        send(&mut self.stream, ask)?;
        receive(&mut self.stream)?.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "the page's window closed",
            )
        })
    }

    /// The page whole, as [`WindowAsk::Open`] asks it: `(title, css, body)`.
    ///
    /// # Errors
    /// The window is gone, or answered something else.
    pub fn open(&mut self, show: Option<String>) -> std::io::Result<(String, String, String)> {
        match self.ask(&WindowAsk::Open { show })? {
            WindowAnswer::Shown { title, css, body } => Ok((title, css, body)),
            WindowAnswer::Changed(_)
            | WindowAnswer::Desktop { .. }
            | WindowAnswer::Unheard { .. } => Err(std::io::Error::other(
                "the page's window answered an open with changes",
            )),
        }
    }

    /// What `act` changed, as [`WindowAsk::Act`] asks it.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn act(&mut self, act: &WindowAsk) -> std::io::Result<Vec<PagePatch>> {
        self.changes(act)
    }

    /// What changed since the window last answered.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn changed(&mut self) -> std::io::Result<Vec<PagePatch>> {
        self.changes(&WindowAsk::Changed)
    }

    /// What changed once the page shows the desktop `layout` with `wells` in its wells, and what
    /// its view asked of the desktop since, as [`WindowAsk::Desktop`] asks it.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn desktop(
        &mut self,
        layout: serde_json::Value,
        wells: std::collections::BTreeMap<String, String>,
    ) -> std::io::Result<(Vec<PagePatch>, Vec<DesktopAsk>)> {
        match self.ask(&WindowAsk::Desktop { layout, wells })? {
            WindowAnswer::Desktop { changed, asked } => Ok((changed, asked)),
            WindowAnswer::Changed(_)
            | WindowAnswer::Shown { .. }
            | WindowAnswer::Unheard { .. } => Err(std::io::Error::other(
                "the page's window answered its desktop with something else",
            )),
        }
    }

    /// What changed once the window's widgets took `event`, as [`WindowAsk::Pointer`] asks it.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn pointer(&mut self, event: PointerEvent) -> std::io::Result<Vec<PagePatch>> {
        self.changes(&WindowAsk::Pointer(event))
    }

    /// The page whole in the light or dark look `dark` names, as [`WindowAsk::Appearance`] asks
    /// it: `(title, css, body)`.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn appearance(&mut self, dark: bool) -> std::io::Result<(String, String, String)> {
        match self.ask(&WindowAsk::Appearance { dark })? {
            WindowAnswer::Shown { title, css, body } => Ok((title, css, body)),
            WindowAnswer::Changed(_)
            | WindowAnswer::Desktop { .. }
            | WindowAnswer::Unheard { .. } => Err(std::io::Error::other(
                "the page's window answered an appearance with changes",
            )),
        }
    }

    fn changes(&mut self, ask: &WindowAsk) -> std::io::Result<Vec<PagePatch>> {
        match self.ask(ask)? {
            WindowAnswer::Changed(patches) => Ok(patches),
            // The page could not take the ask at all: the device answers its person that, with
            // the reason the window gave, rather than an empty change.
            WindowAnswer::Unheard { reason } => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                reason,
            )),
            WindowAnswer::Shown { .. } | WindowAnswer::Desktop { .. } => Err(
                std::io::Error::other("the page's window answered changes with something else"),
            ),
        }
    }
}
