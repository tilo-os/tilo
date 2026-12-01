//! The hardware keys' readout, as the shell that draws it reads it: the level a volume,
//! brightness or backlight key just set, or the state an airplane, night-light or transport key
//! just switched, shown on the display whose key changed it and gone a moment after the last
//! press.
//!
//! The session raises it ([`crate::Shared::show_readout`], or the readout's own `show` action) and
//! publishes it as `device.osd`, so the shell in tilolang draws the pill from the same words and
//! the same level whoever asked for it. Nothing here holds a view: it keeps what the last press
//! said and when it goes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_resource::Effect as _;
use tilo_resource::NoEffect;
use tilo_service::{Service, Started, offer, reading};
use tilo_session_core::desktop::osd::{
    OSD_RESOURCE, Osd, OsdShow, Placement, clear_of_caret, osd_resource,
};
use tilo_ui_base::kurbo::Rect;

/// The resource the readout is published as.
pub(crate) const RESOURCE: &str = "session:osd";

/// A display the readout may stand on: its connector, and its rectangle in the shell's coordinates
/// while it is on.
pub(crate) type OutputPlace = (String, Option<(i32, i32, i32, i32)>);

/// How long a readout stands after the last press that changed it.
pub(crate) const HOLD: Duration = Duration::from_millis(1_500);

/// The readout as a view of another language reads it (`device.osd`).
#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Readout")]
pub(crate) struct OsdRoot;

pub(crate) use tilo_device_surfaces::osd::Readout;

/// The readout `osd` says, on the displays `displays` (by connector; none names no display yet).
pub(crate) fn readout_of(osd: &Osd, displays: Vec<String>) -> Readout {
    let kind = serde_json::to_value(osd.kind())
        .ok()
        .and_then(|kind| kind.as_str().map(str::to_owned))
        .unwrap_or_default();
    let mut readout = Readout {
        visible: true,
        kind,
        placement: Placement::Bottom.name().to_owned(),
        displays,
        ..Readout::default()
    };
    let spoken = osd.caption();
    readout.icon = Some(osd.glyph().0.name().to_owned());
    osd.tone().clone_into(&mut readout.tone);
    readout.filled = osd.filled();
    readout.dim = osd.dimmed();
    match osd {
        Osd::Level(level) => {
            readout.level = Some(level.reading());
            readout.on = level.on;
            readout.label = level.device_name();
            readout.value = Some(level.value_text());
            readout.value_widest = Some(level.widest_text());
            readout.spoken = Some(spoken);
            if let Some(device) = &level.device {
                readout.name = Some(device.name.clone());
            }
        }
        Osd::Hint(hint) => {
            readout.on = hint.on;
            readout.name.clone_from(&hint.name);
            readout.chord.clone_from(&hint.chord);
            readout.label = hint.words();
            readout.spoken = Some(spoken);
        }
    }
    readout
}

/// What the last press said, and when it goes.
#[derive(Debug, Default)]
pub(crate) struct Shown {
    readout: Option<Readout>,
    hide_at: Option<Instant>,
}

/// The readout, shared between the pass that raises it and the service that publishes it.
pub(crate) type Shared = Rc<RefCell<Shown>>;

impl Shown {
    /// Show `readout` now, holding it for [`HOLD`] of the process's clock, which a test can hold
    /// while it reads what a key raised.
    pub(crate) fn show(&mut self, readout: Readout) {
        self.readout = Some(readout);
        self.hide_at = tilo_process_services::time::now().checked_add(HOLD);
    }

    /// What stands now: the readout while its hold lasts, else an empty one. What the shell draws
    /// over the desktop, and what the session stands over the lock.
    pub(crate) fn now(&self) -> Readout {
        let Some(readout) = &self.readout else {
            return Readout::default();
        };
        let mut readout = readout.clone();
        readout.visible = self.standing();
        readout
    }

    /// Whether the readout stands now, its hold still running.
    fn standing(&self) -> bool {
        self.hide_at
            .is_some_and(|hide_at| tilo_process_services::time::now() < hide_at)
    }

    /// Whether a readout is up or on its way out, so its place on the display is still worth
    /// following.
    pub(crate) fn is_standing(&self) -> bool {
        self.readout.is_some()
    }

    /// When the readout stops standing, while one does.
    fn deadline(&self) -> Option<Instant> {
        self.hide_at
            .filter(|hide_at| tilo_process_services::time::now() < *hide_at)
    }

    /// Follow where the person works: a readout that names no display shows on `working`, the
    /// display the person works on, and the pill moves to the top while `caret` stands at the foot
    /// of a display it shows on.
    pub(crate) fn follow_caret(
        &mut self,
        caret: Option<Rect>,
        outputs: &[OutputPlace],
        working: Option<&str>,
    ) {
        let Some(readout) = self.readout.as_mut() else {
            return;
        };
        if readout.displays.is_empty()
            && let Some(working) = working
        {
            readout.displays.push(working.to_owned());
        }
        let typed_on = caret.and_then(|caret| {
            outputs
                .iter()
                .filter_map(|(name, rect)| rect.map(|rect| (name.as_str(), rect)))
                .find(|(_, rect)| under(caret, *rect))
        });
        let placement = typed_on
            .filter(|(name, _)| {
                readout.displays.is_empty() || readout.displays.iter().any(|shown| shown == name)
            })
            .map_or(Placement::Bottom, |(_, rect)| clear_of_caret(caret, rect));
        placement.name().clone_into(&mut readout.placement);
    }
}

/// Whether `caret`, in the shell's coordinates, stands on the output `(x, y, w, h)`.
fn under(caret: Rect, (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    let (x, y, w, h) = (f64::from(x), f64::from(y), f64::from(w), f64::from(h));
    let center = caret.center();
    center.x >= x && center.x < x + w && center.y >= y && center.y < y + h
}

/// The readout as the session publishes it.
pub(crate) struct Served {
    shown: Shared,
    published: Option<Readout>,
}

impl Served {
    pub(crate) fn new(shown: Shared) -> Self {
        Self {
            shown,
            published: None,
        }
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![
            // A key, an agent or a script raises the readout through its published action, as any
            // caller would.
            osd_resource(),
            offer::<NoEffect>(
                tilo_resource::LiveRow::typed::<OsdRoot>(RESOURCE, crate::i18n::t("session-osd"))
                    .into_resource(),
            ),
        ]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| {
            let readout = self.published.clone().unwrap_or_default();
            reading(&readout)
        })
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let address = ActionAddress::new(resource, action);
        if resource != OSD_RESOURCE {
            return Err(ApiError::Unknown(address));
        }
        let encoded = tilo_actions::api::encode_json(&[osd_resource()], &address, arguments)?;
        let show = OsdShow::from_payload(&encoded.payload)
            .map_err(|error| ApiError::Failed(error.to_string()))?;
        // The action's caller names the display it shows on; a key's press has the session say
        // which ones changed, and both land in the same reading the shell draws. One naming none
        // shows on the display the person works on, which the session fills in as it follows.
        let displays = arguments
            .get("display")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .into_iter()
            .collect();
        self.shown
            .borrow_mut()
            .show(readout_of(&show.osd(), displays));
        Ok(Started::Done(tilo_actions::ActionOutput::default()))
    }

    fn poll(&mut self) -> bool {
        let now = self.shown.borrow().now();
        if self.published.as_ref() == Some(&now) {
            return false;
        }
        self.published = Some(now);
        true
    }

    fn wakes_in(&self) -> Option<Duration> {
        let deadline = self.shown.borrow().deadline()?;
        Some(deadline.saturating_duration_since(tilo_process_services::time::now()))
    }
}

#[cfg(test)]
#[path = "osd_tests.rs"]
mod tests;
