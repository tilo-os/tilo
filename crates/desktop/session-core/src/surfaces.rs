//! What a surface publishes, and the one API the session reaches
//! every surface through.
//!
//! Each surface (the shell, the chrome, quick settings, the banners, …) is
//! an ordinary widget tree or app with its own published resources and
//! actions. [`Surfaces`] gathers them: a caller of the action protocol (a
//! person's key, the palette, an agent, a test) names an action by address
//! and the API resolves it to the surface publishing it. Nothing calls a
//! surface directly.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tilo_ui_base::host_operation::ResourceOperationStart;
use ui::device_local_api::SharedApi;
use ui::tilo_actions::{ActionAddress, Actor, ApiError, ResourceSpec};

/// Who pressed a control by name or by what it does: what decides whether the press is the
/// person's own, whose calls run as them, or a caller's, whose calls are the app's own and ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressBy {
    /// The person at this seat, through input the session took from them: a key of the shell's
    /// own shortcuts.
    Person,
    /// A program driving the session (the control protocol, a test): it is not the person, so
    /// its press proves no call of theirs.
    Caller,
}

/// A picture of a window, as a surface answers with one: the address it is
/// kept at, and how large it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    /// Where the picture is kept: a `tilo.content:<hash>` address any caller
    /// of the action protocol reads it by.
    pub content: String,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
}

/// The session's way of picturing a window it does not run, handed to the
/// surface publishing that window's `look` when it is invoked: the picture
/// is made where the compositor is, never by the surface that names the
/// window. Absent ([`Look::none`]) where no compositor stands, which is
/// every caller that is not the session's own loop.
pub struct Look<'a> {
    picture: Option<Picture<'a>>,
}

/// How a surface pictures the window `u64` into content kept in `&str`.
type Picture<'a> = Box<dyn FnMut(u64, &str) -> Result<Shot, String> + 'a>;

impl<'a> Look<'a> {
    /// No picture can be made here.
    #[must_use]
    pub const fn none() -> Self {
        Self { picture: None }
    }

    /// Pictures are made by `picture`: the compositor's own.
    pub fn over(picture: impl FnMut(u64, &str) -> Result<Shot, String> + 'a) -> Self {
        Self {
            picture: Some(Box::new(picture)),
        }
    }

    /// The window the compositor knows as `window`, kept as content of
    /// `workspace`.
    ///
    /// # Errors
    /// No picture can be made here, the window is not on the layout (any more),
    /// or it could not be drawn or kept.
    pub fn window(&mut self, window: u64, workspace: &str) -> Result<Shot, String> {
        match &mut self.picture {
            Some(picture) => picture(window, workspace),
            None => Err("no compositor stands here to picture a window".into()),
        }
    }
}

/// A surface's published side.
pub trait Published {
    /// What it publishes now: its resources, with their actions.
    fn resources(&mut self) -> Vec<ResourceSpec>;

    /// Whether it is this surface that answers `address`, even when none of what it publishes
    /// now carries it: a window the desktop no longer holds is still the shell's to refuse, by
    /// name, rather than an address no surface knows.
    fn claims(&self, _address: &ActionAddress) -> bool {
        false
    }

    /// What the actions on the row `row` are like now, when they differ from
    /// their declaration: a window only a foreign reader may look at, an app
    /// of an unresponsive window that may be force quit. Read for every
    /// published child, so the palette, agents and scripts follow the row it
    /// is about; the row's own actions that are not named stay as they are.
    fn row_status(&self, _row: &str) -> Vec<tilo_actions::RowStatus> {
        Vec::new()
    }

    /// Run its published action `address` with `arguments`; `look` pictures a
    /// window this session does not run, for the surface publishing one.
    ///
    /// # Errors
    /// The surface's refusal: no such action, bad arguments, not allowed.
    fn invoke(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError>;

    /// Run its published action `address` as `actor` (an agent, a script):
    /// who the change it makes is attributed to. The person's own input is
    /// [`Self::invoke`], and is theirs.
    ///
    /// # Errors
    /// The surface's refusal: no such action, bad arguments, not allowed.
    fn invoke_as(
        &mut self,
        _actor: &tilo_actions::Actor,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        self.invoke(address, arguments, look)
    }

    /// The labels of its accessibility tree, in reading order.
    fn accessible_labels(&mut self) -> Vec<String>;

    /// The controls it shows by name, each with where it stands, logical
    /// `(x, y, w, h)` of the desktop, and what it does when it runs an app
    /// action: what a test or a tool looks up, by name or by identity.
    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        Vec::new()
    }

    /// Press the control `name` it shows: the same route a person's click or
    /// an assistive technology's activation takes, never a point aimed at.
    ///
    /// # Errors
    /// It shows no control by that name, or the control refused.
    fn press(&mut self, name: &str) -> Result<(), String> {
        Err(format!("no control named {name}"))
    }

    /// Act on the control that does `identity` (`so.tilo.notes.Notebook`
    /// and `new_note`): the one `controls` lists, wherever the window's
    /// composition draws it and whatever the person's language calls it.
    ///
    /// # Errors
    /// It shows no control doing that, it answers nothing of `action`, or the
    /// control refused.
    fn press_identity(
        &mut self,
        identity: &str,
        action: ui::window_targets::TargetAction,
        by: PressBy,
    ) -> Result<(), String> {
        let name = self
            .controls()
            .into_iter()
            .find(|control| control.identity.as_deref() == Some(identity))
            .map(|control| control.name)
            .ok_or_else(|| format!("no control does {identity}"))?;
        self.press_action(&name, action, by)
    }

    /// Act on the control `name` it shows as `action` says: the activation
    /// [`Self::press`] performs, or the context menu a person opens on it.
    ///
    /// # Errors
    /// It shows no control by that name, it answers nothing of `action`, or
    /// the control refused.
    fn press_action(
        &mut self,
        name: &str,
        action: ui::window_targets::TargetAction,
        _by: PressBy,
    ) -> Result<(), String> {
        if action == ui::window_targets::TargetAction::Activate {
            return self.press(name);
        }
        Err(format!("no control named {name} answers {action:?}"))
    }

    /// Press the control `name` that stands inside `area` — logical `(x, y, w, h)` of the
    /// desktop — as assistive technology presses it, for a name more than one control goes by
    /// (each window's menu). The same route [`Self::press`] takes, to the one that stands there.
    ///
    /// # Errors
    /// It shows no control of that name inside `area`, or the control refused.
    fn press_inside(&mut self, name: &str, _area: (f64, f64, f64, f64)) -> Result<(), String> {
        Err(format!("no control named {name} stands there"))
    }

    /// What an assistive technology reads of it now: its semantic tree, the
    /// same one the toolkit exports for an app's window. `None` while it
    /// shows nothing (down, gone, or a surface with no tree of its own).
    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        None
    }

    /// The name an assistive technology knows its window by.
    fn a11y_name(&self) -> Option<String> {
        None
    }

    /// Perform the accessibility action `action` on `target`, as a client
    /// asked for it: exactly the path of a key or a press on the node.
    /// Whether the node was there to act on.
    fn a11y_action(
        &mut self,
        _target: ui::accesskit::NodeId,
        _action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        false
    }

    /// Whether it takes the keyboard now, as the compositor asks it before
    /// handing a key to a client: an assistive technology needs the same
    /// answer to know which of the session's windows is the focused one.
    fn wants_keyboard(&self) -> bool {
        false
    }

    /// Where what it publishes stands: equal revisions publish the same, so the API reads it
    /// again only once this moved ([`Surfaces::revision`]). It may move without a change of what it
    /// publishes (a frame drawn), never the other way round. `None` when it cannot tell, and is
    /// read again every time.
    fn revision(&self) -> Option<u64> {
        None
    }

    /// Whether it offers its actions now: a sheet only while it is up.
    fn offered(&self) -> bool {
        true
    }

    /// Whether what it shows stands in front of every other surface for a press by `name`: a
    /// window whose app has a dialog open, which is what the person works in while it is. The
    /// press reaches the control the dialog answers with before one of the chrome behind it that
    /// goes by the same words.
    fn stands_in_front_of(&self, _name: &str) -> bool {
        false
    }

    /// Whether it answers a press by `name` itself, though it does not list the control yet: a
    /// window whose app describes its own content holds the press until the frame that draws
    /// the control, so the words are the window's before the chrome behind it — whose Close may
    /// go by the same ones — answers them.
    fn answers_by_holding(&self, _name: &str) -> bool {
        false
    }

    /// Whether, while offered, it withholds every other surface: setup
    /// over the whole desktop until the person finished it.
    fn exclusive(&self) -> bool {
        false
    }

    /// Whether a locked session still offers it: only the lock screen's own
    /// API is, and every other surface is withheld while the session is
    /// locked.
    fn serves_while_locked(&self) -> bool {
        false
    }

    /// What it publishes while the session is locked. Nothing, but for the
    /// API publishing the session's services: the lock's own resource.
    fn locked_resources(&mut self) -> Vec<ResourceSpec> {
        Vec::new()
    }
}

/// Run `address` through `api` (the surface app's own API on this
/// device, which every caller shares), `serve` it at once, and take the
/// answer.
///
/// # Errors
/// The app's refusal, or none came: nothing there publishes `address`.
pub fn through_api(
    api: &SharedApi,
    address: &ActionAddress,
    arguments: &serde_json::Map<String, serde_json::Value>,
    serve: impl FnOnce(),
) -> Result<ResourceOperationStart, ApiError> {
    through_api_as(api, None, address, arguments, serve)
}

/// [`through_api`] as `actor` (an agent or a script), whose invocation the surface's admission
/// decides; `None` asks as the person at this device.
///
/// # Errors
/// The app's refusal, or none came: nothing there publishes `address`.
pub fn through_api_as(
    api: &SharedApi,
    actor: Option<&Actor>,
    address: &ActionAddress,
    arguments: &serde_json::Map<String, serde_json::Value>,
    serve: impl FnOnce(),
) -> Result<ResourceOperationStart, ApiError> {
    let answer = api.invoke_as(actor.cloned(), address.clone(), arguments.clone());
    serve();
    let answered = answer.borrow_mut().take();
    answered.unwrap_or_else(|| Err(ApiError::Unknown(address.clone())))
}

/// A surface the session keeps beside the compositor's hold of it.
pub type Shared = Rc<RefCell<dyn Published>>;

/// Every surface's published side, the session's own way into their actions.
#[derive(Default, Clone)]
pub struct Surfaces {
    held: Vec<Shared>,
    /// Whether the session is locked: only its lock screen is offered then.
    locked: Rc<Cell<bool>>,
    /// What each surface published when it was last read, by its place.
    read: Rc<RefCell<std::collections::HashMap<usize, Read>>>,
}

/// What the API last read of one surface.
struct Read {
    /// The surface's own revision, the language and whether the session was locked when it was
    /// read: the same again, and the surface publishes what it did. `None` for a surface that
    /// cannot tell.
    at: Option<(u64, u64, bool)>,
    /// What it published then.
    resources: Vec<ResourceSpec>,
    /// Moves only when what it publishes did.
    revision: u64,
}

impl Surfaces {
    /// Reach `surface` through the API from now on.
    pub fn add(&mut self, surface: Shared) {
        self.held.push(surface);
    }

    /// Offer the lock screen's API alone while the session is locked, and
    /// every other again once it is unlocked.
    pub fn locked(&self, locked: bool) {
        self.locked.set(locked);
    }

    /// The surfaces offering their actions now, with their place: only
    /// the exclusive ones while one is up, and only the lock screen's while
    /// the session is locked.
    fn offered(&self) -> Vec<(usize, &Shared)> {
        let offered: Vec<(usize, &Shared)> = self
            .held
            .iter()
            .enumerate()
            .filter(|(_, surface)| surface.borrow().offered())
            .filter(|(_, surface)| !self.locked.get() || surface.borrow().serves_while_locked())
            .collect();
        if offered
            .iter()
            .any(|(_, surface)| surface.borrow().exclusive())
        {
            offered
                .into_iter()
                .filter(|(_, surface)| surface.borrow().exclusive())
                .collect()
        } else {
            offered
        }
    }

    /// Read again what `surface` at `place` publishes, unless its own revision says it publishes
    /// what it did when it was last read; what it publishes moves the revision kept for it only
    /// when it differs from what was kept. A surface draws far more often than its offer moves,
    /// so its readers read it again only for a change of what it offers.
    fn read(&self, place: usize, surface: &Shared, locale: u64) {
        let locked = self.locked.get();
        let at = surface
            .borrow()
            .revision()
            .map(|revision| (revision, locale, locked));
        if at.is_some() && self.kept(place, |kept| kept.at) == Some(at) {
            return;
        }
        let mut resources = if locked {
            surface.borrow_mut().locked_resources()
        } else {
            surface.borrow_mut().resources()
        };
        {
            let surface = surface.borrow();
            ui::tilo_actions::apply_row_statuses(&mut resources, |row| surface.row_status(row));
        }
        let mut read = self.read.borrow_mut();
        let revision = match read.get(&place) {
            Some(kept) if ui::tilo_actions::api::publishes_same(&kept.resources, &resources) => {
                kept.revision
            }
            kept => kept.map_or(0, |kept| kept.revision.wrapping_add(1)),
        };
        // What was read is what is handed on, bound as the surface bound it now.
        read.insert(
            place,
            Read {
                at,
                resources,
                revision,
            },
        );
    }

    /// `look` at what the API last read of the surface at `place`.
    fn kept<R>(&self, place: usize, look: impl FnOnce(&Read) -> R) -> Option<R> {
        self.read.borrow().get(&place).map(look)
    }

    /// Where everything offered now stands, surface by surface: equal revisions offer the same.
    /// A surface's revision moves only once what it publishes did, whether it drew, ran an action
    /// or changed language in between.
    #[must_use]
    pub fn revision(&self) -> Vec<(usize, u64)> {
        let locale = tilo_ui_base::i18n::I18nManager::revision();
        self.offered()
            .into_iter()
            .map(|(place, surface)| {
                self.read(place, surface, locale);
                (
                    place,
                    self.kept(place, |kept| kept.revision).unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Everything the surfaces offer now, in the order they were
    /// added: what a locked session's lock screen publishes, while it is
    /// locked.
    #[must_use]
    pub fn resources(&self) -> Vec<ResourceSpec> {
        let locale = tilo_ui_base::i18n::I18nManager::revision();
        self.offered()
            .into_iter()
            .flat_map(|(place, surface)| {
                self.read(place, surface, locale);
                self.kept(place, |kept| kept.resources.clone())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Invoke the published action `address`, on the surface publishing
    /// it; `look` pictures a window this session does not run.
    ///
    /// # Errors
    /// No surface publishes it, or the surface refused.
    pub fn invoke(
        &self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        self.publishing(address)?
            .borrow_mut()
            .invoke(address, arguments, look)
    }

    /// Invoke the published action `address` as `actor` (an agent, a
    /// script), which the surface attributes its change to; `look` pictures
    /// a window this session does not run.
    ///
    /// # Errors
    /// No surface publishes it, or the surface refused.
    pub fn invoke_as(
        &self,
        actor: &tilo_actions::Actor,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        self.publishing(address)?
            .borrow_mut()
            .invoke_as(actor, address, arguments, look)
    }

    /// The surface offering `address` now.
    fn publishing(&self, address: &ActionAddress) -> Result<Shared, ApiError> {
        let locale = tilo_ui_base::i18n::I18nManager::revision();
        self.offered()
            .into_iter()
            .find(|(place, surface)| {
                self.read(*place, surface, locale);
                self.kept(*place, |kept| {
                    ui::tilo_actions::api::resolve(&kept.resources, address).is_some()
                })
                .unwrap_or_default()
                    || surface.borrow().claims(address)
            })
            .map(|(_, surface)| Rc::clone(surface))
            .ok_or_else(|| ApiError::Unknown(address.clone()))
    }

    /// The labels of every surface's accessibility tree.
    #[must_use]
    pub fn accessible_labels(&self) -> Vec<String> {
        self.offered()
            .into_iter()
            .flat_map(|(_, surface)| surface.borrow_mut().accessible_labels())
            .collect()
    }

    /// Every control the offered surfaces show by name, frontmost surface first — the sheet over
    /// the bar, the bar over the shell — each where it stands: what a test or a tool lists and then
    /// presses. Two controls that go by one name, as each window's sidebar toggle does, are both
    /// listed, so the one a person sees is found where they see it; a press by name reaches the
    /// frontmost surface's ([`Self::press_action`]).
    #[must_use]
    pub fn controls(&self) -> Vec<ui::window_targets::WindowControl> {
        self.offered()
            .into_iter()
            .rev()
            .flat_map(|(_, surface)| surface.borrow_mut().controls())
            .collect()
    }

    /// Act on the control `name` on the surface showing it as `action` says,
    /// as an assistive technology does: the frontmost surface that answers
    /// the press, which is what [`Self::controls`] lists.
    ///
    /// A surface that lists the name without answering the action — a line
    /// of words a window only says, beside the row a person presses — is
    /// passed over for the one behind it that does answer, so one name said
    /// twice never hides the control a press reaches.
    ///
    /// # Errors
    /// No offered surface shows a control by that name that answers the
    /// action: the last refusal, when one listed it and refused, else that
    /// none does.
    pub fn press_action(
        &self,
        name: &str,
        action: ui::window_targets::TargetAction,
        by: PressBy,
    ) -> Result<(), String> {
        // The refusal of the last surface that listed it and answered nothing: a surface that
        // never listed the name says nothing of what a press on it would have reached.
        let mut refusal = None;
        let offered = self.offered();
        // A window whose app describes its own content answers a press by name before the chrome
        // behind it: the app holds the press until the frame that draws the control, so the words
        // reach what the window shows even when it shows it a frame later.
        for (_, surface) in offered.iter().rev() {
            let mut surface = surface.borrow_mut();
            if !surface.answers_by_holding(name) {
                continue;
            }
            match surface.press_action(name, action, by) {
                Ok(()) => return Ok(()),
                Err(error) => refusal = Some(error),
            }
        }
        // A dialog stands in front of everything behind its window: the control it answers with
        // goes before a control of the chrome that goes by the same words — a window's Close and
        // a help sheet's.
        for (_, surface) in offered.iter().rev() {
            let mut surface = surface.borrow_mut();
            if !surface.stands_in_front_of(name)
                || !surface
                    .controls()
                    .iter()
                    .any(|control| control.name == name)
            {
                continue;
            }
            match surface.press_action(name, action, by) {
                Ok(()) => return Ok(()),
                Err(error) => refusal = Some(error),
            }
        }
        for (_, surface) in offered.into_iter().rev() {
            let mut surface = surface.borrow_mut();
            if !surface
                .controls()
                .iter()
                .any(|control| control.name == name)
            {
                continue;
            }
            match surface.press_action(name, action, by) {
                Ok(()) => return Ok(()),
                Err(error) => refusal = Some(error),
            }
        }
        Err(refusal.unwrap_or_else(|| format!("no control named {name}")))
    }

    /// Press the control `name` that stands inside `area` — logical `(x, y, w, h)` of the
    /// desktop — as assistive technology presses it: the frontmost surface showing one of that
    /// name there, and on it the control that stands there. What a name more than one control
    /// goes by is told apart by where each stands.
    ///
    /// # Errors
    /// No offered surface shows it there, or the control refused.
    pub fn press_inside(&self, name: &str, area: (f64, f64, f64, f64)) -> Result<(), String> {
        let inside = |(x, y, w, h): (f64, f64, f64, f64)| {
            let (across, down) = (x + w / 2.0, y + h / 2.0);
            across >= area.0
                && across <= area.0 + area.2
                && down >= area.1
                && down <= area.1 + area.3
        };
        for (_, surface) in self.offered().into_iter().rev() {
            let mut surface = surface.borrow_mut();
            let stands = surface
                .controls()
                .iter()
                .any(|control| control.name == name && control.shown.is_some_and(inside));
            if stands {
                return surface.press_inside(name, area);
            }
        }
        Err(format!("no control named {name} stands there"))
    }

    /// Act on the control that does `identity` on the surface showing it, as
    /// [`Self::press_action`] acts on one by name: the first one, which is
    /// what [`Self::controls`] lists.
    ///
    /// # Errors
    /// No offered surface shows it, or the surface refused.
    pub fn press_identity(
        &self,
        identity: &str,
        action: ui::window_targets::TargetAction,
        by: PressBy,
    ) -> Result<(), String> {
        for (_, surface) in self.offered().into_iter().rev() {
            let mut surface = surface.borrow_mut();
            let shows = surface
                .controls()
                .iter()
                .any(|control| control.identity.as_deref() == Some(identity));
            if shows {
                return surface.press_identity(identity, action, by);
            }
        }
        Err(format!("no control does {identity}"))
    }

    /// The surfaces offering now, each with its place in the API: what the
    /// accessibility exporter publishes, the last one topmost.
    #[must_use]
    pub fn offering(&self) -> Vec<(usize, Shared)> {
        self.offered()
            .into_iter()
            .map(|(place, surface)| (place, Rc::clone(surface)))
            .collect()
    }

    /// The surface at `place`, as [`Self::offering`] numbers it.
    #[must_use]
    pub fn surface(&self, place: usize) -> Option<Shared> {
        self.held.get(place).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One resource labelled `.0`, drawn `.1` times, described `.2` times.
    #[derive(Default)]
    struct Surface(String, u64, usize);

    impl Published for Surface {
        fn resources(&mut self) -> Vec<ResourceSpec> {
            self.2 = self.2.saturating_add(1);
            vec![ResourceSpec::new("surface", "test", self.0.clone())]
        }

        fn invoke(
            &mut self,
            address: &ActionAddress,
            _: &serde_json::Map<String, serde_json::Value>,
            _: &mut Look<'_>,
        ) -> Result<ResourceOperationStart, ApiError> {
            Err(ApiError::Unknown(address.clone()))
        }

        fn accessible_labels(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn revision(&self) -> Option<u64> {
            Some(self.1)
        }
    }

    /// A surface showing `shown` by name, answering a press of the names in `answers` and
    /// refusing the rest: a window says a hint beside the row a person presses, both by one name.
    struct Named {
        controls: Vec<ui::window_targets::WindowControl>,
        answers: Vec<&'static str>,
        pressed: std::cell::RefCell<Vec<String>>,
    }

    impl Named {
        fn of(shown: &[&'static str], answers: &[&'static str]) -> Self {
            Self {
                controls: shown
                    .iter()
                    .map(|name| ui::window_targets::WindowControl {
                        name: (*name).to_owned(),
                        identity: None,
                        rect: (0.0, 0.0, 10.0, 10.0),
                        shown: Some((0.0, 0.0, 10.0, 10.0)),
                        level: None,
                        selected: false,
                        pressable: true,
                    })
                    .collect(),
                answers: answers.to_vec(),
                pressed: std::cell::RefCell::default(),
            }
        }

        fn showing(shown: &[&'static str], answers: &[&'static str]) -> Rc<RefCell<Self>> {
            Rc::new(RefCell::new(Self::of(shown, answers)))
        }
    }

    impl Published for Named {
        fn resources(&mut self) -> Vec<ResourceSpec> {
            vec![ResourceSpec::new("named", "test", "Named")]
        }

        fn invoke(
            &mut self,
            address: &ActionAddress,
            _: &serde_json::Map<String, serde_json::Value>,
            _: &mut Look<'_>,
        ) -> Result<ResourceOperationStart, ApiError> {
            Err(ApiError::Unknown(address.clone()))
        }

        fn accessible_labels(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
            self.controls.clone()
        }

        fn press_action(
            &mut self,
            name: &str,
            action: ui::window_targets::TargetAction,
            _by: PressBy,
        ) -> Result<(), String> {
            if self.answers.contains(&name) {
                self.pressed.borrow_mut().push(name.to_owned());
                Ok(())
            } else {
                Err(format!("no control named {name} answers {action:?}"))
            }
        }
    }

    /// A name a line of words holds in front of the row behind it is the row's: the press
    /// passes the surface that lists it and answers nothing for the one that answers.
    #[test]
    fn a_name_a_line_of_words_holds_is_pressed_on_the_row_behind_it() {
        let row = Named::showing(&["Search YouTube"], &["Search YouTube"]);
        let words = Named::showing(&["Search YouTube"], &[]);
        let mut api = Surfaces::default();
        api.add(Rc::clone(&row) as Shared);
        // The words stand in front, as a window's hint does over the row it belongs to.
        api.add(Rc::clone(&words) as Shared);
        api.press_action(
            "Search YouTube",
            ui::window_targets::TargetAction::Activate,
            PressBy::Caller,
        )
        .expect("the row behind the words answers the press");
        assert!(
            words.borrow().pressed.borrow().is_empty(),
            "the words answer no press"
        );
        assert_eq!(
            row.borrow().pressed.borrow().as_slice(),
            ["Search YouTube".to_owned()],
            "the press reached the row"
        );
    }

    /// A name only a line of words holds is no control a press reaches, and its refusal is what
    /// the caller hears.
    #[test]
    fn a_name_only_a_line_of_words_holds_is_refused() {
        let words = Named::showing(&["Search YouTube"], &[]);
        let mut api = Surfaces::default();
        api.add(words as Shared);
        let error = api
            .press_action(
                "Search YouTube",
                ui::window_targets::TargetAction::Activate,
                PressBy::Caller,
            )
            .expect_err("no control answers a press");
        assert!(
            error.contains("no control named Search YouTube"),
            "the refusal says which name reached nothing: {error}"
        );
    }

    /// A surface whose dialog stands open: what it holds answers a press by name before the
    /// chrome behind it, though the chrome is offered in front of it.
    struct Sheet(Named);

    impl Published for Sheet {
        fn resources(&mut self) -> Vec<ResourceSpec> {
            self.0.resources()
        }

        fn invoke(
            &mut self,
            address: &ActionAddress,
            arguments: &serde_json::Map<String, serde_json::Value>,
            look: &mut Look<'_>,
        ) -> Result<ResourceOperationStart, ApiError> {
            self.0.invoke(address, arguments, look)
        }

        fn accessible_labels(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
            self.0.controls()
        }

        fn press_action(
            &mut self,
            name: &str,
            action: ui::window_targets::TargetAction,
            by: PressBy,
        ) -> Result<(), String> {
            self.0.press_action(name, action, by)
        }

        fn stands_in_front_of(&self, name: &str) -> bool {
            self.0.controls.iter().any(|control| control.name == name)
        }
    }

    /// A window whose dialog is open stands in front of the shell's chrome: a press by name
    /// reaches the dialog's close, never the chrome's that goes by the same words.
    #[test]
    fn a_dialog_stands_before_the_chrome_that_goes_by_the_same_words() {
        let dialog = Rc::new(RefCell::new(Sheet(Named::of(&["Close"], &["Close"]))));
        let chrome = Named::showing(&["Close"], &["Close"]);
        let mut api = Surfaces::default();
        api.add(Rc::clone(&dialog) as Shared);
        // The chrome is offered in front of every window, as the shell's is.
        api.add(Rc::clone(&chrome) as Shared);
        api.press_action(
            "Close",
            ui::window_targets::TargetAction::Activate,
            PressBy::Caller,
        )
        .expect("the dialog answers the press");
        assert_eq!(
            dialog.borrow().0.pressed.borrow().as_slice(),
            ["Close".to_owned()],
            "the press reached the dialog"
        );
        assert!(
            chrome.borrow().pressed.borrow().is_empty(),
            "the chrome behind it is not pressed"
        );
    }

    /// A surface whose app describes its own content answers a press by name by holding it, even
    /// before it lists the control: the app holds it until the frame that draws it.
    struct Holding(Named);

    impl Published for Holding {
        fn resources(&mut self) -> Vec<ResourceSpec> {
            self.0.resources()
        }

        fn invoke(
            &mut self,
            address: &ActionAddress,
            arguments: &serde_json::Map<String, serde_json::Value>,
            look: &mut Look<'_>,
        ) -> Result<ResourceOperationStart, ApiError> {
            self.0.invoke(address, arguments, look)
        }

        fn accessible_labels(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
            Vec::new()
        }

        fn press_action(
            &mut self,
            name: &str,
            action: ui::window_targets::TargetAction,
            by: PressBy,
        ) -> Result<(), String> {
            self.0.press_action(name, action, by)
        }

        fn answers_by_holding(&self, _name: &str) -> bool {
            true
        }
    }

    /// A window whose app describes its own content answers a press by name before the chrome
    /// behind it, though it does not list the control yet: the app holds the press until the
    /// frame that draws it.
    #[test]
    fn a_window_answers_by_holding_before_the_chrome_that_goes_by_the_same_words() {
        let window = Rc::new(RefCell::new(Holding(Named::of(&[], &["Close"]))));
        let chrome = Named::showing(&["Close"], &["Close"]);
        let mut api = Surfaces::default();
        api.add(Rc::clone(&window) as Shared);
        // The chrome is offered in front of every window, as the shell's is.
        api.add(Rc::clone(&chrome) as Shared);
        api.press_action(
            "Close",
            ui::window_targets::TargetAction::Activate,
            PressBy::Caller,
        )
        .expect("the window answers by holding the press");
        assert_eq!(
            window.borrow().0.pressed.borrow().as_slice(),
            ["Close".to_owned()],
            "the press reached the window"
        );
        assert!(
            chrome.borrow().pressed.borrow().is_empty(),
            "the chrome behind it is not pressed"
        );
    }

    #[test]
    fn a_surface_says_what_one_of_its_rows_offers_now() {
        /// A surface with a child row offering one effect.
        struct Rows;

        impl Published for Rows {
            fn resources(&mut self) -> Vec<ResourceSpec> {
                let encoded = tilo_actions::EncodedAction::encode_operation(
                    "test.effects",
                    &serde_json::json!({}),
                )
                .unwrap();
                let stop = tilo_actions::ActionSpec::typed_operation_on(
                    "stop",
                    "Stop",
                    "Stop",
                    tilo_actions::OperationKind::Effect,
                    "test.effects",
                    Vec::new(),
                    std::sync::Arc::new(move |_, _| encoded.clone()),
                );
                let mut rows = ResourceSpec::new("rows", "test.rows", "Rows");
                rows.children
                    .push(ResourceSpec::new("row:1", "test.row", "One").with_action(stop));
                vec![rows]
            }

            fn row_status(&self, row: &str) -> Vec<tilo_actions::RowStatus> {
                (row == "row:1")
                    .then(|| tilo_actions::RowStatus {
                        action: "stop".to_owned(),
                        availability: tilo_actions::Availability::Unavailable {
                            code: "busy".to_owned(),
                            reason: "this one is busy".to_owned(),
                        },
                    })
                    .into_iter()
                    .collect()
            }

            fn invoke(
                &mut self,
                address: &ActionAddress,
                _: &serde_json::Map<String, serde_json::Value>,
                _: &mut Look<'_>,
            ) -> Result<ResourceOperationStart, ApiError> {
                Err(ApiError::Unknown(address.clone()))
            }

            fn accessible_labels(&mut self) -> Vec<String> {
                Vec::new()
            }
        }

        let surface = Rc::new(RefCell::new(Rows));
        let mut api = Surfaces::default();
        api.add(surface);
        let published = api.resources();
        let row = &published[0].children[0];
        assert_eq!(row.id.as_str(), "row:1");
        assert_eq!(
            row.actions[0].contract.availability,
            tilo_actions::Availability::Unavailable {
                code: "busy".to_owned(),
                reason: "this one is busy".to_owned(),
            },
            "what the surface says of the row reaches the published catalogue"
        );
    }

    #[test]
    fn a_surface_that_drew_without_changing_its_offer_leaves_the_api_where_it_stood() {
        let surface = Rc::new(RefCell::new(Surface::default()));
        let mut api = Surfaces::default();
        api.add(surface.clone());
        let first = api.revision();
        assert_eq!(api.revision(), first);
        assert_eq!(
            surface.borrow().2,
            1,
            "a surface that did not move is not described again"
        );
        surface.borrow_mut().1 = 1;
        assert_eq!(api.revision(), first, "a frame drawn offers the same");
        surface.borrow_mut().0 = "renamed".into();
        surface.borrow_mut().1 = 2;
        assert_ne!(api.revision(), first, "a new label is a new offer");
        assert_eq!(api.resources()[0].label, "renamed");
        assert_eq!(surface.borrow().2, 3, "what was read is what is handed on");
    }
}
