//! The capture studio's layer over the desktop: the bar, its selection, and the
//! markup editor.
//!
//! The bar is this build's own view written in tilolang (`apps/tl/captures`),
//! run in the session's process over the studio's reading as the lock screen is
//! ([`PartView`]): every control it draws asks an action of the studio, and the
//! session answers it as it answers the same action from a key, the palette or
//! an agent. The view draws the whole studio — the bar, the rectangle the person
//! drags, the receipt of a shot and what became of a recording — and the session
//! lends it what only it knows: the windows, the displays and what came of every
//! capture.
//!
//! The markup editor is this build's own view too (`apps/tl/captures`): a part
//! over the picture read back from a screenshot whose marks are its own record,
//! so every stroke is a change history and the person's undo know. Its Save,
//! Copy, Open and Cancel reach the session as the studio's own actions, and what
//! it keeps is a capture like any other.
//!
//! The layer takes the pointer and the keys while the studio is drawn — a press
//! beside the bar is the bar's, as it was on a sheet — and it answers the
//! studio's actions while it is down, so the key that takes a screenshot works
//! with nothing of the studio on screen. What the person chose reaches the
//! session as the studio's asks ([`crate::captures::link::Ask`]), and what came
//! of a capture reaches the view as its reading, so the layer holds no capture of
//! its own.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use tilo_session_core::surface::{
    LayerPose, Placement, Scroll, ShellSurface, SurfaceIme, SurfaceKey, SurfaceLayer,
    SurfaceOutput, SurfaceTextInput,
};
use tilo_session_core::surfaces::{Look, Published};
use tilo_ui_base::capture::{AudioCaptureMode, CaptureDestination, SourceMode};
use tilo_ui_base::host_operation::ResourceOperationStart;
use ui::tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use ui::vello::kurbo::{Point, Rect};

use crate::captures::link::{Ask, Output, Selection, Studio, Take};
use crate::captures::presentation::Phase;
use crate::captures::raster::{self, MarkupExport, Stroke, Tool};
use crate::captures::resource::{CaptureEffect, resource_spec};
use crate::captures::shown::{MarkupShown, shown};
use crate::shell::part_view::{PartSurface, PartView, Spec};

/// The studio's part, as the overlay stack and assistive technology name it.
const PART: &str = "captures";

/// The markup editor's part, beside the bar's.
const MARKUP_PART: &str = "captures-markup";

/// The editor arriving from the control that opened it: the rect its layer is drawn at on its way
/// from that control to the display, and how much of it shows.
struct Arrival {
    /// The rect the layer is drawn at, from the control to the display it covers.
    rect: tilo_ui_base::motion::MotionValue<Rect>,
    /// How much of it shows: a small card cannot be read at a control's size, so it fades in as
    /// it grows.
    opacity: tilo_ui_base::motion::MotionValue<f64>,
    /// The display it comes to rest at, the pose's measure.
    rest: Rect,
}

/// The picture the markup editor draws on, as the session read it back.
struct MarkupPicture {
    rgba: std::sync::Arc<[u8]>,
    width: u32,
    height: u32,
}

/// The studio's layer over the desktop, drawn by this build's view.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a different thing the studio may have to say of the editor"
)]
pub(crate) struct Layer {
    /// The view: the bar and everything it draws over the display.
    part: PartView,
    /// The prepared view, or why it could not be: a session whose studio cannot
    /// run still answers its actions, so the key takes a screenshot.
    spec: Result<Spec, String>,
    /// The reading the view has now.
    reading: String,
    /// The studio's state the session and the view share.
    state: Studio,
    /// The person whose studio this is, as the view reads itself.
    person: String,
    /// Wakes the session's loop when the view has something to ask.
    waker: std::task::Waker,
    /// The displays as the compositor last said they are.
    outputs: Vec<SurfaceOutput>,
    /// Where the layer stands now, so a display that did not move is not placed
    /// again.
    placed: Option<SurfaceOutput>,
    /// Where a layer is drawn now, logical pixels and scale.
    placement: Placement,
    /// The theme the person chose: what the view and the editor draw in.
    theme: tilo_ui_base::Theme,
    /// The markup editor, while the last screenshot is being marked up.
    markup: Option<PartView>,
    /// The picture the editor draws on, as the session read it back: its pixels, its own size
    /// and the file it is.
    markup_picture: Option<MarkupPicture>,
    /// The file the editor opened: keeping its marks writes a screenshot of its own, which is
    /// what tells the editor its work is done.
    markup_path: PathBuf,
    /// The session is still reading the picture the editor draws on.
    markup_wanted: bool,
    /// The marks an action asked for before the picture was there to draw them
    /// on.
    pending_marks: Vec<Stroke>,
    /// The marked picture is to be kept once its marks are on.
    keeping: bool,
    /// The marked picture is on its way to its file: a second Save while that
    /// runs asks for no second file.
    saving: bool,
    /// The picture as the editor's view reads it: the address its bytes are read at, and its
    /// size. Built once when the editor opens, so the reading carries it and not a new encode
    /// every frame.
    markup_shown: Option<MarkupShown>,
    /// Something of the studio changed: the bar was put up or taken down, or a
    /// scene arrived. A studio nobody sees and nothing changed for costs the
    /// loop no frame.
    dirty: Rc<Cell<bool>>,
    /// The compositor is reading a frame of the desktop: the studio is not drawn
    /// for it, so nothing of the bar, its receipts or the rectangle the person
    /// draws is in a capture or a stream. The person's own eye never sees the
    /// difference: the read happens between two frames.
    hidden: Cell<bool>,
    /// Where the control the person pressed to mark the picture up stands, in the desktop's
    /// logical pixels: the editor arrives from it, as a view comes from the thing it opened.
    opening_from: Option<(f64, f64, f64, f64)>,
    /// The editor on its way from that control to the display, while it moves.
    arrival: Option<Arrival>,
}

std::thread_local! {
    /// The studio's layers on this thread's session, to be drawn in the theme the
    /// person chooses: a bar that comes up in it as the shell around it does.
    static MOUNTED: RefCell<Vec<std::rc::Weak<RefCell<Layer>>>> = const {
        RefCell::new(Vec::new())
    };
}

/// Draw the studio's bar in `theme`: the person changed their appearance.
pub(crate) fn set_theme(theme: &tilo_ui_base::Theme) {
    MOUNTED.with_borrow_mut(|mounted| {
        mounted.retain(|layer| {
            layer.upgrade().is_some_and(|layer| {
                layer.borrow_mut().set_theme(theme.clone());
                true
            })
        });
    });
}

impl Layer {
    /// The studio's layer over the desktop for `person`, drawing at `scale` and
    /// waking `waker` when its view has something to ask.
    ///
    /// The view is prepared now, so the first opening finds it ready.
    #[must_use]
    pub(crate) fn new(state: Studio, scale: f64, person: &str, waker: std::task::Waker) -> Self {
        let spec = tilolang_tilo::captures::compile().and_then(|compiled| {
            let dir = crate::parts::shipped_package(&compiled, PART)
                .ok_or("this build's capture studio could not be written to run")?;
            Ok(Spec {
                app: tilolang_tilo::captures::CAPTURES_APP.to_owned(),
                view: tilolang_tilo::captures::CAPTURES_VIEW.to_owned(),
                dir,
                root: None,
                surface: PartSurface {
                    id: crate::captures::resource::RESOURCE.to_owned(),
                    kind: crate::captures::resource::KIND.to_owned(),
                    app: tilolang_tilo::platform::SESSION_APP.to_owned(),
                    title: "Captures".to_owned(),
                    text: String::new(),
                },
            })
        });
        if let Err(why) = &spec {
            tracing::error!(%why, "the capture studio cannot be prepared: its actions still answer");
        }
        let presentation = state.presentation().clone();
        let part = PartView::new(PART, scale, Rc::new(move || presentation.is_drawn()));
        let dirty = Rc::new(Cell::new(true));
        state.marked(Rc::clone(&dirty));
        Self {
            part,
            spec,
            reading: String::new(),
            state,
            person: person.to_owned(),
            waker,
            outputs: Vec::new(),
            placed: None,
            placement: Placement {
                origin: (0, 0),
                size: (1, 1),
                scale,
            },
            theme: tilo_ui_base::Theme::dark(),
            markup: None,
            markup_picture: None,
            markup_path: PathBuf::new(),
            markup_wanted: false,
            pending_marks: Vec::new(),
            keeping: false,
            saving: false,
            markup_shown: None,
            dirty,
            hidden: Cell::new(false),
            opening_from: None,
            arrival: None,
        }
    }

    /// The control the person pressed to open the editor, where one did: the editor arrives from
    /// it. `None` (a key, an agent's action) opens it where it stands.
    pub(crate) fn opening_from(&mut self, rect: Option<(f64, f64, f64, f64)>) {
        self.opening_from = rect;
    }

    /// Draw the studio in `theme`, and the editor with it.
    pub(crate) fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        self.theme.clone_from(&theme);
        self.part.set_theme(theme.clone());
        if let Some(markup) = self.markup.as_mut() {
            markup.set_theme(theme);
        }
    }

    /// The bar is up, or on its way out: something of the studio is drawn.
    fn drawn(&self) -> bool {
        self.state.presentation().is_drawn()
    }

    /// Draw nothing of the studio until [`Self::shown`]: the compositor is
    /// reading a frame of the desktop, and nothing of the studio is in it.
    pub(crate) fn hide(&self) {
        self.hidden.set(true);
    }

    /// Draw the studio again: the frame the compositor read is taken.
    pub(crate) fn shown(&self) {
        self.hidden.set(false);
    }

    /// The reading the view shows now.
    fn current_reading(&self) -> String {
        let mut reading = shown(
            &self.state.link().scene(),
            self.state.presentation(),
            &self.state.link().choice(),
        );
        reading.markup.clone_from(&self.markup_shown);
        tilo_service::reading(&reading).to_string()
    }

    /// Stand the layer on the display the person works on, as the sheet stood:
    /// the one the presentation names while it is still there, else the first
    /// in reading order, left to right and top to bottom. A display unplugged
    /// from under the bar takes it to the one the person's eye starts at rather
    /// than leaving it on nothing.
    fn follow_place(&mut self) {
        let shown = || {
            self.outputs
                .iter()
                .filter(|output| output.rect.2 > 0 && output.rect.3 > 0)
        };
        let named = self.state.presentation().place();
        let Some(chosen) = named
            .and_then(|place| {
                self.outputs
                    .iter()
                    .find(|output| output.rect == place)
                    .copied()
            })
            .or_else(|| {
                shown()
                    .min_by_key(|output| (output.rect.0, output.rect.1))
                    .copied()
            })
        else {
            return;
        };
        let (x, y, width, height) = chosen.rect;
        let placement = Placement {
            origin: (x, y),
            size: (
                u32::try_from(width.max(1)).unwrap_or(1),
                u32::try_from(height.max(1)).unwrap_or(1),
            ),
            scale: chosen.scale,
        };
        self.placement = placement;
        if self.placed != Some(chosen) {
            self.placed = Some(chosen);
            // The view stands over exactly that display, so its own fractions
            // are that display's pixels and its pointer is the display's.
            self.part.outputs_changed(&[chosen]);
        }
        if let Some(markup) = self.markup.as_mut() {
            markup.place_at(placement);
        }
    }

    /// Open the view on the reading, or hand it the one that changed.
    fn sync_view(&mut self) {
        // The editor is the studio while it is up: the bar stays down under it.
        if self.markup.is_some() {
            if self.part.is_open() {
                self.part.close();
            }
            return;
        }
        if !self.drawn() {
            if self.part.is_open() {
                self.part.close();
            }
            self.reading.clear();
            return;
        }
        self.follow_place();
        let reading = self.current_reading();
        if self.part.is_open() {
            if reading != self.reading && self.part.publish(&reading) {
                self.reading = reading;
            }
            return;
        }
        let spec = match &self.spec {
            Ok(spec) => spec.clone(),
            Err(why) => {
                tracing::error!(%why, "the capture studio cannot show");
                return;
            }
        };
        let waker = self.waker.clone();
        match self.part.open(
            &spec,
            &self.person,
            std::sync::Arc::new(move || waker.wake_by_ref()),
            &reading,
        ) {
            Ok(()) => self.reading = reading,
            Err(why) => tracing::error!(%why, "the capture studio's view did not run"),
        }
    }

    /// Run what the view asked through the studio's own actions, as a key or an
    /// agent asks them.
    fn take_view_effects(&mut self) {
        let published = [resource_spec()];
        let mut effects = Vec::new();
        self.part.serve(|ask| {
            let arguments: serde_json::Map<String, serde_json::Value> = ask
                .arguments
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            let effect = tilo_service::decode::<CaptureEffect>(
                &published,
                &ask.resource,
                &ask.action,
                &arguments,
            )
            .map_err(|error| error.to_string())?;
            effects.push(effect);
            Ok(())
        });
        for effect in effects {
            if let Err(why) = self.effect(effect) {
                tracing::warn!(%why, "the studio refused what its bar asked");
            }
        }
    }

    /// The last capture: the screenshot while its receipt shows, else the
    /// recording that ended and kept a file.
    fn last_capture(&self) -> Option<PathBuf> {
        let scene = self.state.link().scene();
        if let Some(kept) = &scene.kept {
            return Some(kept.path.clone());
        }
        scene
            .finished
            .as_ref()
            .and_then(|finished| finished.path.clone())
    }

    /// Take the window an app's window request falls on when the person presses Enter: the window
    /// in front, else the first the compositor lists, as the bar this build drew itself chose.
    fn take_asked_window(&self) {
        let scene = self.state.link().scene();
        let Some(target) = scene
            .windows
            .iter()
            .find(|window| window.focused)
            .or_else(|| scene.windows.first())
        else {
            return;
        };
        let take = self.take_for(Some("window"), Some(&target.id), None);
        self.state.link().ask(Ask::Screenshot(take));
    }

    /// Take what the bar shows, as Enter does on the bar this build drew itself: a
    /// screenshot of every area it chose, or a recording of it.
    fn commit_choice(&self) {
        let choice = self.state.link().choice();
        match choice.output {
            Output::Screenshot => {
                let mut take = self.take_for(Some(source_word(choice.source)), None, None);
                take.include_pointer = choice.pointer;
                take.destination = CaptureDestination::FileAndClipboard;
                if nothing_in_front(&take) {
                    self.choose_a_window();
                    return;
                }
                self.state.link().ask(Ask::Screenshot(take));
            }
            Output::Recording => {
                let mut take = self.take_for(Some(source_word(choice.source)), None, None);
                take.include_pointer = choice.pointer;
                take.audio = choice.audio;
                if nothing_in_front(&take) {
                    self.choose_a_window();
                    return;
                }
                if take.source == SourceMode::Region && take.regions.is_empty() {
                    return;
                }
                self.state.link().ask(Ask::StartRecording(take));
            }
            // A live picture in a picture is a share stream of the same source, which the
            // share stack owns.
            Output::Pip => {}
        }
    }

    /// Take the areas an app asked for, as Enter does when the selector is up: what the
    /// person drew, one or several.
    fn commit_asked_area(&self) {
        if self.state.link().choice().regions.is_empty() {
            return;
        }
        let take = self.take_for(Some("region"), None, None);
        self.state.link().ask(Ask::Screenshot(take));
    }

    /// Move the last area the person drew by `(dx, dy)`, kept on the display: what the
    /// arrow keys do.
    fn nudge_last(&self, dx: f64, dy: f64) {
        let choice = self.state.link().choice();
        if choice.source != SourceMode::Region {
            return;
        }
        let (width, height) = (
            f64::from(self.placement.size.0),
            f64::from(self.placement.size.1),
        );
        let Some(region) = choice.regions.last() else {
            return;
        };
        let x = (region.x0 + dx).clamp(0.0, (width - region.width()).max(0.0));
        let y = (region.y0 + dy).clamp(0.0, (height - region.height()).max(0.0));
        let moved = Rect::new(x, y, x + region.width(), y + region.height());
        self.state.link().update_choice(|choice| {
            if let Some(last) = choice.regions.last_mut() {
                *last = moved;
            }
        });
    }

    /// Take the last area the person drew away: what Backspace does.
    fn pop_last(&self) {
        self.state.link().update_choice(|choice| {
            if choice.source == SourceMode::Region {
                choice.regions.pop();
            }
        });
    }

    /// Whether the bar waits on the person to pick where a screenshot goes: its receipt stays
    /// while it does.
    pub(crate) fn receipt_held(&self) -> bool {
        self.state.link().choice().busy
    }

    /// The take `source` names, as a view asked for it: the window it named, the
    /// selections it drew, and what it keeps with it.
    fn take_for(
        &self,
        source: Option<&str>,
        window: Option<&str>,
        regions: Option<&[String]>,
    ) -> Take {
        let scene = self.state.link().scene();
        let choice = self.state.link().choice();
        let source = match source.map(str::trim) {
            Some("window") => SourceMode::Window,
            Some("region") => SourceMode::Region,
            Some("strip") => SourceMode::Strip,
            _ => SourceMode::Display,
        };
        let targets: Vec<String> = match window.map(str::trim) {
            Some(id) => vec![id.to_owned()],
            // The focused window when the caller named none.
            None => scene
                .windows
                .iter()
                .find(|target| target.focused)
                .map(|target| vec![target.id.clone()])
                .unwrap_or_default(),
        };
        Take {
            source,
            regions: if source == SourceMode::Region {
                regions.map_or_else(|| choice.regions.clone(), regions_of)
            } else {
                Vec::new()
            },
            anchors: Vec::new(),
            targets,
            include_pointer: false,
            audio: AudioCaptureMode::None,
            destination: CaptureDestination::File,
        }
    }

    /// Carry out `effect` on the studio, as the bar's own controls do.
    ///
    /// # Errors
    /// Why it could not be done, in the caller's words.
    #[allow(
        clippy::too_many_lines,
        reason = "one arm for each action the studio publishes, each a few lines"
    )]
    pub(crate) fn effect(&mut self, effect: CaptureEffect) -> Result<(), String> {
        match effect {
            CaptureEffect::Open { mode } => {
                if let Some(mode) = mode {
                    self.state.link().open_on(mode.into());
                }
                self.state.presentation().open(false);
            }
            CaptureEffect::Screenshot {
                source,
                window,
                regions,
                pointer,
                destination,
            } => {
                let mut take =
                    self.take_for(source.as_deref(), window.as_deref(), regions.as_deref());
                take.include_pointer = pointer.unwrap_or(false);
                if let Some(destination) = destination.as_deref() {
                    take.destination = destination_of(destination);
                }
                if nothing_in_front(&take) {
                    // No window is in front to take: the person picks one in
                    // the studio, as a shortcut that names no window does.
                    self.choose_a_window();
                    return Ok(());
                }
                self.state.link().ask(Ask::Screenshot(take));
            }
            CaptureEffect::Record {
                source,
                window,
                regions,
                audio,
                pointer,
            } => {
                let mut take =
                    self.take_for(source.as_deref(), window.as_deref(), regions.as_deref());
                take.include_pointer = pointer.unwrap_or(false);
                if let Some(audio) = audio.as_deref() {
                    take.audio = audio_of(audio);
                }
                if nothing_in_front(&take) {
                    self.choose_a_window();
                    return Ok(());
                }
                if take.source == SourceMode::Region && take.regions.is_empty() {
                    return Err("a region recording needs a selection made in the studio".into());
                }
                self.state.link().ask(Ask::StartRecording(take));
            }
            CaptureEffect::Choose {
                output,
                source,
                regions,
                mode,
                pointer,
                audio,
                destination,
                busy,
            } => {
                self.state.link().update_choice(|choice| {
                    if let Some(output) = output.as_deref() {
                        choice.output = output_of(output);
                    }
                    if let Some(source) = source.as_deref() {
                        choice.source = source_of(source);
                    }
                    if let Some(regions) = regions.as_deref() {
                        let changed = regions_of(regions);
                        match mode.as_deref() {
                            Some("add") => choice.regions.extend(changed),
                            Some("replace-last") => {
                                if let Some(last) = choice.regions.last_mut() {
                                    if let Some(one) = changed.into_iter().next() {
                                        *last = one;
                                    }
                                } else {
                                    choice.regions = changed;
                                }
                            }
                            Some("none") => {}
                            _ => choice.regions = changed,
                        }
                    }
                    if let Some(pointer) = pointer {
                        choice.pointer = pointer;
                    }
                    if let Some(audio) = audio.as_deref() {
                        choice.audio = audio_of(audio);
                    }
                    if let Some(destination) = destination.as_deref() {
                        choice.destination = destination_of(destination);
                    }
                    if let Some(busy) = busy {
                        choice.busy = busy;
                    }
                });
            }
            CaptureEffect::StopRecording => self.state.link().ask(Ask::StopRecording),
            CaptureEffect::PauseRecording => self.state.link().ask(Ask::PauseRecording),
            CaptureEffect::ResumeRecording => self.state.link().ask(Ask::ResumeRecording),
            // The last half minute when a buffer keeps one. With nothing kept
            // there is nothing to save: the person's chord starts a recording
            // instead, unless one already runs.
            CaptureEffect::SaveReplay => {
                let scene = self.state.link().scene();
                if scene.replay.is_some() {
                    self.state.link().ask(Ask::SaveReplay);
                } else if scene.recording.is_none() {
                    self.state
                        .link()
                        .open_on(tilo_ui_base::capture::CaptureMode::Recording);
                    self.state.presentation().open(false);
                }
            }
            CaptureEffect::KeepReplay { audio } => {
                let mut take = self.take_for(None, None, None);
                take.source = SourceMode::Display;
                take.audio = audio.as_deref().map_or(AudioCaptureMode::System, audio_of);
                self.state.link().ask(Ask::StartReplay(take));
            }
            CaptureEffect::StopReplay => {
                self.state.link().ask(Ask::StopReplay);
            }
            CaptureEffect::Send { to } => return self.send(&to),
            CaptureEffect::CopyLast => {
                if self.state.link().scene().kept.is_none() {
                    return Err("there is no screenshot to copy: take one first".to_owned());
                }
                self.state.link().ask(Ask::CopyLast);
            }
            CaptureEffect::OpenLast => match self.last_capture() {
                Some(path) => self.state.link().ask(Ask::Open(path)),
                None => return Err("there is no capture to open: take one first".to_owned()),
            },
            CaptureEffect::RevealLast => match self.last_capture() {
                Some(path) => self.state.link().ask(Ask::Reveal(path)),
                None => return Err("there is no capture to show: take one first".to_owned()),
            },
            CaptureEffect::Dismiss => {
                self.state.presentation().close();
            }
            CaptureEffect::MarkupUndo => {
                self.markup_open()?;
                let person = self.person.clone();
                let undone = self
                    .markup
                    .as_mut()
                    .is_some_and(|markup| markup.undo_root(&person));
                if !undone {
                    return Err("there is no mark to undo".to_owned());
                }
            }
            CaptureEffect::MarkupRedo => {
                self.markup_open()?;
                let person = self.person.clone();
                let redone = self
                    .markup
                    .as_mut()
                    .is_some_and(|markup| markup.redo_root(&person));
                if !redone {
                    return Err("there is no mark to redo".to_owned());
                }
            }
            CaptureEffect::MarkupKeep => {
                self.markup_open()?;
                self.keeping = true;
                self.keep_markup_when_asked();
            }
            CaptureEffect::MarkupCopy => {
                self.markup_open()?;
                let export = self.flatten_markup()?;
                self.state.link().ask(Ask::CopyMarkup(export));
            }
            CaptureEffect::MarkupCancel => self.close_markup(),
            effect @ CaptureEffect::Annotate { .. } => return self.annotate(effect),
        }
        Ok(())
    }

    /// The person picks a window in the studio, over the windows it lists.
    fn choose_a_window(&self) {
        self.state
            .link()
            .open_on(tilo_ui_base::capture::CaptureMode::Screenshot);
        self.state.presentation().open(false);
    }

    /// Offer the last screenshot to `to`: `device:<id>`, as the reading lists
    /// it, or `workspace` for this workspace's files.
    fn send(&self, to: &str) -> Result<(), String> {
        let to = to.trim();
        if to == "workspace" {
            self.state.link().ask(Ask::SendLastToWorkspace);
            return Ok(());
        }
        let Some(id) = to.strip_prefix("device:") else {
            return Err(format!(
                "`{to}` names no place to send to: `device:<id>`, or `workspace`"
            ));
        };
        if id.is_empty() {
            return Err("a send names a device, or the workspace".to_owned());
        }
        self.state.link().ask(Ask::SendLastTo(id.to_owned()));
        Ok(())
    }

    /// The editor is open, or why the action cannot mark a picture up.
    fn markup_open(&self) -> Result<(), String> {
        if self.markup.is_some() {
            Ok(())
        } else {
            Err("there is no picture being marked up: annotate one first".to_owned())
        }
    }

    /// Mark the last screenshot up, as the action `effect` names: the editor
    /// opens on it, and the stroke it gives is drawn on it as a drag with that
    /// tool is.
    fn annotate(&mut self, effect: CaptureEffect) -> Result<(), String> {
        let CaptureEffect::Annotate {
            shape,
            color,
            width,
            points,
            keep,
        } = effect
        else {
            return Err("not an annotation".into());
        };
        if self.state.link().scene().kept.is_none() {
            return Err("there is no screenshot to mark up: take one first".into());
        }
        if let Some(stroke) =
            raster::stroke_of(shape.as_deref(), color.as_deref(), width, points.as_deref())
        {
            if self.markup.is_some() {
                self.add_markup_stroke(&stroke)?;
            } else {
                self.pending_marks.push(stroke);
            }
        }
        if keep == Some(true) {
            self.keeping = true;
        }
        if self.markup.is_none() && !self.markup_wanted {
            self.markup_wanted = true;
            self.state.link().ask(Ask::AnnotateLast);
        }
        self.keep_markup_when_asked();
        Ok(())
    }

    /// Draw `stroke` on the editor's record, through the package's own action, so the mark is the
    /// change the view's drag makes: attributed, history's, and one the person's undo takes back.
    fn add_markup_stroke(&mut self, stroke: &Stroke) -> Result<(), String> {
        let Some(markup) = self.markup.as_mut() else {
            return Ok(());
        };
        let tool = match stroke.tool {
            Tool::Pen => "pen",
            Tool::Highlighter => "highlighter",
            Tool::Arrow => "arrow",
            Tool::Rectangle => "rectangle",
            Tool::Redact => "redact",
        };
        let points: Vec<tilolang_tilo::runtime::Value> = stroke
            .points
            .iter()
            .flat_map(|point| {
                [
                    tilolang_tilo::runtime::Value::Float(point.x),
                    tilolang_tilo::runtime::Value::Float(point.y),
                ]
            })
            .collect();
        markup.invoke_root(
            &self.person,
            "add_stroke",
            vec![
                tilolang_tilo::runtime::Value::Text(tool.to_owned()),
                tilolang_tilo::runtime::Value::Text(ink_hex(stroke.colour)),
                tilolang_tilo::runtime::Value::Float(stroke.width_px),
                tilolang_tilo::runtime::Value::List(points),
            ],
        )
    }

    /// Show the picture the session read back for the markup editor, once: the
    /// editor's view draws on it, with the marks an action queued for it.
    fn take_markup_picture(&mut self) {
        let Some(image) = self.state.link().take_markup() else {
            return;
        };
        let Some(picture) = picture_address(&image.rgba, image.width, image.height) else {
            tracing::error!("the screenshot could not be encoded for the markup editor");
            self.close_markup();
            return;
        };
        let spec = Spec {
            app: tilolang_tilo::captures::CAPTURES_APP.to_owned(),
            view: "editor".to_owned(),
            dir: {
                let Some(dir) = tilolang_tilo::captures::compile()
                    .ok()
                    .and_then(|compiled| crate::parts::shipped_package(&compiled, PART))
                else {
                    tracing::error!("this build's markup editor could not be written to run");
                    self.close_markup();
                    return;
                };
                dir
            },
            root: Some("markup".to_owned()),
            surface: PartSurface {
                id: crate::captures::resource::RESOURCE.to_owned(),
                kind: crate::captures::resource::KIND.to_owned(),
                app: tilolang_tilo::platform::SESSION_APP.to_owned(),
                title: "Captures markup".to_owned(),
                text: String::new(),
            },
        };
        self.markup_picture = Some(MarkupPicture {
            rgba: image.rgba,
            width: image.width,
            height: image.height,
        });
        self.markup_shown = Some(MarkupShown {
            picture,
            width: image.width,
            height: image.height,
        });
        // The editor stands over the display the studio works on: its view turns its own
        // fractions into that display's pixels by the place the reading names.
        let (x, y) = self.placement.origin;
        let (w, h) = self.placement.size;
        self.state.presentation().place_at(Some((
            x,
            y,
            i32::try_from(w).unwrap_or(i32::MAX),
            i32::try_from(h).unwrap_or(i32::MAX),
        )));
        let reading = self.current_reading();
        let waker = self.waker.clone();
        let mut part = PartView::new(MARKUP_PART, self.placement.scale, Rc::new(|| true));
        part.set_theme(self.theme.clone());
        part.place_at(self.placement);
        if let Err(why) = part.open(
            &spec,
            &self.person,
            std::sync::Arc::new(move || waker.wake_by_ref()),
            &reading,
        ) {
            tracing::error!(%why, "the markup editor did not run");
            self.markup_picture = None;
            self.markup_shown = None;
            self.close_markup();
            return;
        }
        self.markup = Some(part);
        self.markup_path = image.path;
        self.markup_wanted = false;
        self.saving = false;
        self.arrive();
        // The editor is the studio now: the bar stays down under it.
        self.part.close();
        let pending = std::mem::take(&mut self.pending_marks);
        for stroke in pending {
            if let Err(why) = self.add_markup_stroke(&stroke) {
                tracing::warn!(%why, "a mark an action asked for was not drawn");
            }
        }
        self.keep_markup_when_asked();
    }

    /// Start the editor on its way from the control that opened it: the shared zoom, as a window
    /// comes from its place on its strip. Nothing moves for a reduced-motion person, a still
    /// theme, or an editor a key or an agent opened with no control of its own.
    fn arrive(&mut self) {
        use tilo_ui_base::motion::{Direction, MotionValue, Zoom};
        use tilo_ui_base::tokens::MotionSource;

        let Some((fx, fy, fw, fh)) = self.opening_from.take() else {
            return;
        };
        let (x, y) = self.placement.origin;
        let (w, h) = self.placement.size;
        let display = Rect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x) + f64::from(w),
            f64::from(y) + f64::from(h),
        );
        let pressed = Rect::new(fx, fy, fx + fw, fy + fh);
        if pressed.width() < 2.0
            || pressed.height() < 2.0
            || display.width() < 2.0
            || display.height() < 2.0
        {
            return;
        }
        let motion = self.theme.motion();
        if motion.reduced() {
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        let source = tilo_ui_base::motion::recent_input(now).unwrap_or(MotionSource::Action);
        let mut carrying = MotionValue::new(pressed);
        carrying.set(
            display,
            Zoom::timing(pressed, display, Direction::Enter, motion, source),
            now,
        );
        // A card the size of a control cannot be read: it fades in as it grows, as the contents
        // of a zooming window do.
        let mut opacity = MotionValue::new(0.0);
        opacity.set(
            1.0,
            Zoom::timing(display, display, Direction::Enter, motion, source),
            now,
        );
        self.arrival = Some(Arrival {
            rect: carrying,
            opacity,
            rest: display,
        });
    }

    /// Run what the editor's view asked through the studio's own actions, as its buttons, a key
    /// or an agent asks them.
    fn take_markup_effects(&mut self) {
        let published = [resource_spec()];
        let mut effects = Vec::new();
        if let Some(markup) = self.markup.as_mut() {
            markup.serve(|ask| {
                let arguments: serde_json::Map<String, serde_json::Value> = ask
                    .arguments
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                let effect = tilo_service::decode::<CaptureEffect>(
                    &published,
                    &ask.resource,
                    &ask.action,
                    &arguments,
                )
                .map_err(|error| error.to_string())?;
                effects.push(effect);
                Ok(())
            });
        }
        for effect in effects {
            if let Err(why) = self.effect(effect) {
                tracing::warn!(%why, "the markup editor refused what its view asked");
            }
        }
    }

    /// The marks the editor's record holds, as the picture's pixels are drawn through.
    fn markup_strokes(&self) -> Result<Vec<Stroke>, String> {
        let Some(markup) = self.markup.as_ref() else {
            return Err("the markup editor is not open".to_owned());
        };
        let Some(tilolang_tilo::runtime::Value::List(items)) = markup.read_root("strokes") else {
            return Err("the editor's marks could not be read".to_owned());
        };
        let mut strokes = Vec::with_capacity(items.len());
        for item in items {
            let tilolang_tilo::runtime::Value::Ref(stroke) = item else {
                continue;
            };
            let text = |field: &str| match markup.read(&stroke.target, field) {
                Some(tilolang_tilo::runtime::Value::Text(text)) => Some(text),
                _ => None,
            };
            let number = |field: &str| match markup.read(&stroke.target, field) {
                Some(tilolang_tilo::runtime::Value::Float(number)) => Some(number),
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "a width written as a whole number"
                )]
                Some(tilolang_tilo::runtime::Value::Int(number)) => Some(number as f64),
                _ => None,
            };
            let Some(tool) = text("tool").and_then(|tool| Tool::of(&tool)) else {
                continue;
            };
            let colour = text("colour")
                .and_then(|colour| raster::ink_of(&colour))
                .unwrap_or([244, 84, 92, 255]);
            let width_px = number("width").unwrap_or(4.0);
            let Some(tilolang_tilo::runtime::Value::List(points)) =
                markup.read(&stroke.target, "points")
            else {
                continue;
            };
            let points: Vec<Point> = points
                .chunks_exact(2)
                .filter_map(|pair| match pair {
                    [
                        tilolang_tilo::runtime::Value::Float(x),
                        tilolang_tilo::runtime::Value::Float(y),
                    ] => Some(Point::new(*x, *y)),
                    _ => None,
                })
                .collect();
            if points.is_empty() {
                continue;
            }
            strokes.push(Stroke {
                tool,
                colour,
                width_px,
                points,
            });
        }
        Ok(strokes)
    }

    /// The picture with its marks on it, as a file or the clipboard keeps it.
    fn flatten_markup(&self) -> Result<MarkupExport, String> {
        let picture = self
            .markup_picture
            .as_ref()
            .ok_or_else(|| "the markup editor has no picture".to_owned())?;
        let strokes = self.markup_strokes()?;
        Ok(raster::flatten(
            &picture.rgba,
            picture.width,
            picture.height,
            &strokes,
        ))
    }

    /// Keep the marked picture once it has its marks: the person pressed Save,
    /// or an action asked for the picture to be kept now.
    fn keep_markup_when_asked(&mut self) {
        if !self.keeping || self.markup.is_none() {
            return;
        }
        match self.flatten_markup() {
            Ok(export) => self.save_markup(export),
            Err(why) => tracing::warn!(%why, "the marked picture was not written"),
        }
    }

    fn save_markup(&mut self, export: MarkupExport) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.state.link().ask(Ask::SaveMarkup(export));
    }

    /// Put the editor away: nothing of the marked picture is kept.
    fn close_markup(&mut self) {
        if self.markup.take().is_none() && !self.markup_wanted {
            return;
        }
        self.markup_wanted = false;
        self.markup_picture = None;
        self.markup_shown = None;
        self.arrival = None;
        self.pending_marks.clear();
        self.keeping = false;
        self.saving = false;
    }

    /// The marked picture was kept as a screenshot of its own: the receipt says what became of it,
    /// and the editor has done its work.
    fn close_when_marked(&mut self) {
        if self.markup.is_none() {
            return;
        }
        let kept = self.state.link().scene().kept;
        if kept.is_some_and(|kept| kept.path != self.markup_path) {
            self.close_markup();
        }
    }

    /// The picture as the editor's view reads it, if the editor is open.
    pub(crate) fn markup_shown(&self) -> Option<MarkupShown> {
        self.markup_shown.clone()
    }

    /// Whether the markup editor stands over the studio.
    fn marking(&self) -> bool {
        self.markup.is_some()
    }
}

/// What the bar makes, as its view names it: `screenshot`, `recording` or
/// `picture_in_picture`; a screenshot when it names another word.
fn output_of(output: &str) -> Output {
    match output.trim() {
        "recording" => Output::Recording,
        "picture_in_picture" => Output::Pip,
        _ => Output::Screenshot,
    }
}

/// What of the desktop a capture takes, as its view names it.
fn source_of(source: &str) -> SourceMode {
    match source.trim() {
        "window" => SourceMode::Window,
        "region" => SourceMode::Region,
        "strip" => SourceMode::Strip,
        _ => SourceMode::Display,
    }
}

/// What a take of `source` captures, as the studio's verbs name it.
fn source_word(source: SourceMode) -> &'static str {
    match source {
        SourceMode::Display => "display",
        SourceMode::Window => "window",
        SourceMode::Region => "region",
        SourceMode::Strip => "strip",
    }
}

/// The areas a view drew, each `x,y,width,height` in the display's logical
/// pixels, as the studio takes them; a string it cannot read names nothing.
fn regions_of(regions: &[String]) -> Vec<Rect> {
    regions
        .iter()
        .filter_map(|region| region_of(region))
        .collect()
}

fn region_of(region: &str) -> Option<Rect> {
    let mut parts = region.split(',').map(|part| part.trim().parse::<f64>());
    let x = parts.next()?.ok()?;
    let y = parts.next()?.ok()?;
    let width = parts.next()?.ok()?;
    let height = parts.next()?.ok()?;
    (width > 0.0 && height > 0.0).then(|| Rect::new(x, y, x + width, y + height))
}

/// The picture as the editor's view reads it: a PNG carried in its own address, so the view
/// needs no store to read it and it travels in the reading once.
fn picture_address(rgba: &[u8], width: u32, height: u32) -> Option<String> {
    use base64::Engine as _;
    let png = tilo_ui_base::png::encode_rgba8(width, height, rgba).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

/// The ink `colour` as the view's record writes it, `#rrggbbaa`.
fn ink_hex(colour: [u8; 4]) -> String {
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        colour[0], colour[1], colour[2], colour[3]
    )
}

/// Whether `take` asks for the window in front and there is none to take: the
/// studio then comes up to choose one rather than answering with a failure the
/// person never saw.
fn nothing_in_front(take: &Take) -> bool {
    take.source == SourceMode::Window && take.targets.is_empty()
}

/// The sound an action names: `none`, `system`, `microphone` or
/// `system-and-microphone`; the system's own when it names another word.
fn audio_of(audio: &str) -> AudioCaptureMode {
    match audio.trim() {
        "none" => AudioCaptureMode::None,
        "microphone" => AudioCaptureMode::Microphone,
        "system-and-microphone" => AudioCaptureMode::SystemAndMicrophone,
        _ => AudioCaptureMode::System,
    }
}

/// Where an action says what it captures goes: `file`, `clipboard` or `both`;
/// the file's when it names another word.
fn destination_of(destination: &str) -> CaptureDestination {
    match destination.trim() {
        "clipboard" => CaptureDestination::Clipboard,
        "both" => CaptureDestination::FileAndClipboard,
        _ => CaptureDestination::File,
    }
}

impl ShellSurface for Layer {
    fn layers(&self) -> Vec<SurfaceLayer> {
        if self.hidden.get() {
            return Vec::new();
        }
        if let Some(markup) = self.markup.as_ref() {
            let mut layers = markup.layers();
            if let Some(arrival) = self.arrival.as_ref() {
                let now = tilo_ui_base::motion::frame_now();
                let drawn = arrival.rect.get(now);
                let rest = arrival.rest;
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "an opacity is clamped to 0..=1 before it narrows"
                )]
                let opacity = arrival.opacity.get(now).clamp(0.0, 1.0) as f32;
                let scale = if rest.width() > 0.0 {
                    drawn.width() / rest.width()
                } else {
                    1.0
                };
                let pose = LayerPose {
                    scale,
                    opacity,
                    anchor: (0.0, 0.0),
                    offset: (drawn.x0 - rest.x0, drawn.y0 - rest.y0),
                };
                for layer in &mut layers {
                    layer.pose = pose;
                }
            }
            return layers;
        }
        if !self.drawn() {
            return Vec::new();
        }
        self.part.layers()
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        if self.marking() {
            return true;
        }
        // The studio is modal on its display while it is drawn: a press beside
        // the bar is the bar's, which takes it as one outside, as a press beside
        // a sheet's card was the sheet's.
        self.drawn()
    }

    fn takes_fingers(&self, x: f64, y: f64) -> bool {
        if self.marking() {
            return true;
        }
        self.drawn() && self.part.takes_fingers(x, y)
    }

    fn finger(
        &mut self,
        slot: u32,
        phase: tilo_session_core::surface::FingerPhase,
        x: f64,
        y: f64,
    ) {
        if let Some(markup) = self.markup.as_mut() {
            markup.finger(slot, phase, x, y);
        } else {
            self.part.finger(slot, phase, x, y);
        }
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        if let Some(markup) = self.markup.as_mut() {
            markup.pointer_motion(x, y);
        } else {
            self.part.pointer_motion(x, y);
        }
    }

    fn pointer_leave(&mut self) {
        if let Some(markup) = self.markup.as_mut() {
            markup.pointer_leave();
        } else {
            self.part.pointer_leave();
        }
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        if let Some(markup) = self.markup.as_mut() {
            markup.pointer_button(button, pressed);
        } else {
            self.part.pointer_button(button, pressed);
        }
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        if let Some(markup) = self.markup.as_mut() {
            markup.pointer_axis(scroll);
        } else {
            self.part.pointer_axis(scroll);
        }
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        if let Some(markup) = self.markup.as_mut() {
            markup.pointer_modifiers(held);
        } else {
            self.part.pointer_modifiers(held);
        }
    }

    fn wants_keyboard(&self) -> bool {
        if self.marking() {
            return true;
        }
        // A studio in sight takes the keys: its chords put it away, whatever
        // window has the focus behind it.
        self.drawn()
    }

    fn claim_key(
        &mut self,
        key: &SurfaceKey,
        locked: bool,
        inhibited: bool,
    ) -> tilo_session_core::surface::KeyClaim {
        if self.marking() {
            // The editor's own keys: Escape puts it away, the arrows nudge a
            // selection, Enter keeps what it drew.
            return tilo_session_core::surface::KeyClaim::Take;
        }
        if !self.drawn() {
            return tilo_session_core::surface::KeyClaim::Pass;
        }
        // Escape puts the bar away; Enter and Space take what it shows; the arrow
        // keys move the area drawn and Backspace takes it away, as they did on the
        // bar this build drew itself.
        let region_key = matches!(
            key.keysym,
            xkeysym::key::Left
                | xkeysym::key::Right
                | xkeysym::key::Up
                | xkeysym::key::Down
                | xkeysym::key::BackSpace
                | xkeysym::key::Delete
        ) && self.state.link().choice().source == SourceMode::Region;
        if key.pressed
            && (matches!(
                key.keysym,
                xkeysym::key::Escape | xkeysym::key::Return | xkeysym::key::space
            ) || region_key)
        {
            return tilo_session_core::surface::KeyClaim::Take;
        }
        // What a field the view draws answers — its text, the keys that move in
        // one — is the view's, as any part's is.
        ShellSurface::claim_key(&mut self.part, key, locked, inhibited)
    }

    fn key(&mut self, key: &SurfaceKey) {
        if self.markup.is_some() {
            if key.pressed {
                let chord = key.modifiers.ctrl || key.modifiers.logo;
                match key.unmodified_keysym {
                    xkeysym::key::Escape => {
                        let _ = self.effect(CaptureEffect::MarkupCancel);
                        return;
                    }
                    xkeysym::key::Return if !chord => {
                        let _ = self.effect(CaptureEffect::MarkupKeep);
                        return;
                    }
                    xkeysym::key::z if chord => {
                        let effect = if key.modifiers.shift {
                            CaptureEffect::MarkupRedo
                        } else {
                            CaptureEffect::MarkupUndo
                        };
                        let _ = self.effect(effect);
                        return;
                    }
                    xkeysym::key::y if chord => {
                        let _ = self.effect(CaptureEffect::MarkupRedo);
                        return;
                    }
                    _ => {}
                }
            }
            if let Some(markup) = self.markup.as_mut() {
                markup.key(key);
            }
            self.take_markup_effects();
            return;
        }
        if key.pressed && self.drawn() {
            match key.keysym {
                xkeysym::key::Escape => {
                    self.state.presentation().close();
                    return;
                }
                xkeysym::key::Return | xkeysym::key::space => {
                    match self.state.link().scene().asking {
                        Some(Selection::Window) => self.take_asked_window(),
                        Some(Selection::Area) => self.commit_asked_area(),
                        None => self.commit_choice(),
                    }
                    return;
                }
                xkeysym::key::Left
                | xkeysym::key::Right
                | xkeysym::key::Up
                | xkeysym::key::Down
                    if self.state.link().choice().source == SourceMode::Region =>
                {
                    let step = if key.modifiers.shift { 10.0 } else { 1.0 };
                    let (dx, dy) = match key.keysym {
                        xkeysym::key::Left => (-step, 0.0),
                        xkeysym::key::Right => (step, 0.0),
                        xkeysym::key::Up => (0.0, -step),
                        _ => (0.0, step),
                    };
                    self.nudge_last(dx, dy);
                    return;
                }
                xkeysym::key::BackSpace | xkeysym::key::Delete
                    if self.state.link().choice().source == SourceMode::Region =>
                {
                    self.pop_last();
                    return;
                }
                _ => {}
            }
        }
        // A press that began before the studio was shown is not the person's
        // answer to it.
        let already_pressing = key.pressed
            && self
                .state
                .presentation()
                .opened_at()
                .is_some_and(|shown| key.at < shown);
        if !already_pressing {
            self.part.key(key);
        }
        self.take_view_effects();
    }

    fn text_input(&self) -> Option<SurfaceTextInput> {
        if let Some(markup) = self.markup.as_ref() {
            return markup.text_input();
        }
        self.part.text_input()
    }

    fn ime(&mut self, event: SurfaceIme) {
        if let Some(markup) = self.markup.as_mut() {
            markup.ime(event);
        } else {
            self.part.ime(event);
        }
    }

    fn phase(&self) -> &'static str {
        "the captures"
    }

    fn prepare_frame(&mut self) -> bool {
        // The bar on its way out has drawn its leave: only then is nothing of
        // the studio on screen.
        if self.state.presentation().phase() == Phase::Leaving {
            // What the view drew is no longer drawn: the frame that clears it is owed, whether or
            // not the view itself had anything left to draw.
            if self.part.is_open() {
                let _ = self.part.prepare_frame();
                self.part.close();
            }
            self.state.presentation().gone();
            self.close_markup();
            return true;
        }
        let changed = self.dirty.replace(false);
        self.sync_view();
        self.take_markup_picture();
        self.close_when_marked();
        if let Some(markup) = self.markup.as_mut() {
            let drew = markup.prepare_frame();
            self.take_markup_effects();
            return drew || changed;
        }
        if !self.drawn() {
            return changed;
        }
        let drew = self.part.prepare_frame();
        self.take_view_effects();
        drew || changed
    }

    fn next_deadline(&self) -> Option<std::time::Instant> {
        if let Some(arrival) = self.arrival.as_ref() {
            let now = tilo_ui_base::motion::frame_now();
            if arrival.rect.is_moving(now) || arrival.opacity.is_moving(now) {
                return arrival
                    .rect
                    .settles_at()
                    .or_else(|| arrival.opacity.settles_at())
                    .or(Some(now + std::time::Duration::from_millis(16)));
            }
        }
        if let Some(markup) = self.markup.as_ref() {
            return markup.next_deadline();
        }
        self.drawn().then(|| self.part.next_deadline()).flatten()
    }

    fn set_frame_interval(&mut self, interval: std::time::Duration) {
        if let Some(markup) = self.markup.as_mut() {
            markup.set_frame_interval(interval);
        } else {
            self.part.set_frame_interval(interval);
        }
    }

    fn cursor(&self) -> tilo_session_core::surface::CursorIcon {
        match self.markup.as_ref() {
            Some(markup) => markup.cursor(),
            None => self.part.cursor(),
        }
    }

    fn backdrops(&self) -> Vec<tilo_session_core::surface::BackdropRequest> {
        match self.markup.as_ref() {
            Some(markup) => markup.backdrops(),
            None => self.part.backdrops(),
        }
    }

    fn set_backdrops(&mut self, images: Vec<Option<tilo_session_core::surface::BackdropImage>>) {
        if let Some(markup) = self.markup.as_mut() {
            markup.set_backdrops(images);
        } else {
            self.part.set_backdrops(images);
        }
    }

    fn outputs_changed(&mut self, outputs: &[SurfaceOutput]) {
        self.outputs = outputs.to_vec();
        self.follow_place();
    }
}

impl Published for Layer {
    /// The studio's resource is its service's ([`crate::captures::service`]):
    /// the layer draws it and carries out what the service queues, and
    /// publishes no actions of its own.
    fn resources(&mut self) -> Vec<ResourceSpec> {
        Vec::new()
    }

    fn revision(&self) -> Option<u64> {
        match self.markup.as_ref() {
            Some(markup) => Published::revision(markup),
            None => Published::revision(&self.part),
        }
    }

    fn invoke(
        &mut self,
        address: &ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        Err(ApiError::Unknown(address.clone()))
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        if self.marking() {
            return self
                .markup
                .as_mut()
                .map(Published::accessible_labels)
                .unwrap_or_default();
        }
        if !self.drawn() {
            return Vec::new();
        }
        Published::accessible_labels(&mut self.part)
    }

    fn offered(&self) -> bool {
        // The studio's actions stay offered with the bar down: the key that
        // takes a screenshot works with nothing of the studio on screen.
        true
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        if self.marking() {
            return self.markup.as_mut().and_then(Published::a11y_tree);
        }
        self.drawn()
            .then(|| Published::a11y_tree(&mut self.part))
            .flatten()
    }

    fn a11y_name(&self) -> Option<String> {
        Some(crate::i18n::t("session-resource-captures"))
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        if self.marking() {
            return self
                .markup
                .as_mut()
                .is_some_and(|markup| Published::a11y_action(markup, target, action));
        }
        self.drawn() && Published::a11y_action(&mut self.part, target, action)
    }

    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        if self.marking() {
            return self
                .markup
                .as_mut()
                .map(Published::controls)
                .unwrap_or_default();
        }
        if !self.drawn() {
            return Vec::new();
        }
        Published::controls(&mut self.part)
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.press_action(
            name,
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
    }

    fn press_action(
        &mut self,
        name: &str,
        action: ui::window_targets::TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        if let Some(markup) = self.markup.as_mut() {
            let pressed = Published::press_action(markup, name, action, by);
            self.take_markup_effects();
            return pressed;
        }
        if !self.drawn() {
            return Err(format!("no control named {name}"));
        }
        Published::press_action(&mut self.part, name, action, by)
    }

    fn wants_keyboard(&self) -> bool {
        ShellSurface::wants_keyboard(self)
    }
}

/// The studio's layer as the session keeps it, registered for the theme the
/// person chooses.
pub(crate) fn layer(
    state: Studio,
    scale: f64,
    person: &str,
    waker: std::task::Waker,
) -> Rc<RefCell<Layer>> {
    let layer = Rc::new(RefCell::new(Layer::new(state, scale, person, waker)));
    MOUNTED.with_borrow_mut(|mounted| mounted.push(Rc::downgrade(&layer)));
    layer
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer whose presentation stands, over one 1280×800 display.
    fn layer() -> Layer {
        let waker = std::task::Waker::noop().clone();
        let mut layer = Layer::new(Studio::default(), 1.0, "person", waker);
        layer.outputs_changed(&[SurfaceOutput {
            rect: (0, 0, 1280, 800),
            scale: 1.0,
        }]);
        layer
    }

    /// The layer draws nothing while the studio is down: no frame is owed and
    /// no layer stands. The bar put up owes the frame that shows it.
    #[test]
    fn the_layer_draws_only_when_the_studio_shows_or_something_changed() {
        let mut layer = layer();
        assert!(
            !layer.drawn(),
            "nothing of the studio is up until the session puts it up"
        );
        let _ = layer.prepare_frame();
        assert!(
            !layer.prepare_frame(),
            "an idle closed studio draws no frame"
        );
        assert!(
            layer.layers().is_empty(),
            "nothing is drawn while it is down"
        );
        layer.state.presentation().open(false);
        assert!(layer.drawn(), "the bar is up once the session put it up");
        assert!(
            layer.prepare_frame(),
            "the frame that shows the bar it was put up for"
        );
    }

    /// A view that names an area the studio could not read names nothing: the
    /// session takes no picture of where it did not draw.
    #[test]
    fn a_region_a_view_names_is_read_as_the_display_pixels_it_gave() {
        assert_eq!(
            regions_of(&["40,30,200,120".to_owned()]),
            [Rect::new(40.0, 30.0, 240.0, 150.0)]
        );
        assert!(regions_of(&["nonsense".to_owned()]).is_empty());
        assert!(regions_of(&["40,30,0,120".to_owned()]).is_empty());
    }
}
