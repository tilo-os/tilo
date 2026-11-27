//! The Super+P display sheet in the session: where the desktop appears, and which wireless
//! display it is streamed to.
//!
//! The session publishes the sheet as `desktop:display-sheet`, in the person's words, and the shell
//! draws it over the windows ([`Part::Displays`]). This module keeps what it shows current (the
//! layouts the attached displays allow, the receivers the projector service found, the stream's
//! options, and how a receiver's session stands) and carries out what was chosen there. A layout
//! choice becomes the session's own published display action ([`crate::displays::RESOURCE`]), so
//! the person at the sheet passes the same authority check as an agent or a script; a wireless
//! display goes to the projector service through [`crate::projection`], and the PIN a receiver
//! asks for travels as a secret argument, kept out of logs and history.
//!
//! Nothing counts anything down on a timer of its own: the projector's worker wakes the loop when
//! it has news, and every pass reads what came back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::Serialize;
use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_compositor::OutputInfo;
use tilo_projector::{
    DisplayResolutionLimit, ProjectionDevice, ProjectionMode, ProjectionProtocol,
};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};

pub use tilo_device_surfaces::overlays::DisplaySheetEffect;

use crate::displays::{self, DisplayMode};
use crate::i18n::{t, t_args};
use crate::keys::Invocations;
use crate::projection::{ProjectionController, ProjectionStatus, SystemProjectionBackend};
use crate::projection_video::VideoStream;

/// The sheet's resource in the session's catalogue.
pub const DISPLAY_SHEET: &str = "desktop:display-sheet";

/// The sheet as the session publishes it: what the displays and the receivers allow, and the
/// choices it takes.
#[derive(tilo_resource::Row)]
#[row(kind = "desktop.display-sheet", label = "Displays", effects = DisplaySheetEffect)]
pub struct DisplaySheetReading;

/// A desktop layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Layout {
    Extend,
    Mirror,
    BuiltinOnly,
    ExternalOnly,
}

impl Layout {
    /// Every layout, in the order the sheet lists them and 1 to 4 choose.
    const ALL: [Self; 4] = [
        Self::Extend,
        Self::Mirror,
        Self::BuiltinOnly,
        Self::ExternalOnly,
    ];

    /// The layout a choice is, when it is one.
    const fn of(effect: &DisplaySheetEffect) -> Option<Self> {
        match effect {
            DisplaySheetEffect::Extend => Some(Self::Extend),
            DisplaySheetEffect::Mirror => Some(Self::Mirror),
            DisplaySheetEffect::BuiltinOnly => Some(Self::BuiltinOnly),
            DisplaySheetEffect::ExternalOnly => Some(Self::ExternalOnly),
            _ => None,
        }
    }

    /// Its name on the reading.
    const fn key(self) -> &'static str {
        match self {
            Self::Extend => "extend",
            Self::Mirror => "mirror",
            Self::BuiltinOnly => "builtin-only",
            Self::ExternalOnly => "external-only",
        }
    }
}

/// One layout as the reading carries it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct LayoutReading {
    key: &'static str,
    title: String,
    detail: String,
    number: String,
    current: bool,
    enabled: bool,
    highlighted: bool,
}

/// What the sheet says in place of layouts.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct AloneReading {
    title: String,
    detail: String,
}

/// A wireless display as the reading carries it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct ReceiverReading {
    id: String,
    name: String,
    line: String,
    link: &'static str,
    button: String,
    asks_pin: bool,
    chosen: bool,
}

/// What the receiver list says while it lists none.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct DiscoveryReading {
    title: String,
    detail: String,
    retry: Option<String>,
    failed: bool,
}

/// The chosen receiver's stream options.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct StreamReading {
    audio: bool,
    adaptive: bool,
    quality: String,
    resolution: String,
    fps: u32,
    rate: String,
}

/// The sheet's own words.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Words {
    title: String,
    description: String,
    heading: String,
    search_again: String,
    share_audio: String,
    stream: String,
    pin_label: String,
    pin_placeholder: String,
    pin_hint: String,
    protocols: String,
}

impl Words {
    fn now() -> Self {
        Self {
            title: t("display-sheet-title"),
            description: t("display-sheet-a11y-description"),
            heading: t("wireless-heading"),
            search_again: t("wireless-search-again"),
            share_audio: t("wireless-share-audio"),
            stream: t("wireless-stream"),
            pin_label: t("wireless-credential-label"),
            pin_placeholder: t("wireless-credential-placeholder"),
            pin_hint: t("wireless-credential-hint"),
            protocols: t("wireless-protocols"),
        }
    }
}

/// The sheet's reading ([`tilo_device_surfaces::overlays::display_sheet_surface`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct SheetReading {
    open: bool,
    layouts: Vec<LayoutReading>,
    alone: Option<AloneReading>,
    receivers: Vec<ReceiverReading>,
    discovery: DiscoveryReading,
    stream: Option<StreamReading>,
    asks_pin: bool,
    chosen: String,
    status: Option<String>,
    words: Words,
}

/// What became of the last layout the sheet asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Band {
    /// Nothing was asked on this opening, or what was is in place.
    #[default]
    Idle,
    /// The displays are being arranged.
    Saving,
    /// The displays could not be arranged, for this reason.
    Refused(String),
}

/// What the sheet shows and what was chosen on it, shared by the session's sheet and its service.
#[derive(Default)]
struct Shown {
    reading: SheetReading,
    asked: Vec<DisplaySheetEffect>,
}

/// The sheet as one of the session's services: its reading and its choices.
pub(crate) struct Served {
    shown: Rc<RefCell<Shown>>,
    published: SheetReading,
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<DisplaySheetEffect>(
            tilo_resource::LiveRow::typed::<DisplaySheetReading>(
                DISPLAY_SHEET,
                t("session-resource-display-sheet"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == DISPLAY_SHEET).then(|| reading(&self.shown.borrow().reading))
    }

    fn poll(&mut self) -> bool {
        let now = self.shown.borrow().reading.clone();
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != DISPLAY_SHEET {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<DisplaySheetEffect>(&self.resources(), resource, action, arguments)?;
        self.shown.borrow_mut().asked.push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

/// The display sheet as the session drives it.
pub struct DisplaySheet {
    overlays: Overlays,
    shown: Rc<RefCell<Shown>>,
    controller: ProjectionController,
    /// Where a live projection's frames are read from.
    video: Option<std::path::PathBuf>,
    /// The receiver the person chose on this opening, by id. Its stream options and its PIN show
    /// only once one is chosen or a stream runs.
    chosen: Option<String>,
    /// Whether the sheet stood on the last pass, so every opening looks for receivers again.
    was_open: bool,
    /// Where Super+P moved the highlight on this opening, which Enter applies.
    highlight: Option<Layout>,
    /// Whether there is a highlight for Enter to apply, as the session's keys read it.
    highlighted: Rc<Cell<bool>>,
    /// What became of the last layout asked for on this opening.
    band: Band,
}

impl DisplaySheet {
    /// The sheet, standing in `overlays` while it is up and streaming over the projector service
    /// on `socket` (`None`: the service's own), waking the session's loop with `wake` when the
    /// service has news. `highlighted` tells the session's keys whether Enter has a highlight to
    /// apply.
    pub(crate) fn new(
        overlays: Overlays,
        highlighted: Rc<Cell<bool>>,
        socket: Option<std::path::PathBuf>,
        wake: &tilo_service::Wake,
    ) -> Self {
        let video = crate::projection::video_socket(socket.as_deref());
        Self {
            overlays,
            shown: Rc::default(),
            controller: ProjectionController::new(
                Box::new(SystemProjectionBackend::new(socket)),
                wake,
            ),
            video,
            chosen: None,
            was_open: false,
            highlight: None,
            highlighted,
            band: Band::Idle,
        }
    }

    /// The sheet as one of the session's services, publishing what [`Self::follow`] keeps.
    pub(crate) fn served(&self) -> Served {
        Served {
            shown: Rc::clone(&self.shown),
            published: SheetReading::default(),
        }
    }

    /// The desktop's frames for a live projection: the projector's video socket and the profile its
    /// receiver is sent at. `None` when no projector session is running, and for the receivers the
    /// projector shows the desktop to with their own capture — a Miracast or `AirPlay` session
    /// captures the screen itself.
    #[must_use]
    pub(crate) fn video_stream(&self) -> Option<VideoStream> {
        let (ProjectionStatus::Connecting { device_id }
        | ProjectionStatus::Connected { device_id }) = &self.controller.status
        else {
            return None;
        };
        let device = self
            .controller
            .devices
            .iter()
            .find(|device| &device.id == device_id)?;
        if !matches!(
            device.protocol,
            ProjectionProtocol::Chromecast | ProjectionProtocol::FCast
        ) {
            return None;
        }
        Some(VideoStream {
            socket: self.video.clone()?,
            policy: self.controller.options.stream_policy,
            asked: self.controller.profile(),
        })
    }

    /// Whether the sheet stands over the windows.
    fn is_open(&self) -> bool {
        self.overlays.is_open(Part::Displays)
    }

    /// Put the sheet up, as a key or an action asked: a sheet already up stays as it is.
    pub(crate) fn open(&self) {
        if !self.is_open() {
            self.overlays.open(Part::Displays, None);
        }
    }

    /// Take the sheet down.
    pub(crate) fn close(&self) {
        self.overlays.close(Part::Displays);
    }

    /// One pass of the sheet: for a new opening, look for wireless displays again; hear what the
    /// projector answered; carry out what was chosen; and show what stands now.
    pub(crate) fn follow(
        &mut self,
        outputs: &[OutputInfo],
        answering_a_display_change: bool,
        invocations: &Invocations,
    ) {
        let open = self.is_open();
        if open && !self.was_open {
            self.chosen = None;
            self.highlight = None;
            self.band = Band::Idle;
            self.controller.refresh();
        }
        self.was_open = open;
        self.controller.poll();
        let asked = std::mem::take(&mut self.shown.borrow_mut().asked);
        for effect in asked {
            self.carry_out(effect, outputs, answering_a_display_change, invocations);
        }
        let reading = if self.is_open() {
            self.sheet(outputs, answering_a_display_change)
        } else {
            SheetReading::default()
        };
        self.shown.borrow_mut().reading = reading;
        self.highlighted.set(self.highlighted());
    }

    /// Carry out one choice from the sheet.
    fn carry_out(
        &mut self,
        effect: DisplaySheetEffect,
        outputs: &[OutputInfo],
        answering_a_display_change: bool,
        invocations: &Invocations,
    ) {
        if let Some(layout) = Layout::of(&effect) {
            // A layout waits while a display change waits for its answer, as its row says.
            if !answering_a_display_change && self.layout_possible(layout, outputs) {
                self.highlight = None;
                self.choose_layout(layout, invocations);
            }
            return;
        }
        match effect {
            DisplaySheetEffect::Choose { receiver } => {
                self.select(&receiver);
            }
            DisplaySheetEffect::Connect { receiver, pin } => {
                self.connect(&receiver, pin.as_deref().unwrap_or_default());
            }
            DisplaySheetEffect::Stop => self.controller.disconnect(),
            DisplaySheetEffect::Search => self.controller.refresh(),
            DisplaySheetEffect::ShareAudio { on } => {
                self.controller.options.audio = on;
                self.restart_live_stream();
            }
            DisplaySheetEffect::AdaptiveQuality { on } => {
                self.controller.options.stream_policy.adaptive = on;
                self.restart_live_stream();
            }
            DisplaySheetEffect::NextResolution => self.next_resolution(),
            DisplaySheetEffect::FrameRate { fps } => {
                self.controller.options.stream_policy.max_fps = if fps <= 30 { 30 } else { 60 };
                self.restart_live_stream();
            }
            DisplaySheetEffect::Next => self.step(true, outputs, answering_a_display_change),
            DisplaySheetEffect::Previous => self.step(false, outputs, answering_a_display_change),
            DisplaySheetEffect::Apply => {
                if let Some(layout) = self.highlight.take()
                    && !answering_a_display_change
                    && self.layout_possible(layout, outputs)
                {
                    self.choose_layout(layout, invocations);
                }
            }
            DisplaySheetEffect::Close => self.close(),
            DisplaySheetEffect::Extend
            | DisplaySheetEffect::Mirror
            | DisplaySheetEffect::BuiltinOnly
            | DisplaySheetEffect::ExternalOnly => {}
        }
    }

    /// Whether Super+P moved the highlight on this opening: Enter then applies it.
    fn highlighted(&self) -> bool {
        self.is_open() && self.highlight.is_some()
    }

    /// Super+P or Down while the sheet is up (`forward`), or Up: the next layout that can be
    /// chosen that way, from the highlighted one (else the current one), around the end.
    fn step(&mut self, forward: bool, outputs: &[OutputInfo], answering_a_display_change: bool) {
        if answering_a_display_change {
            return;
        }
        let possible: Vec<Layout> = Layout::ALL
            .into_iter()
            .filter(|layout| self.layout_possible(*layout, outputs))
            .collect();
        let mut order = Layout::ALL.to_vec();
        if !forward {
            order.reverse();
        }
        let from = self.highlight.or_else(|| self.active_layout(outputs));
        let next = from
            .and_then(|from| {
                let at = order.iter().position(|layout| *layout == from)?;
                order
                    .iter()
                    .cycle()
                    .skip(at.saturating_add(1))
                    .take(order.len())
                    .find(|layout| possible.contains(layout))
                    .copied()
            })
            .or_else(|| possible.first().copied());
        self.highlight = next;
    }

    /// Ask for `layout` of the desktop, and stream wireless displays that way too: a receiver is an
    /// external display, so only this screen has no stream.
    fn choose_layout(&mut self, layout: Layout, invocations: &Invocations) {
        if let Some(mode) = wireless_mode_of(layout)
            && (self.controller.devices.is_empty()
                || self.controller.selected_device_supports(mode))
            && self.controller.options.mode != mode
        {
            self.controller.options.mode = mode;
            self.restart_live_stream();
        }
        self.band = Band::Saving;
        invocations.borrow_mut().push(
            crate::keys::Invocation::new(displays::RESOURCE, "set-mode")
                .with("mode", layout_name(layout)),
        );
    }

    /// The displays took the layout asked for.
    pub(crate) fn applied(&mut self) {
        self.band = Band::Idle;
    }

    /// The displays refused the layout asked for, for `reason`.
    pub(crate) fn refused(&mut self, reason: String) {
        self.band = Band::Refused(reason);
    }

    /// What the sheet says of the last layout asked for.
    fn status(&self) -> Option<String> {
        match &self.band {
            Band::Idle => None,
            Band::Saving => Some(t("display-sheet-saving-layout")),
            Band::Refused(reason) => Some(t_args(
                "display-rejected",
                &[("reason", tilo_ui_base::i18n::ArgValue::Text(reason.clone()))],
            )),
        }
    }

    /// The receiver whose stream the sheet configures: the one streaming or connecting, else the
    /// one the person chose on this opening.
    fn target(&self) -> Option<&ProjectionDevice> {
        let live = match &self.controller.status {
            ProjectionStatus::Connecting { device_id }
            | ProjectionStatus::Connected { device_id } => Some(device_id.as_str()),
            _ => None,
        };
        let id = live.or(self.chosen.as_deref())?;
        self.controller
            .devices
            .iter()
            .find(|device| device.id == id)
    }

    /// Stream to `receiver` , with the PIN typed for it when there is one.
    fn connect(&mut self, receiver: &str, pin: &str) {
        if self.select(receiver) {
            self.controller.options.credential = (!pin.is_empty()).then(|| pin.to_owned());
            self.controller.connect_selected();
        }
    }

    /// Select `receiver` , by id.
    fn select(&mut self, receiver: &str) -> bool {
        let Some(index) = self
            .controller
            .devices
            .iter()
            .position(|device| device.id == receiver)
        else {
            return false;
        };
        if self.controller.selected != index {
            self.controller.options.credential = None;
        }
        self.controller.selected = index;
        self.chosen = Some(receiver.to_owned());
        true
    }

    fn next_resolution(&mut self) {
        let limits = DisplayResolutionLimit::ALL;
        let current = limits
            .iter()
            .position(|limit| *limit == self.controller.options.stream_policy.resolution_limit)
            .unwrap_or(0);
        let next = current
            .wrapping_add(1)
            .checked_rem(limits.len())
            .unwrap_or(0);
        if let Some(&limit) = limits.get(next) {
            self.controller.options.stream_policy.resolution_limit = limit;
        }
        self.restart_live_stream();
    }

    /// Restart the running stream so a changed option takes effect: the receiver is sent the
    /// options once, when it connects.
    fn restart_live_stream(&mut self) {
        let live = matches!(
            &self.controller.status,
            ProjectionStatus::Connected { device_id }
                if self.controller.devices.get(self.controller.selected)
                    .is_some_and(|device| &device.id == device_id)
        );
        if live {
            self.controller.connect_selected();
        }
    }

    /// What the sheet shows now: the layouts the attached displays allow, and what the projector
    /// reported of the wireless ones, in the person's words.
    fn sheet(&self, outputs: &[OutputInfo], answering_a_display_change: bool) -> SheetReading {
        let active = self.active_layout(outputs);
        let layouts: Vec<LayoutReading> = Layout::ALL
            .into_iter()
            .zip(1_u8..)
            .filter(|(layout, _)| self.layout_possible(*layout, outputs))
            .map(|(layout, number)| LayoutReading {
                key: layout.key(),
                title: t(&format!("display-mode-{}", layout.key())),
                detail: t(&format!("display-mode-{}-detail", layout.key())),
                number: number.to_string(),
                current: active == Some(layout),
                enabled: !answering_a_display_change,
                highlighted: self.highlight == Some(layout),
            })
            .collect();
        let alone = layouts.is_empty().then(|| AloneReading {
            title: t("display-sheet-one-display"),
            detail: t("display-sheet-one-display-detail"),
        });
        let chosen = self.target().map(|device| device.id.clone());
        let receivers = self.receivers(chosen.as_deref());
        let discovery = match &self.controller.status {
            ProjectionStatus::Scanning => DiscoveryReading {
                title: t("wireless-scanning"),
                detail: t("wireless-scanning-detail"),
                retry: None,
                failed: false,
            },
            ProjectionStatus::Failed(failure) if self.controller.devices.is_empty() => {
                DiscoveryReading {
                    title: failure.title(),
                    detail: failure.next_step(),
                    retry: Some(t("wireless-try-again")),
                    failed: true,
                }
            }
            _ => DiscoveryReading {
                title: t("wireless-none"),
                detail: t("wireless-none-detail"),
                retry: Some(t("wireless-search-again")),
                failed: false,
            },
        };
        let policy = &self.controller.options.stream_policy;
        SheetReading {
            open: true,
            layouts,
            alone,
            receivers,
            discovery,
            stream: self.target().map(|_| StreamReading {
                audio: self.controller.options.audio,
                adaptive: policy.adaptive,
                quality: t(if policy.adaptive {
                    "wireless-stream-auto"
                } else {
                    "wireless-stream-fixed"
                }),
                resolution: policy.resolution_limit.label().to_owned(),
                fps: policy.max_fps,
                rate: t_args(
                    "wireless-stream-fps",
                    &[(
                        "fps",
                        tilo_ui_base::i18n::ArgValue::Number(f64::from(policy.max_fps)),
                    )],
                ),
            }),
            asks_pin: self
                .target()
                .is_some_and(|device| device.protocol == ProjectionProtocol::AirPlay),
            chosen: chosen.unwrap_or_default(),
            status: self.status(),
            words: Words::now(),
        }
    }

    /// The wireless displays found, each with what its link is doing and the button that changes
    /// it; `chosen` is the one the person chose.
    fn receivers(&self, chosen: Option<&str>) -> Vec<ReceiverReading> {
        self.controller
            .devices
            .iter()
            .enumerate()
            .map(|(index, device)| {
                let (link, said) = match &self.controller.status {
                    ProjectionStatus::Connected { device_id } if *device_id == device.id => {
                        ("connected", t("wireless-connected"))
                    }
                    ProjectionStatus::Connecting { device_id } if *device_id == device.id => {
                        ("connecting", t("wireless-connecting"))
                    }
                    ProjectionStatus::Failed(failure) if index == self.controller.selected => {
                        ("failed", failure.title())
                    }
                    _ if device.detail.is_empty() => ("idle", device.protocol.label().to_owned()),
                    _ => (
                        "idle",
                        t_args(
                            "wireless-device-detail",
                            &[
                                (
                                    "protocol",
                                    tilo_ui_base::i18n::ArgValue::Text(
                                        device.protocol.label().to_owned(),
                                    ),
                                ),
                                (
                                    "detail",
                                    tilo_ui_base::i18n::ArgValue::Text(device.detail.clone()),
                                ),
                            ],
                        ),
                    ),
                };
                let button = match link {
                    "connected" => t("wireless-stop"),
                    "connecting" => t("wireless-wait"),
                    _ => t("wireless-connect"),
                };
                ReceiverReading {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    line: said,
                    link,
                    button,
                    asks_pin: device.protocol == ProjectionProtocol::AirPlay,
                    chosen: chosen == Some(device.id.as_str()),
                }
            })
            .collect()
    }

    /// The layout the sheet marks as current: the desktop's when two or more displays are attached,
    /// else the wireless stream's.
    fn active_layout(&self, outputs: &[OutputInfo]) -> Option<Layout> {
        if outputs.len() > 1 {
            Some(layout_of(displays::current(outputs)))
        } else {
            // One display shows nothing to arrange; a receiver is the only other screen there is.
            self.target()
                .map(|_| layout_of(wireless_layout_of(self.controller.options.mode)))
        }
    }

    /// Whether `layout` is something the displays or a receiver can do now: the attached displays
    /// can be arranged into it, or the chosen receiver can stream it. Nothing else is shown.
    fn layout_possible(&self, layout: Layout, outputs: &[OutputInfo]) -> bool {
        let arranged = outputs.len() > 1
            && match layout {
                Layout::Extend | Layout::Mirror => true,
                Layout::BuiltinOnly => !displays::arrange(DisplayMode::BuiltIn, outputs).is_empty(),
                Layout::ExternalOnly => {
                    !displays::arrange(DisplayMode::External, outputs).is_empty()
                }
            };
        arranged
            || wireless_mode_of(layout).is_some_and(|mode| {
                self.target().is_some() && self.controller.selected_device_supports(mode)
            })
    }
}

/// The `set-mode` action's name for `layout` .
fn layout_name(layout: Layout) -> &'static str {
    match layout {
        Layout::Extend => "extend",
        Layout::Mirror => "mirror",
        Layout::BuiltinOnly => "built-in",
        Layout::ExternalOnly => "external",
    }
}

/// The layout the sheet names for `mode` .
fn layout_of(mode: DisplayMode) -> Layout {
    match mode {
        DisplayMode::Next | DisplayMode::Extend => Layout::Extend,
        DisplayMode::Mirror => Layout::Mirror,
        DisplayMode::BuiltIn => Layout::BuiltinOnly,
        DisplayMode::External => Layout::ExternalOnly,
    }
}

/// The wireless stream layout that corresponds to a desktop layout. A receiver is an external
/// display, so "only this screen" has no stream.
fn wireless_mode_of(layout: Layout) -> Option<ProjectionMode> {
    match layout {
        Layout::Extend => Some(ProjectionMode::Extend),
        Layout::Mirror => Some(ProjectionMode::Mirror),
        Layout::ExternalOnly => Some(ProjectionMode::ExternalOnly),
        Layout::BuiltinOnly => None,
    }
}

/// The desktop layout a wireless stream layout is.
fn wireless_layout_of(mode: ProjectionMode) -> DisplayMode {
    match mode {
        ProjectionMode::Mirror => DisplayMode::Mirror,
        ProjectionMode::Extend => DisplayMode::Extend,
        ProjectionMode::ExternalOnly => DisplayMode::External,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver(protocol: tilo_projector::ProjectionProtocol) -> tilo_projector::ProjectionDevice {
        tilo_projector::ProjectionDevice {
            id: format!("{protocol:?}"),
            name: format!("{} display", protocol.label()),
            protocol,
            detail: "Test room".into(),
            modes: ProjectionMode::ALL.to_vec(),
            addresses: vec!["192.0.2.10".into()],
            port: 1234,
        }
    }

    /// A live projection of a receiver of a protocol that captures the screen itself is not
    /// streamed to: its own protocol already carries the desktop.
    #[test]
    fn only_a_receiver_that_cannot_capture_for_itself_is_sent_the_desktops_frames() {
        let wake: tilo_service::Wake = std::sync::Arc::new(|| ());
        let dir = tempfile::tempdir().expect("a runtime directory");
        let control = dir.path().join("control.sock");
        let mut sheet =
            DisplaySheet::new(Overlays::new(), Rc::default(), Some(control.clone()), &wake);

        assert!(
            sheet.video_stream().is_none(),
            "nothing is projected yet, so nothing is streamed"
        );

        sheet.controller.devices = tilo_projector::ProjectionProtocol::ALL
            .into_iter()
            .map(receiver)
            .collect();
        for (protocol, sent) in [
            (tilo_projector::ProjectionProtocol::AirPlay, false),
            (tilo_projector::ProjectionProtocol::Miracast, false),
            (tilo_projector::ProjectionProtocol::Chromecast, true),
            (tilo_projector::ProjectionProtocol::FCast, true),
        ] {
            let device_id = format!("{protocol:?}");
            for live in [
                ProjectionStatus::Connecting {
                    device_id: device_id.clone(),
                },
                ProjectionStatus::Connected {
                    device_id: device_id.clone(),
                },
            ] {
                sheet.controller.status = live;
                assert_eq!(
                    sheet.video_stream().is_some(),
                    sent,
                    "{protocol:?} is streamed the desktop only when it cannot capture it itself"
                );
            }
        }

        sheet.controller.status = ProjectionStatus::Connected {
            device_id: "Chromecast".into(),
        };
        let stream = sheet.video_stream().expect("a live projection is streamed");
        assert_eq!(
            stream.socket,
            crate::projection::video_socket(Some(&control)).expect("the projector's video socket"),
            "the frames go where the projector reads them"
        );
        assert_eq!(
            stream.policy, sheet.controller.options.stream_policy,
            "the receiver is sent at the options the person chose"
        );
        assert!(
            stream.asked.is_none(),
            "until the service reports a ceiling, the person's own choice stands"
        );

        sheet.controller.status = ProjectionStatus::Idle;
        assert!(
            sheet.video_stream().is_none(),
            "an ended projection streams nothing"
        );
        sheet.controller.status = ProjectionStatus::Connected {
            device_id: "a receiver that left".into(),
        };
        assert!(
            sheet.video_stream().is_none(),
            "a session of a receiver no longer listed streams nothing"
        );
    }

    /// The name a layout is chosen by is the one the displays' own action takes, so a choice at the
    /// sheet arranges them.
    /// A layout chosen says it is being saved until the displays answer, and why they refused it
    /// when they do; a new opening starts with nothing to say.
    #[test]
    fn a_chosen_layout_says_it_is_saving_and_why_it_was_refused() {
        let wake: tilo_service::Wake = std::sync::Arc::new(|| ());
        let dir = tempfile::tempdir().expect("a runtime directory");
        let mut sheet = DisplaySheet::new(
            Overlays::new(),
            Rc::default(),
            Some(dir.path().join("control.sock")),
            &wake,
        );
        let invocations = Invocations::default();
        let status = |sheet: &mut DisplaySheet| {
            sheet.follow(&[], false, &invocations);
            sheet.shown.borrow().reading.status.clone()
        };
        sheet.open();
        assert_eq!(status(&mut sheet), None, "nothing chosen, nothing to say");

        sheet.choose_layout(Layout::Mirror, &invocations);
        assert_eq!(
            invocations
                .borrow()
                .last()
                .map(|asked| asked.address.action.clone()),
            Some("set-mode".to_owned()),
            "the layout is asked of the displays"
        );
        assert_eq!(
            status(&mut sheet).as_deref(),
            Some("Saving display layout…")
        );

        sheet.refused("the second display is gone".to_owned());
        let refused = status(&mut sheet).expect("the refusal shows");
        assert!(
            refused.starts_with("Couldn't apply this layout: ")
                && refused.contains("the second display is gone"),
            "{refused}"
        );

        sheet.applied();
        assert_eq!(status(&mut sheet), None, "a layout in place needs no words");

        sheet.refused("the second display is gone".to_owned());
        sheet.close();
        status(&mut sheet);
        sheet.open();
        assert_eq!(status(&mut sheet), None, "a new opening starts quiet");
    }

    #[test]
    fn every_layout_is_chosen_by_the_name_its_layout_answers_to() {
        for (layout, mode) in [
            (Layout::Extend, DisplayMode::Extend),
            (Layout::Mirror, DisplayMode::Mirror),
            (Layout::BuiltinOnly, DisplayMode::BuiltIn),
            (Layout::ExternalOnly, DisplayMode::External),
        ] {
            assert_eq!(
                DisplayMode::named(layout_name(layout)),
                Some(mode),
                "{layout:?} is chosen by its own name"
            );
        }
    }
}
