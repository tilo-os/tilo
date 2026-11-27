//! The sheets the session shows over the desktop (the capture studio), each an app on a layer of
//! its own covering a display, up while its state's presentation
//! ([`tilo_capture_studio::Presentation`]) says so. The state is how the session and the services behind it talk to the sheet: what it
//! shows in, what the person chose out. Its actions are published through its API while it is up.
//! Which display each sheet covers is placed here too, from the one the person is working on.

use crate::platform::surfaces::{AppProcess, Placement};
use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_session_core::surface::{Scroll, SurfaceKey};
use tilo_session_core::surface::{ShellSurface, SurfaceLayer};

use tilo_capture_studio::SheetState;
use tilo_session_core::surfaces::Published;
use tilo_ui_base::host_operation::ResourceOperationStart;
use ui::application::{ApplicationDefinition, ComponentRunnerInputs, prepare_private_surface};
use ui::vello::kurbo::Rect;

use crate::Session;

/// A display's rectangle, in logical pixels: the display a sheet covers.
pub(crate) type Place = (i32, i32, i32, i32);

/// What a sheet is to the session besides a card that is up or down: a sheet is one of these, never
/// two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Up while its presentation says so, and serving then.
    Presented,
    /// A command surface: it answers its actions and draws while it is down too, so its key works
    /// with nothing of it shown.
    ServingWhileDown,
}

std::thread_local! {
    /// Every sheet mounted on this thread's session, to be drawn in the theme the person chooses.
    static MOUNTED: std::cell::RefCell<Vec<std::rc::Weak<std::cell::RefCell<dyn Themed>>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A sheet as the person's appearance reaches it.
trait Themed {
    fn set_theme(&mut self, theme: tilo_ui_base::Theme);
}

impl<S: SheetState> Themed for Sheet<S> {
    fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        self.host.set_theme(theme);
    }
}

/// Draw every mounted sheet in `theme`: the person changed their appearance, and a sheet comes up
/// in it as the shell around it does.
pub(crate) fn set_theme(theme: &tilo_ui_base::Theme) {
    MOUNTED.with_borrow_mut(|mounted| {
        mounted.retain(|sheet| {
            sheet.upgrade().is_some_and(|sheet| {
                sheet.borrow_mut().set_theme(theme.clone());
                true
            })
        });
    });
}

/// One sheet's app on its layer.
pub(crate) struct Sheet<S: SheetState> {
    host: AppProcess,
    state: S,
    /// The person the sheet asks, as this device knows them.
    person: tilo_actions::MemberId,
    /// The displays as the compositor last said they are.
    outputs: Vec<tilo_session_core::surface::SurfaceOutput>,
    role: Role,
}

impl<S: SheetState> Sheet<S> {
    /// Mount `definition` lent `state` , as `person` on `device` .
    pub(crate) fn mount(
        definition: &'static ApplicationDefinition,
        state: S,
        (device, person): (&str, &str),
        presentation: ComponentRunnerInputs,
        scale: f64,
    ) -> Result<Self, ui::launch::LaunchError> {
        // The card's arrival and leaving move on the person's motion setting: the shell is where it
        // is known, before any frame of the sheet reads its theme.
        state.presentation().set_motion(presentation.theme.motion());
        let lent = state.clone();
        let component =
            prepare_private_surface(definition, device, person, "desktop", 0, |context| {
                context.lend(lent);
            })?;
        let app = ui::App::from_component(component, presentation)?;
        let placement = Placement {
            origin: (0, 0),
            size: (1, 1),
            scale,
        };
        Ok(Self {
            host: AppProcess::new(app, placement).named(definition.title()),
            state,
            person: tilo_actions::MemberId::person(person),
            outputs: Vec::new(),
            role: Role::Presented,
        })
    }

    /// The sheet as a layer of the session, following the person's appearance from now on.
    pub(crate) fn layer(self) -> std::rc::Rc<std::cell::RefCell<Self>>
    where
        S: 'static,
    {
        let sheet = std::rc::Rc::new(std::cell::RefCell::new(self));
        let themed: std::rc::Rc<std::cell::RefCell<dyn Themed>> = sheet.clone();
        MOUNTED.with_borrow_mut(|mounted| mounted.push(std::rc::Rc::downgrade(&themed)));
        sheet
    }

    /// The app keeps running while the sheet is down, and its actions stay offered: what it takes
    /// is the whole point of the key that asks it.
    pub(crate) const fn always_serving(mut self) -> Self {
        self.role = Role::ServingWhileDown;
        self
    }

    pub(crate) fn state(&self) -> &S {
        &self.state
    }

    /// Up and taking input, as its presentation says. An action one of its controls ran that asks
    /// the person first is asked on the device, not on the sheet's window.
    fn open(&self) -> bool {
        self.state.presentation().is_open()
    }

    fn drawn(&self) -> bool {
        self.state.presentation().is_drawn()
    }

    /// The sheet covers the display the session placed it on, or the first one while it named none;
    /// a sheet that stands on every display at once covers all of them and is told where each one
    /// is.
    fn follow_place(&mut self) {
        let presentation = self.state.presentation();
        let every = presentation.covers_every_display();
        let named = presentation.place();
        let Some((x, y, w, h)) = covering(named, &self.outputs, every) else {
            return;
        };
        let scale = self.host.placement().scale;
        self.host.set_placement(Placement {
            origin: (x, y),
            size: (
                u32::try_from(w.max(1)).unwrap_or(1),
                u32::try_from(h.max(1)).unwrap_or(1),
            ),
            scale,
        });
        if every {
            // Its own top-left is the corner of the rectangle all of them make: a card is drawn by
            // the app on each display there.
            let displays = self
                .outputs
                .iter()
                .map(|output| output.rect)
                .filter(|(_, _, w, h)| *w > 0 && *h > 0)
                .map(|(dx, dy, dw, dh)| {
                    let (dx, dy) = (dx.saturating_sub(x), dy.saturating_sub(y));
                    Rect::new(
                        f64::from(dx),
                        f64::from(dy),
                        f64::from(dx.saturating_add(dw)),
                        f64::from(dy.saturating_add(dh)),
                    )
                })
                .collect();
            self.state.covers(displays);
        }
    }
}

/// The display among `outputs` a sheet covers, its rectangle as the compositor reports it: the one
/// the session `named` while it is still there, else the first in reading order, left to right and
/// top to bottom: a display unplugged from under a sheet takes it to the one the person's eye
/// starts at rather than leaving it on nothing. A sheet that stands on `every` display at once
/// covers the rectangle all of them make.
fn covering(
    named: Option<Place>,
    outputs: &[tilo_session_core::surface::SurfaceOutput],
    every: bool,
) -> Option<(i32, i32, i32, i32)> {
    let shown = || {
        outputs
            .iter()
            .map(|output| output.rect)
            .filter(|(_, _, w, h)| *w > 0 && *h > 0)
    };
    if every {
        let mut corners =
            shown().map(|(x, y, w, h)| (x, y, x.saturating_add(w), y.saturating_add(h)));
        let (mut left, mut top, mut right, mut bottom) = corners.next()?;
        for (x, y, x1, y1) in corners {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x1);
            bottom = bottom.max(y1);
        }
        return Some((
            left,
            top,
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        ));
    }
    named
        .filter(|place| outputs.iter().any(|output| output.rect == *place))
        .or_else(|| shown().min_by_key(|(x, y, _, _)| (*x, *y)))
}

impl<S: SheetState> Published for Sheet<S> {
    fn resources(&mut self) -> Vec<ResourceSpec> {
        self.host.resources()
    }

    fn revision(&self) -> Option<u64> {
        Published::revision(&self.host)
    }

    fn invoke(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        self.host.invoke(address, arguments, look)
    }

    /// A sheet's action asked for as `actor` (an agent or a script): the sheet's own admission
    /// decides first, so a question the sheet holds is answered by the person it asks, never by
    /// an agent whose own request raised it.
    fn invoke_as(
        &mut self,
        actor: &tilo_actions::Actor,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        self.state
            .admits(address.action.as_str(), Some(actor), &self.person)
            .map_err(|reason| ApiError::Refused {
                code: tilo_actions::NOT_THE_ASKED_PERSON.to_owned(),
                reason,
            })?;
        Published::invoke_as(&mut self.host, actor, address, arguments, look)
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        // A sheet that is down shows nothing to read, even one whose actions stay offered while it
        // is.
        if !self.drawn() {
            return Vec::new();
        }
        self.host.accessible_labels()
    }

    fn offered(&self) -> bool {
        self.role == Role::ServingWhileDown || self.open()
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        // A sheet that is down shows nothing to read, even one whose actions stay offered while it
        // is.
        if !self.drawn() {
            return None;
        }
        Published::a11y_tree(&mut self.host)
    }

    fn a11y_name(&self) -> Option<String> {
        Published::a11y_name(&self.host)
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        self.drawn() && Published::a11y_action(&mut self.host, target, action)
    }

    /// The controls the sheet's card shows by name, where they stand on the desktop: a sheet that
    /// is down shows nothing to read or to press.
    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        if !self.drawn() {
            return Vec::new();
        }
        Published::controls(&mut self.host)
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.press_action(name, ui::window_targets::TargetAction::Activate)
    }

    fn press_action(
        &mut self,
        name: &str,
        action: ui::window_targets::TargetAction,
    ) -> Result<(), String> {
        if !self.drawn() {
            return Err(format!("no control named {name}"));
        }
        Published::press_action(&mut self.host, name, action)
    }

    fn wants_keyboard(&self) -> bool {
        ShellSurface::wants_keyboard(self)
    }
}

impl<S: SheetState> ShellSurface for Sheet<S> {
    /// What the person typed into a secret field of the sheet's card: a capture draws such a sheet
    /// as the placeholder, the display keeps showing it.
    fn withholds_captures(&self) -> bool {
        self.host.withholds_captures()
    }

    fn layers(&self) -> Vec<SurfaceLayer> {
        if !self.drawn() {
            return Vec::new();
        }
        self.host.layers()
    }

    fn accepts_pointer(&self, x: f64, y: f64) -> bool {
        // A sheet is modal: a press beside its card is still the sheet's,
        // which takes it as one outside. One on its way out absorbs presses
        // too: a press made while it leaves is not the window's behind it.
        self.drawn() && {
            let placement = self.host.placement();
            let (ox, oy) = placement.origin;
            let (w, h) = placement.size;
            x >= f64::from(ox)
                && y >= f64::from(oy)
                && x < f64::from(ox) + f64::from(w)
                && y < f64::from(oy) + f64::from(h)
        }
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        self.host.pointer_motion(x, y);
    }

    fn pointer_leave(&mut self) {
        self.host.pointer_leave();
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        self.host.pointer_button(button, pressed);
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        self.host.pointer_axis(scroll);
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        self.host.pointer_modifiers(held);
    }

    fn wants_keyboard(&self) -> bool {
        // A sheet takes the keys while it is drawn, whatever window has the focus behind it: a
        // presented modal claims input by construction.
        self.drawn()
    }

    fn key(&mut self, key: &SurfaceKey) {
        // A press that began before the sheet was shown is not the person's answer to it: they
        // were already typing when it came up, and the loop routed that press after it. A press
        // that starts with the sheet in sight still acts.
        let already_pressing = key.pressed
            && self
                .state
                .presentation()
                .opened_at()
                .is_some_and(|shown| key.at < shown);
        if !already_pressing {
            self.host.key(key);
        }
    }

    fn prepare_frame(&mut self) -> bool {
        self.follow_place();
        // A sheet on its way out draws its card leaving until nothing of it is left; only then does
        // the presentation say so, and the sheet stands drawn taking no input no longer. A sheet
        // that draws its own leave (the power menu) presents no modal and keeps its way out.
        let presentation = self.state.presentation();
        if presentation.phase() == tilo_capture_studio::Phase::Leaving
            && !self.host.app_mut().presents_modal()
        {
            presentation.gone();
        }
        // A command surface answers the actions it is offered even with nothing of it drawn.
        (self.drawn() || self.role == Role::ServingWhileDown) && self.host.prepare_frame()
    }

    /// A sheet nobody can see asks for no frames.
    fn next_deadline(&self) -> Option<std::time::Instant> {
        self.drawn().then(|| self.host.next_deadline()).flatten()
    }

    fn set_frame_interval(&mut self, interval: std::time::Duration) {
        self.host.set_frame_interval(interval);
    }

    fn cursor(&self) -> tilo_session_core::surface::CursorIcon {
        self.host.cursor()
    }

    fn backdrops(&self) -> Vec<tilo_session_core::surface::BackdropRequest> {
        self.host.backdrops()
    }

    fn set_backdrops(&mut self, images: Vec<Option<tilo_session_core::surface::BackdropImage>>) {
        self.host.set_backdrops(images);
    }

    fn outputs_changed(&mut self, outputs: &[tilo_session_core::surface::SurfaceOutput]) {
        self.outputs = outputs.to_vec();
        self.follow_place();
    }
}

impl Session {
    /// Tell every sheet which display it covers: the one the person is working on, so a question
    /// appears in front of what it is about and the power menu where they are looking. `None`
    /// while the shell knows no such display (it spans one) leaves a sheet on the first display.
    pub(crate) fn place_sheets(&self) {
        let place = self.working_output().and_then(|output| output.rect);
        for presentation in self.sheet_presentations() {
            presentation.place_at(place);
        }
    }

    /// Every mounted sheet's presentation, in the order it draws.
    fn sheet_presentations(&self) -> impl Iterator<Item = &tilo_capture_studio::Presentation> {
        self.capture_studio
            .as_ref()
            .map(crate::capture_studio::CaptureStudio::presentation)
            .into_iter()
    }

    /// Ask the person whether to uninstall `app` , by its entry's id in the downloaded programs'
    /// registry or by the name they know it by.
    pub fn ask_uninstall(&self, app: &str) {
        self.shared.ask_uninstall(app);
    }

    /// Workspace settings' state: what it shows, kept current by whoever knows the workspace.
    #[must_use]
    pub fn workspace_settings(&self) -> Option<&crate::workspace_settings::WorkspaceSettingsState> {
        self.shared.workspace_settings.as_ref()
    }

    /// The invite sheet's state: the link into the workspace in front, kept current while it is up.
    #[must_use]
    pub fn invite_sheet(&self) -> Option<&crate::invite::Sheet> {
        self.shared.invite.as_deref()
    }

    /// The workspace directory's state: the workspaces this computer may join or open, shown when
    /// the person asks for them.
    #[must_use]
    pub fn workspace_directory(&self) -> Option<&crate::directory::Sheet> {
        self.shared.directory.as_deref()
    }

    /// The keys a held Super reaches, as the chrome draws them over the shell.
    #[must_use]
    pub fn super_peek(&self) -> &tilo_session_core::desktop::super_peek::SuperPeek {
        &self.shared.super_peek
    }
}

#[cfg(test)]
mod tests {
    use super::{Place, covering};

    const RIGHT: Place = (1000, 0, 1000, 700);
    const LEFT_SHOWN: tilo_session_core::surface::SurfaceOutput =
        tilo_session_core::surface::SurfaceOutput {
            rect: (0, 0, 1000, 700),
            scale: 1.0,
        };
    const RIGHT_SHOWN: tilo_session_core::surface::SurfaceOutput =
        tilo_session_core::surface::SurfaceOutput {
            rect: (1000, 0, 1000, 700),
            scale: 1.0,
        };
    const LEFT: (i32, i32, i32, i32) = (0, 0, 1000, 700);
    const RIGHT_RECT: (i32, i32, i32, i32) = (1000, 0, 1000, 700);

    tilo_test_env::scenario! {
        fn a_sheet_covers_the_display_it_was_given_or_the_first_in_reading_order;

        phase a_sheet_covers_the_display_it_was_given;
        {
            assert_eq!(
                covering(Some(RIGHT), &[LEFT_SHOWN, RIGHT_SHOWN], false),
                Some(RIGHT_RECT)
            );
        }

        phase a_sheet_covers_the_first_display_when_the_one_it_was_given_is_gone;
        {
            // The focused display was unplugged, and the compositor lists the
            // one still there second: the sheet goes to the one on the left,
            // where the person's eye starts, not to whichever came first.
            let unplugged: Place = (2000, 0, 1000, 700);
            assert_eq!(
                covering(Some(unplugged), &[RIGHT_SHOWN, LEFT_SHOWN], false),
                Some(LEFT)
            );
        }

        phase a_sheet_covers_the_first_display_in_reading_order_when_none_was_given;
        {
            assert_eq!(
                covering(None, &[RIGHT_SHOWN, LEFT_SHOWN], false),
                Some(LEFT)
            );
            assert_eq!(covering(None, &[], false), None);
        }

        phase a_sheet_on_every_display_covers_all_of_them;
        {
            assert_eq!(
                covering(None, &[RIGHT_SHOWN, LEFT_SHOWN], true),
                Some((0, 0, 2000, 700))
            );
            // One display above the other, and one that shows nothing at all.
            let above = tilo_session_core::surface::SurfaceOutput {
                rect: (0, -800, 1000, 800),
                scale: 2.0,
            };
            let blank = tilo_session_core::surface::SurfaceOutput {
                rect: (0, 0, 0, 0),
                scale: 1.0,
            };
            assert_eq!(
                covering(None, &[LEFT_SHOWN, above, blank], true),
                Some((0, -800, 1000, 1500))
            );
            assert_eq!(covering(None, &[], true), None);
        }
    }
}
