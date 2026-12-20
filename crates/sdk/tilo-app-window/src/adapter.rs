//! The one window adapter: a view's node of a described component (`ui.ListRow`) as the toolkit's
//! widget. The adapter knows no widget. It reads each node through the component's description:
//! - a **prop** is the node's prop of that name, converted to the description's type (a date reads
//!   the person's way, a member by what the workspace calls them);
//! - an **event** the view gave the node is an intent queued for the window, which fires the action
//!   reference the view attached through the action API, or applies its view-state update; a component
//!   that presents a resource opens it when activated, unless the view says otherwise;
//! - a **binding** goes through the model-binding path: the reconciler keeps the value in step with
//!   what it is bound to, and each edit is reported for the runtime to merge (text is spliced,
//!   never written over);
//! - a **part**'s content is the node's children: a named part's are those of its `part` child, the
//!   default part's are the node's own. A part that accepts a component reads that component's
//!   props; one that accepts views holds each child built, in a [`Pane`] the reconciler reaches
//!   again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::{ResourceRef, UiNode, Value};
use tilo_ui_base::widget::Element;
use tilo_ui_base::{
    component::Accepts, component::Bound, component::BoundValue, component::Catalogue,
    component::Description, component::Event, component::Fired, component::Intent,
    component::Merge, component::Source, component::Type, component::Value as Prop,
};

use crate::reconcile::{Reconciler, UiEvent, presence_path};

/// What a node of a described component is called: `ui.` and the component's name.
pub const KIND_PREFIX: &str = "ui.";

/// What a control the view answers itself says it does, before its node's key
/// ([`Published::identity_of`]): the identity ends at the key, as an action-bound control's ends at
/// its action.
pub const VIEW_CONTROL: &str = tilo_ui_base::a11y::VIEW_CONTROL;

pub const PART: &str = "part";

/// The described widgets a window builds by name: the toolkit's, and those of each crate of widgets
/// above it.
#[must_use]
pub fn components() -> &'static tilo_ui_base::component::Registry {
    static COMPONENTS: OnceLock<tilo_ui_base::component::Registry> = OnceLock::new();
    COMPONENTS.get_or_init(|| {
        tilo_ui_base::component::Registry::of(&[
            &ui::component_catalogue::TOOLKIT,
            &tilo_ui_controls::COMPONENTS,
            &tilo_ui_chrome::COMPONENTS,
            &tilo_ui_model::COMPONENTS,
            &tilo_rich_edit::COMPONENTS,
            &tilo_ui_charts::COMPONENTS,
            &tilo_ui_conversation::COMPONENTS,
            &tilo_ui_keypad::COMPONENTS,
            &tilo_ui_timeline::COMPONENTS,
            &tilo_ui_video::COMPONENTS,
            &tilo_ui_secret::COMPONENTS,
            &tilo_ui_search::COMPONENTS,
            &tilo_ui_file_picker::COMPONENTS,
            &tilo_ui_nav::COMPONENTS,
            &tilo_ui_map::COMPONENTS,
            &tilo_ui_drawing::COMPONENTS,
            &tilo_ui_media_widgets::COMPONENTS,
            &tilo_ui_input_widgets::COMPONENTS,
            &tilo_ui_choosers::COMPONENTS,
            &tilo_ui_window_widgets::COMPONENTS,
            &tilo_ui_assistant::COMPONENTS,
        ])
    })
}

/// What every component a window builds is: the catalogue tilolang and the tools read as the
/// package `ui` (`crates/ui/ui-graph/components.json`).
#[must_use]
pub fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| components().catalogue())
}

#[must_use]
pub fn component_name(kind: &str) -> Option<&str> {
    kind.strip_prefix(KIND_PREFIX)
}

#[must_use]
pub fn kind(name: &str) -> String {
    format!("{KIND_PREFIX}{name}")
}

#[must_use]
pub fn description_of(node: &UiNode) -> Option<&'static Description> {
    catalogue().get(component_name(&node.kind)?)
}

/// Where the rows of a virtual list come from: the window renders them as the list shows them. Given
/// the list node's key, its rows; `None` when the window renders no rows for it.
pub type RowsOf = Rc<dyn Fn(&str) -> Option<tilo_ui_base::component::SharedRows>>;

/// What a built component's events do, kept by its key until its node is built again.
struct Built {
    component: String,
    events: Vec<String>,
    /// The resource it presents, which it opens when activated without an event of its own.
    presents: Option<ResourceRef>,
    merge: Option<Merge>,
}

/// The events the components of one view report, and what each component's events do. Clones share
/// both.
#[derive(Clone, Default)]
pub struct Adapter {
    fired: tilo_ui_base::Intents<Fired>,
    built: Rc<RefCell<HashMap<String, Built>>>,
    /// The resources components were given, by id: what an event that carries one reports.
    resources: Rc<RefCell<HashMap<String, ResourceRef>>>,
    /// The actions the app publishes at the window, as the window offers them, and the bindings the
    /// controls reading them were made with.
    published: Rc<RefCell<Published>>,
    /// The presses of an action the window hands to its app, by the node key and event: the app
    /// runs each as the person's own step, so the window tells it the press as that action's
    /// invocation rather than as a view event.
    app_invoked: Rc<RefCell<HashMap<(String, String), tilo_actions::ActionAddress>>>,
    /// The call each press makes, by the node key and event, as the interpreter that laid the
    /// view out read it ([`tilo_render_protocol::patch::Invocation::press`]): what the act the
    /// person's device signs for a press names, so the press makes that call and no other.
    pressed: Rc<RefCell<HashMap<(String, String), String>>>,
    /// The action each event that runs one is bound to, by the node key and event: one queue per
    /// control however often its node is read (a row's menu reads it again as it opens), so a
    /// press reaches the host where the control's other reads report.
    bound: Rc<RefCell<HashMap<(String, String), BoundUnit>>>,
}

/// An action a control runs with no arguments of its own, bound.
type BoundUnit = tilo_ui_base::widget::BoundAction<()>;

#[derive(Default)]
pub struct Published {
    resources: Vec<tilo_actions::ResourceSpec>,
    /// Every action the window's catalogue publishes, by the last segment of the id a control
    /// names it with and its own id: the address the API runs it by
    /// ([`tilo_actions::ResourceSpec::address_of`]) and where the resource offering it stands.
    addresses: HashMap<(String, String), (Vec<usize>, tilo_actions::ActionAddress)>,
    /// The binding of the action a control's event runs, by the resource a control names and the
    /// action on it; `None` where the published actions offer none that binds. Kept until the
    /// window offers other actions.
    bindings: HashMap<String, HashMap<String, Option<tilo_actions::ActionBinding<()>>>>,
    /// The address of the press of an action handed to the app, by the resource a control names
    /// and the action on it; `None` where the window runs the action itself. Kept as `bindings`
    /// is.
    handed: HashMap<String, HashMap<String, Option<tilo_actions::ActionAddress>>>,
}

impl Published {
    #[must_use]
    fn new(resources: Vec<tilo_actions::ResourceSpec>) -> Self {
        let mut addresses = HashMap::new();
        offer(&resources, &mut Vec::new(), &mut addresses);
        Self {
            resources,
            addresses,
            bindings: HashMap::new(),
            handed: HashMap::new(),
        }
    }

    fn same(&self, resources: &[tilo_actions::ResourceSpec]) -> bool {
        fn same(a: &[tilo_actions::ResourceSpec], b: &[tilo_actions::ResourceSpec]) -> bool {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.id == b.id
                        && a.actions.len() == b.actions.len()
                        && a.actions.iter().zip(&b.actions).all(|(a, b)| {
                            // An action disabled or enabled again is a different inventory to a
                            // control's conversion, though its id stands.
                            a.id == b.id && a.contract.availability == b.contract.availability
                        })
                        && same(&a.children, &b.children)
                })
        }
        same(&self.resources, resources)
    }

    /// The address the window's catalogue publishes the action `action` at, for a control naming it
    /// on the resource `resource` as the app publishes it. `None` when the window publishes no such
    /// action there.
    fn offered(
        &self,
        resource: &str,
        action: &str,
    ) -> Option<&(Vec<usize>, tilo_actions::ActionAddress)> {
        self.addresses
            .get(&(resource.to_owned(), action.to_owned()))
    }

    /// The resource at `path` ([`stand`]).
    fn at(&self, path: &[usize]) -> Option<&tilo_actions::ResourceSpec> {
        let (first, below) = path.split_first()?;
        below
            .iter()
            .try_fold(self.resources.get(*first)?, |held, at| {
                held.children.get(*at)
            })
    }

    /// Whether a press of the action `action` on `resource` is the window's own step: a document
    /// action that runs at once and asks nobody. An effect, a document job the workspace decides,
    /// and an action whose press waits for the person's yes are the app's own step, wherever its
    /// instance runs: the window tells the app the press instead of running it. The kind is the
    /// one the app published, not the window's encoding of the operation it runs.
    fn runs_in_the_window(&self, resource: &str, action: &str) -> bool {
        self.offered(resource, action)
            .and_then(|(path, _)| self.at(path))
            .and_then(|held| held.actions.iter().find(|spec| spec.id == action))
            .is_some_and(|spec| {
                spec.contract.kind == tilo_actions::ActionKind::Undoable
                    && spec.contract.execution == tilo_actions::ExecutionMode::Immediate
                    // A press asks where the contract says it must, and where the action asks
                    // for a yes whatever the policy: either way the person's device is the one
                    // that asks it, so the press is the app's.
                    && matches!(
                        spec.confirmation_for_argument(None),
                        tilo_actions::ConfirmationPolicy::None
                    )
                    && !spec.confirms_for(None, None).by_default()
            })
    }

    /// The address of a press of the action (`resource`, `action`) the window hands to its app:
    /// the window does not run it, and the control gives it no argument of its own (a unit
    /// action). The window tells the app the control pressed ([`crate::window::AppWindow`]), and
    /// the app runs it as the person's own step, asking them where it must.
    fn run_in_the_app(
        &mut self,
        resource: &str,
        action: &str,
    ) -> Option<tilo_actions::ActionAddress> {
        if let Some(held) = self.handed.get(resource).and_then(|on| on.get(action)) {
            return held.clone();
        }
        let address = if self.runs_in_the_window(resource, action) {
            None
        } else {
            self.offered(resource, action)
                .and_then(|(path, _)| self.at(path))
                .and_then(|held| tilo_actions::ActionBinding::unit_for(held, action).ok())
                .and_then(|_| {
                    self.offered(resource, action)
                        .map(|(_, address)| address.clone())
                })
        };
        self.handed
            .entry(resource.to_owned())
            .or_default()
            .insert(action.to_owned(), address.clone());
        address
    }

    /// The binding of the action (`resource`, `action`) a control's event runs, built once and
    /// kept. `None` for an action the window does not run itself ([`Self::runs_in_the_window`]):
    /// the control's press is the app's, and the window tells it ([`Self::run_in_the_app`]).
    pub(crate) fn binding(
        &mut self,
        resource: &str,
        action: &str,
    ) -> Option<tilo_actions::ActionBinding<()>> {
        // The control runs what it was bound to when it read these actions: nothing is searched or
        // validated for it.
        if let Some(bound) = self
            .bindings
            .get(resource)
            .and_then(|on_resource| on_resource.get(action))
        {
            return bound.clone();
        }
        let bound = {
            let _phase = tilo_resource::profiling::Phase::start("ui.bind");
            self.runs_in_the_window(resource, action)
                .then(|| self.offered(resource, action))
                .flatten()
                .and_then(|(path, _)| self.at(path))
                .and_then(|held| tilo_actions::ActionBinding::unit_for(held, action).ok())
        };
        self.bindings
            .entry(resource.to_owned())
            .or_default()
            .insert(action.to_owned(), bound.clone());
        bound
    }

    /// What a control that runs the action `action` on the resource `resource` does, as the
    /// address the API runs it by ([`tilo_actions::ResourceSpec::address_of`]).
    ///
    /// `resource` is the resource the control's event runs the action on, which is the record the
    /// control shows — a row's task, a window's notebook. Where this window publishes no such
    /// record (an action of its own app's on another app's reading, `morning_cleanup` over Tasks),
    /// the resource that publishes the action answers instead: the action API that runs it holds
    /// that one.
    fn naming(&self, resource: &str, action: &str) -> String {
        if let Some((_, address)) = self.offered(resource, action) {
            return address.encode();
        }
        // A reading of another app's record: the id the control names is the resource that app
        // publishes it under, and its own action API resolves it there.
        tilo_actions::ActionAddress::new(resource, action).encode()
    }

    /// The address a control's event runs the action `action` on `resource` at, when this window
    /// publishes that action and the call gives it arguments: no unit binding runs it, so the
    /// control presses the view's own event, and it is still where that action stands.
    pub(crate) fn named(
        &self,
        resource: &str,
        action: &str,
    ) -> Option<tilo_actions::ActionAddress> {
        self.offered(resource, action)
            .map(|(_, address)| address.clone())
    }

    /// What converting `node`'s events reads of the offered actions, one entry for each event that
    /// runs an action: whether a unit binding runs it (the control is bound to the action API), the
    /// address the window publishes it at, whether it can run, and whether its press is handed to
    /// the app. Equal for an inventory that did not change, so a control is built again only when
    /// this did.
    #[allow(
        clippy::type_complexity,
        reason = "one entry per event, read against another pass's"
    )]
    pub(crate) fn conversion_of(
        &mut self,
        node: &UiNode,
    ) -> Vec<(
        bool,
        Option<tilo_actions::ActionAddress>,
        Option<tilo_actions::Availability>,
        bool,
    )> {
        let mut out = Vec::new();
        for event in node.events.values() {
            let Some(invoked) = event.invokes.as_ref() else {
                continue;
            };
            let named = self.named(&invoked.resource, &invoked.action);
            let availability = self
                .offered(&invoked.resource, &invoked.action)
                .and_then(|(path, _)| self.at(path))
                .and_then(|held| {
                    held.actions
                        .iter()
                        .find(|action| action.id == invoked.action)
                })
                .map(|action| action.contract.availability.clone());
            let bound = self.binding(&invoked.resource, &invoked.action).is_some();
            let handed = self
                .run_in_the_app(&invoked.resource, &invoked.action)
                .is_some();
            out.push((bound, named, availability, handed));
        }
        out
    }

    /// What the control `node` does, as the address anyone runs it by: the one record it acts on
    /// and the action, as the app publishes them at its API. A control that runs an app action
    /// does that action; one that edits a record's field runs the action that edits that field.
    /// Where the composition moves the control, and what the person's language renames it by,
    /// change neither: the second task's Complete is not the first's.
    pub(crate) fn identity_of(&self, node: &UiNode) -> Option<String> {
        // A control bound to a field says what it edits, before any event it also carries: the
        // field is what the person writes in, and the events are what the writing does besides
        // (a picture pasted into a note's body keeps its name, and the body is still the field).
        if let Some(field) = Self::field_of(node) {
            return Some(field);
        }
        // A control bound to the view's own state edits no record, and the state is no action
        // address. It says the node's key instead, before any event it also carries, so a caller
        // that names it by what it does reaches that field and not another that shares the start
        // of its name.
        if node
            .binding
            .as_ref()
            .is_some_and(|binding| binding.field.is_none())
        {
            return Self::view_control_of(node);
        }
        // One event per control runs what the person presses it for. A node whose events run
        // several actions is none of them in particular, so the first the ordered map holds answers
        // for it, the same one every frame.
        if let Some(invoked) = node
            .events
            .values()
            .find_map(|event| event.invokes.as_ref())
        {
            return Some(self.naming_keyed(
                &invoked.resource,
                &invoked.action,
                invoked.key.as_deref(),
            ));
        }
        Self::view_control_of(node)
    }

    /// What a control the view answers itself says it is — a button whose press is the view's own
    /// event, a field bound to the view's own state — where it runs no action and edits no
    /// record: [`VIEW_CONTROL`] and its node's key. The key is the id the app's ids keep for the
    /// view and where in it the control is called (or for the anchor it is named by), with the
    /// key of each row it stands in, so it is the same in every language and every build of the
    /// window, each row's control is its own, and a caller that names a control by what it does
    /// (the identity's end) names this one by its key. A node that answers nothing (a text, a
    /// layout) is no control and says nothing.
    fn view_control_of(node: &UiNode) -> Option<String> {
        let answers = !node.events.is_empty() || node.binding.is_some();
        (answers && !node.key.is_empty())
            .then(|| format!("{VIEW_CONTROL}{}{}", tilo_actions::KEY_SEP, node.key))
    }

    /// [`Self::naming`], with what tells this control apart from another that runs the same action
    /// (`key`): it stands between the resource and the action, so the action stays the identity's
    /// end and one that names a control by what it does reaches the answer it means.
    fn naming_keyed(&self, resource: &str, action: &str, key: Option<&str>) -> String {
        let address = self.naming(resource, action);
        let Some(key) = key.filter(|key| !key.is_empty() && !key.chars().any(char::is_control))
        else {
            return address;
        };
        match address.rsplit_once('\u{1f}') {
            Some((resource, action)) => format!("{resource}\u{1f}{key}\u{1f}{action}"),
            None => address,
        }
    }

    /// The one call a press of the control `node` makes, as the interpreter that laid its view out
    /// read it ([`tilo_render_protocol::patch::Invocation::press`]): what every event of it that
    /// runs an action runs, on the arguments the view gives it, so a press anywhere on it (a row,
    /// the box on it) makes that call or none. `None` for a control that edits a field, one whose
    /// events run different calls, and where the view says no call.
    pub(crate) fn press_of(node: &UiNode) -> Option<String> {
        if Self::field_of(node).is_some() {
            return None;
        }
        let mut calls = node
            .events
            .values()
            .filter_map(|event| event.invokes.as_ref())
            .map(|invoked| invoked.press.as_deref());
        let call = calls.next()??;
        calls
            .all(|other| other == Some(call))
            .then(|| page_call(call))
            .flatten()
    }

    /// What the field a bound control edits is, as the address anyone runs its edit by: the record
    /// it is of, by the id the app publishes it under, and the field's id, which the record's API
    /// edits. `None` for a control bound to the view's own state. A control the view draws from the
    /// binding of a field (a list row's box) says what it edits, where it runs no action of its
    /// own.
    pub(crate) fn field_of(node: &UiNode) -> Option<String> {
        let binding = node.binding.as_ref()?;
        let (target, field) = binding.field()?;
        tilo_actions::ActionAddress::checked(target, field).map(|address| address.encode())
    }
}

/// Note every action the catalogue's resources publish, at the address the API runs it by: the
/// resource as the app publishes it (`tl:<app>:<id>`), which is the one a control's event names.
fn offer(
    resources: &[tilo_actions::ResourceSpec],
    path: &mut Vec<usize>,
    addresses: &mut HashMap<(String, String), (Vec<usize>, tilo_actions::ActionAddress)>,
) {
    for (at, resource) in resources.iter().enumerate() {
        path.push(at);
        for action in &resource.actions {
            let address = resource.address_of(action);
            addresses
                .entry((address.resource.clone(), action.id.clone()))
                .or_insert_with(|| (path.clone(), address));
        }
        offer(&resource.children, path, addresses);
        path.pop();
    }
}

impl Adapter {
    /// Offer the actions the app publishes (`resources`): an event that runs one of them is bound
    /// to the action itself, so pressing the control and anyone else running the action take one
    /// path, and what the window publishes names the control bound to it. Answers the actions
    /// offered before, when these are not the same ones: the controls bound while they were still
    /// offered may bind differently now. Nothing is offered again while the app publishes the same
    /// actions, so the bindings its controls were made with stand.
    pub fn published(&self, resources: Vec<tilo_actions::ResourceSpec>) -> Option<Published> {
        let mut held = self.published.borrow_mut();
        if held.same(&resources) {
            return None;
        }
        Some(std::mem::replace(&mut *held, Published::new(resources)))
    }

    fn bind(&self, resource: &str, action: &str) -> Option<tilo_actions::ActionBinding<()>> {
        self.published.borrow_mut().binding(resource, action)
    }

    /// The address a control names the action `action` on `resource` by
    /// ([`Published::named`]).
    fn named(&self, resource: &str, action: &str) -> Option<tilo_actions::ActionAddress> {
        self.published.borrow().named(resource, action)
    }

    /// The action the event `name` of the node `key` runs, bound to `binding`: through the queue
    /// the node's event was bound to before, when it ran the same action.
    fn bound(&self, key: &str, name: &str, binding: tilo_actions::ActionBinding<()>) -> BoundUnit {
        let at = (key.to_owned(), name.to_owned());
        let mut held = self.bound.borrow_mut();
        let bound = ui::Bind::bound(binding);
        let bound = match held.get(&at) {
            Some(earlier) if earlier.address() == bound.address() => bound.reporting_as(earlier),
            _ => bound,
        };
        held.insert(at, bound.clone());
        bound
    }

    /// Note that the event `name` of the node `key` hands its press to the app (`address`), or
    /// that it no longer does (`None`), as the control is built again.
    fn note_app_invoked(
        &self,
        key: &str,
        name: &str,
        (address, press): (Option<tilo_actions::ActionAddress>, Option<String>),
    ) {
        let at = (key.to_owned(), name.to_owned());
        match press {
            Some(press) => {
                self.pressed.borrow_mut().insert(at.clone(), press);
            }
            None => {
                self.pressed.borrow_mut().remove(&at);
            }
        }
        let mut held = self.app_invoked.borrow_mut();
        match address {
            Some(address) => {
                held.insert(at, address);
            }
            None => {
                held.remove(&at);
            }
        }
    }

    /// Let go of what the events of the nodes `keys` were bound to, the presses they make and the
    /// actions they hand to the app: the nodes left the window, so no control of theirs reads them
    /// again. A control of one still standing (a removed row's open menu) keeps its own queue,
    /// which the window's control domain drains.
    pub(crate) fn forget(&self, keys: &std::collections::HashSet<String>) {
        if keys.is_empty() {
            return;
        }
        let gone = |(key, _): &(String, String)| keys.contains(key);
        self.bound.borrow_mut().retain(|at, _| !gone(at));
        self.pressed.borrow_mut().retain(|at, _| !gone(at));
        self.app_invoked.borrow_mut().retain(|at, _| !gone(at));
    }

    /// The node keys the adapter holds anything of an event for.
    #[cfg(test)]
    pub(crate) fn held_keys(&self) -> std::collections::BTreeSet<String> {
        let mut keys = std::collections::BTreeSet::new();
        keys.extend(self.bound.borrow().keys().map(|(key, _)| key.clone()));
        keys.extend(self.pressed.borrow().keys().map(|(key, _)| key.clone()));
        keys.extend(self.app_invoked.borrow().keys().map(|(key, _)| key.clone()));
        keys
    }

    /// The call a press of the event `name` on the node `key` makes, as the view says it
    /// ([`tilo_actions::remote::press_arguments::PressArguments`], as JSON): what the act signed
    /// for that press names.
    pub(crate) fn pressed(&self, key: &str, name: &str) -> Option<String> {
        self.pressed
            .borrow()
            .get(&(key.to_owned(), name.to_owned()))
            .cloned()
    }

    /// The action the press of the event `name` on the node `key` hands to the app, when it does.
    pub(crate) fn handed_to_the_app(
        &self,
        key: &str,
        name: &str,
    ) -> Option<tilo_actions::ActionAddress> {
        self.app_invoked
            .borrow()
            .get(&(key.to_owned(), name.to_owned()))
            .cloned()
    }

    /// What the control `node` does, as the identity anyone looks it up by
    /// ([`Published::identity_of`]).
    pub(crate) fn identity_of(&self, node: &UiNode) -> Option<String> {
        self.published.borrow().identity_of(node)
    }

    /// What the control `node` says it does ([`Self::identity_of`]), and the one call a press of
    /// it makes ([`Published::press_of`]): a control that says otherwise now is another control.
    pub(crate) fn said_of(&self, node: &UiNode) -> (Option<String>, Option<String>) {
        (self.identity_of(node), Published::press_of(node))
    }

    /// What converting `node`'s events reads of the actions the window offers now
    /// ([`Published::conversion_of`]).
    #[allow(
        clippy::type_complexity,
        reason = "one entry per event, read against another pass's"
    )]
    pub(crate) fn conversion_of(
        &self,
        node: &UiNode,
    ) -> Vec<(
        bool,
        Option<tilo_actions::ActionAddress>,
        Option<tilo_actions::Availability>,
        bool,
    )> {
        self.published.borrow_mut().conversion_of(node)
    }

    /// Queue `event` of the instance `key` as the person's own, carrying `value`: what the window
    /// does itself for a press no control of the view reported (a file dropped on it), which the
    /// app takes as it takes any control's event.
    pub fn fire(&self, key: &str, event: &str, value: Option<Prop>) {
        self.fired.push(Fired {
            key: key.to_owned(),
            event: event.to_owned(),
            value,
            gesture: None,
        });
    }

    /// Run `heard` as each component's event is queued.
    pub(crate) fn on_fired(&self, heard: impl Fn() + 'static) {
        self.fired.on_push(heard);
    }

    /// [`Self::take_events`], or nothing while the view is being built (the events stay queued
    /// for the next take).
    pub(crate) fn try_take_events(&self) -> Vec<UiEvent> {
        match self.built.try_borrow() {
            Ok(built) => self.events_of(&built),
            Err(_) => Vec::new(),
        }
    }

    #[must_use]
    pub fn take_events(&self) -> Vec<UiEvent> {
        self.events_of(&self.built.borrow())
    }

    fn events_of(&self, built: &HashMap<String, Built>) -> Vec<UiEvent> {
        self.fired
            .take()
            .into_iter()
            .filter_map(|fired| {
                let component = built.get(&fired.key)?;
                let description = catalogue().get(&component.component)?;
                if description.binding(&fired.event).is_some() {
                    return match fired.value {
                        Some(Prop::Text(text)) => Some(UiEvent::Edit(fired.key, text)),
                        Some(Prop::Bool(checked)) => Some(UiEvent::Toggle(fired.key, checked)),
                        // A number's edit goes as its text: the runtime reads it back as the number
                        // the bound field holds (a number, a date's ISO text).
                        Some(Prop::Int(number)) => {
                            Some(UiEvent::Edit(fired.key, number.to_string()))
                        }
                        Some(Prop::Float(number)) => {
                            Some(UiEvent::Edit(fired.key, number.to_string()))
                        }
                        Some(Prop::RichEdits(edits)) => Some(UiEvent::EditRich(
                            fired.key,
                            edits,
                            fired.gesture.map(|gesture| gesture.0.to_string()),
                        )),
                        // A control that hands its whole value (a composer): the window edits it
                        // against what it last showed it.
                        Some(Prop::Rich(rich)) => Some(UiEvent::EditRich(
                            fired.key,
                            tilo_render_protocol::patch::rich::RichEdits {
                                base: tilo_render_protocol::patch::rich::RichText::default(),
                                now: rich,
                                record: false,
                                accepted: false,
                            },
                            fired.gesture.map(|gesture| gesture.0.to_string()),
                        )),
                        _ => None,
                    };
                }
                if component.events.contains(&fired.event) {
                    let described = description.event(&fired.event);
                    let value = fired.value.as_ref().and_then(|value| match described {
                        Some(event) => self.event_value(value, event),
                        None => self.value_of(value),
                    });
                    return Some(UiEvent::Fire(
                        fired.key,
                        fired.event,
                        value,
                        fired.gesture.map(|gesture| gesture.0.to_string()),
                    ));
                }
                // A reference in rich text the view gave nothing of its own to do: open it.
                if fired.event == tilo_rich_edit::OPEN_REFERENCE {
                    return match fired.value {
                        Some(Prop::Text(reference)) => Some(UiEvent::OpenReference(reference)),
                        _ => None,
                    };
                }
                component.presents.clone().map(UiEvent::Open)
            })
            .collect()
    }

    /// What an event carries, as the runtime's value, in the parts the component describes: a move
    /// names the row that moved and the row it lands at, and the one a parameter of an option takes
    /// is handed over as an option — none where the part holds no row.
    fn event_value(
        &self,
        value: &Prop,
        event: &tilo_ui_base::component::EventDescription,
    ) -> Option<Value> {
        match (value, &event.value, &event.at) {
            (Prop::List(parts), Some(first), Some(at)) => {
                let typed: Option<Vec<Value>> = parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| self.as_typed(part, if index == 0 { first } else { at }))
                    .collect();
                Some(Value::List(typed?))
            }
            (value, Some(ty), _) => self.as_typed(value, ty),
            (value, None, _) => self.value_of(value),
        }
    }

    /// `part` as the type `ty` describes it: an option takes the part as one, and a list takes its
    /// items as the type the list describes.
    fn as_typed(&self, part: &Prop, ty: &Type) -> Option<Value> {
        match (part, ty) {
            (Prop::None, Type::Option(_)) => Some(Value::Opt(None)),
            (part, Type::Option(inner)) => {
                Some(Value::Opt(Some(Box::new(self.as_typed(part, inner)?))))
            }
            (Prop::List(items), Type::List(inner)) => Some(Value::List(
                items
                    .iter()
                    .map(|item| self.as_typed(item, inner))
                    .collect::<Option<_>>()?,
            )),
            (part, _) => self.value_of(part),
        }
    }

    /// What an event carries, as the runtime's value: a resource by the id it was given as.
    fn value_of(&self, value: &Prop) -> Option<Value> {
        Some(match value {
            Prop::Text(text) | Prop::Choice(text) | Prop::Icon(text) => Value::Text(text.clone()),
            Prop::Int(number) => Value::Int(*number),
            Prop::Float(number) => Value::Float(*number),
            Prop::Bool(flag) => Value::Bool(*flag),
            // A resource the view gave as a prop comes back whole; one no prop named — what a
            // drag carried from another view, or a drop target takes from any runtime — comes
            // back by the address the component fired, which is all the toolkit knows of it.
            // Its type is read where the drop lands, from the record or the reading that holds
            // it, so the value is never lost at this boundary.
            Prop::Resource(id) => {
                Value::Ref(self.resources.borrow().get(id).cloned().unwrap_or_else(|| {
                    ResourceRef {
                        id: id.clone(),
                        ty: String::new(),
                    }
                }))
            }
            Prop::Actor {
                identity,
                name,
                hue,
                picture,
            } => Value::Actor(crate::Actor {
                id: identity.clone(),
                name: name.clone(),
                hue: *hue,
                picture: picture.clone(),
            }),
            // What a drop carries: the card and its place.
            Prop::List(items) => Value::List(
                items
                    .iter()
                    .map(|item| self.value_of(item))
                    .collect::<Option<_>>()?,
            ),
            Prop::File(file) => Value::File(file.clone()),
            Prop::None
            | Prop::Rich(_)
            | Prop::Map(_)
            | Prop::Action(_)
            | Prop::Picture(_)
            | Prop::Link { .. }
            | Prop::RichEdits(_)
            | Prop::Case { .. } => {
                return None;
            }
        })
    }

    fn given(&self, target: &ResourceRef) {
        self.resources
            .borrow_mut()
            .entry(target.id_string())
            .or_insert_with(|| target.clone());
    }

    fn remember(&self, node: &UiNode, description: &Description) {
        self.built.borrow_mut().insert(
            node.key.clone(),
            Built {
                component: description.name.clone(),
                events: node.events.keys().cloned().collect(),
                presents: presented(node, description),
                merge: bound(node, description).map(|binding| binding.merge),
            },
        );
    }

    /// How an edit through the bound control `key` merges into what it is bound to, as the
    /// component that built it says: `None` for a key no component with a binding built.
    #[must_use]
    pub fn merge_of(&self, key: &str) -> Option<Merge> {
        self.built.borrow().get(key)?.merge
    }
}

/// The binding of `node`'s component an edit it reports is for: the one its `bind` prop names, or
/// the only one it has.
fn bound<'a>(
    node: &UiNode,
    description: &'a Description,
) -> Option<&'a tilo_ui_base::component::BindingDescription> {
    match node.props.get("bind") {
        Some(Value::Text(name)) => description.binding(name),
        _ if description.bindings.len() == 1 => description.bindings.first(),
        _ => None,
    }
}

/// The resource `node` presents, when its component presents one and the view leaves opening it to
/// the window: a view that draws the open item itself (a tree beside its page) says the row opens
/// nothing (`navigates: false`), and answers the activation with its own event.
fn presented(node: &UiNode, description: &Description) -> Option<ResourceRef> {
    if description.prop("navigates").is_some()
        && matches!(node.props.get("navigates"), Some(Value::Bool(false)))
    {
        return None;
    }
    let prop = description.semantics.presents.as_ref()?;
    match node.props.get(prop) {
        Some(Value::Ref(reference)) => Some(reference.clone()),
        _ => None,
    }
}

/// The nodes in the part `part` of `node`, a view call's or a loop row's fragment seen through: the
/// components a part that takes components holds, wherever the view's calls and loops put them.
#[must_use]
pub fn part_components<'a>(
    node: &'a UiNode,
    description: &Description,
    part: &str,
) -> Vec<&'a UiNode> {
    fn through<'a>(node: &'a UiNode, out: &mut Vec<&'a UiNode>) {
        if node.kind == "fragment" {
            for child in &node.children {
                through(child, out);
            }
        } else {
            out.push(node);
        }
    }
    let mut out = Vec::new();
    for child in part_nodes(node, description, part) {
        through(child, &mut out);
    }
    out
}

/// The nodes in the part `part` of `node`: those of its `part` child of that name, and for the
/// default part those given without a name too.
#[must_use]
pub fn part_nodes<'a>(node: &'a UiNode, description: &Description, part: &str) -> Vec<&'a UiNode> {
    let unnamed = description.part(part).is_some_and(|s| s.default);
    let named = node.children.iter().filter(|child| {
        matches!(child.kind.as_str(), PART | "slot")
            && matches!(child.props.get("name"), Some(Value::Text(name)) if name == part)
    });
    node.children
        .iter()
        .filter(|child| unnamed && !matches!(child.kind.as_str(), PART | "slot"))
        .chain(named.flat_map(|child| child.children.iter()))
        .collect()
}

pub struct NodeSource<'a> {
    node: &'a UiNode,
    description: &'static Description,
    reconciler: &'a mut Reconciler,
    /// Whether the views in its parts are built: not when its props are read to take them in place,
    /// where the reconciler reaches the views it has.
    build_views: bool,
    /// Whether what it reads is remembered as built ([`Adapter::remember`]): not when only its
    /// props are read, for what a list knows of a row it holds.
    remembers: bool,
    /// The words of the heading over the rows it reads, where one heads them: a row's day fact that
    /// says the same day as the heading is the heading's to say.
    under: Option<String>,
}

impl<'a> NodeSource<'a> {
    pub fn new(
        node: &'a UiNode,
        description: &'static Description,
        reconciler: &'a mut Reconciler,
    ) -> Self {
        reconciler.adapter().remember(node, description);
        Self {
            node,
            description,
            reconciler,
            build_views: true,
            remembers: true,
            under: None,
        }
    }

    /// `node`, as [`Self::under_heading`], its props and what its parts hold read alone: nothing
    /// built, nothing remembered.
    pub fn props_of(
        node: &'a UiNode,
        description: &'static Description,
        reconciler: &'a mut Reconciler,
        under: Option<String>,
    ) -> Self {
        Self {
            node,
            description,
            reconciler,
            build_views: false,
            remembers: false,
            under,
        }
    }

    /// `node`, to build its widget, under `under`: the words of the heading over the rows
    /// it holds.
    pub fn under_heading(
        node: &'a UiNode,
        description: &'static Description,
        reconciler: &'a mut Reconciler,
        under: Option<String>,
    ) -> Self {
        Self {
            under,
            ..Self::new(node, description, reconciler)
        }
    }

    pub fn in_place(
        node: &'a UiNode,
        description: &'static Description,
        reconciler: &'a mut Reconciler,
    ) -> Self {
        Self {
            build_views: false,
            ..Self::new(node, description, reconciler)
        }
    }

    fn value(&self, name: &str, ty: &Type) -> Option<Prop> {
        if let Some(tone) = date_tone(self.node, name, ty, self.under.as_deref()) {
            return Some(tone);
        }
        let value = self.node.props.get(name)?;
        let text = match ty {
            Type::Option(inner) => **inner == Type::Text && !matches!(value, Value::Opt(None)),
            other => *other == Type::Text,
        };
        if text {
            // A date or a time reads as briefly as is still clear, as lists show them.
            return crate::date::shown_brief(self.node, name, self.under.as_deref())
                .map(Prop::Text);
        }
        convert(value, ty, self.reconciler)
    }
}

/// Native and web components read an implicit date tone from the same
/// presenter. Explicit choices on the component always take precedence.
pub(crate) fn date_tone(node: &UiNode, name: &str, ty: &Type, under: Option<&str>) -> Option<Prop> {
    let inner_type = match ty {
        Type::Option(inner) => inner.as_ref(),
        other => other,
    };
    if let (Type::Choice { name: choice, .. }, Some(base)) =
        (inner_type, name.strip_suffix("_tone"))
        && choice == "Tone"
        && !node.props.contains_key(name)
        && let Some(tone) = crate::date::shown_tone(node, base, under)
    {
        let case = match tone {
            tilo_ui_base::widget::Tone::Danger => "danger",
            tilo_ui_base::widget::Tone::Warning => "warning",
            tilo_ui_base::widget::Tone::Success => "success",
            tilo_ui_base::widget::Tone::Info => "info",
            tilo_ui_base::widget::Tone::Neutral | tilo_ui_base::widget::Tone::Presence(_) => {
                "neutral"
            }
        };
        return Some(Prop::Choice(case.to_owned()));
    }
    None
}

/// The value a view gave the control `node` as its `name` rather than bound it to
/// (`ui.Slider(value: level)` over a device's reading): the control shows it, and what the person
/// does with it goes to the event the view handles, never back into the value.
fn shown_value(
    node: &UiNode,
    description: &Description,
    reconciler: &mut Reconciler,
    name: &str,
) -> Option<BoundValue> {
    fn shown<T>(state: tilo_ui_base::LocalState<T>) -> Bound<T> {
        Bound {
            state,
            edits: None,
            name: String::new(),
            path: Vec::new(),
            identity: None,
        }
    }
    let given = node.props.get(name)?;
    let key = &node.key;
    Some(match (&description.binding(name)?.ty, given) {
        (Type::Float, Value::Float(number)) => {
            let state = reconciler.number_state(key);
            reconciler.set_number(key, *number);
            BoundValue::Float(shown(state))
        }
        (Type::Int, Value::Int(number)) => {
            let state = reconciler.count_state(key);
            reconciler.set_count(key, *number);
            BoundValue::Int(shown(state))
        }
        (Type::Bool, Value::Bool(flag)) => {
            let state = reconciler.flag_state(key);
            reconciler.set_flag(key, *flag);
            BoundValue::Bool(shown(state))
        }
        (Type::Text, Value::Text(text)) => {
            let state = reconciler.text_state(key);
            reconciler.set_text(key, text);
            BoundValue::Text(shown(state))
        }
        _ => return None,
    })
}

fn convert(value: &Value, ty: &Type, reconciler: &Reconciler) -> Option<Prop> {
    Some(match (ty, value) {
        (Type::Option(_), Value::Opt(None)) => Prop::None,
        (Type::Option(inner), Value::Opt(Some(held))) => convert(held, inner, reconciler)?,
        (Type::Option(inner), other) => convert(other, inner, reconciler)?,
        (_, Value::Opt(Some(held))) => convert(held, ty, reconciler)?,
        (Type::Text, other) => Prop::Text(crate::reconcile::display(other)),
        (Type::Int, Value::Int(number)) => Prop::Int(*number),
        (Type::Float, Value::Float(number)) => Prop::Float(*number),
        #[expect(
            clippy::cast_precision_loss,
            reason = "a whole number given for a size or a weight, far inside f64"
        )]
        (Type::Float, Value::Int(number)) => Prop::Float(*number as f64),
        (Type::Bool, Value::Bool(flag)) => Prop::Bool(*flag),
        (Type::Bool, Value::Int(number)) => Prop::Bool(*number != 0),
        (Type::Actor, Value::Actor(who)) => Prop::Actor {
            identity: who.id.clone(),
            name: who.name.clone(),
            hue: who.hue,
            picture: who.picture.clone(),
        },
        (Type::Resource, Value::Ref(reference)) => {
            reconciler.adapter().given(reference);
            Prop::Resource(reference.id.clone())
        }
        (Type::Icon, Value::Text(name)) => Prop::Icon(name.replace('_', "-")),
        (Type::Picture, Value::Picture(picture)) => {
            Prop::Picture(tilo_ui_base::component::Picture {
                src: picture.src.clone(),
            })
        }
        (Type::File, Value::File(file)) => Prop::File(file.clone()),
        // A moment reaches the component as the instant it is, never as text read the person's way:
        // the component decides how to show it.
        (Type::Time, Value::Text(at)) => Prop::Text(at.clone()),
        (Type::Choice { .. }, Value::Text(case) | Value::Enum(case)) => Prop::Choice(case.clone()),
        (Type::Cases { name }, Value::Case { case, fields }) => {
            let described = catalogue().enums.iter().find(|set| &set.name == name)?;
            let shape = described.cases.iter().find(|c| &c.name == case)?;
            Prop::Case {
                case: case.clone(),
                fields: fields
                    .iter()
                    .map(|(field, held)| {
                        let ty = &shape.fields.iter().find(|f| &f.name == field)?.ty;
                        Some((field.clone(), convert(held, ty, reconciler)?))
                    })
                    .collect::<Option<Vec<_>>>()?,
            }
        }
        (Type::List(inner) | Type::Set(inner), Value::List(items)) => Prop::List(
            items
                .iter()
                .map(|item| convert(item, inner, reconciler))
                .collect::<Option<Vec<_>>>()?,
        ),
        (Type::Map { key, value }, Value::Map(entries)) => Prop::Map(
            entries
                .iter()
                .map(|(k, v)| Some((convert(k, key, reconciler)?, convert(v, value, reconciler)?)))
                .collect::<Option<Vec<_>>>()?,
        ),
        (Type::Action, Value::Action(offered)) => Prop::Action(offered.clone()),
        (Type::RichText, Value::Rich(rich)) => Prop::Rich(rich.clone()),
        (Type::Link, Value::Link { reference, title }) => Prop::Link {
            reference: reference.clone(),
            title: title.clone(),
        },
        _ => return None,
    })
}

impl NodeSource<'_> {
    /// The action the event `name` of the node runs, when it runs one the app published and that
    /// action takes nothing: the control is bound to it, so it offers the action the way every
    /// control offers one. An event that runs no action, an action the app has not published yet,
    /// and an event that is not its control's own action ([`tilo_ui_base::component::Event::press`], or one
    /// of the actions a control offers by a prop) are the view's own.
    fn published(&self, name: &str) -> Option<tilo_actions::ActionBinding<()>> {
        if !self.presses(name) {
            return None;
        }
        let invoked = self.node.events.get(name)?.invokes.as_ref()?;
        // A control whose press fires the view's whole event names the action it starts with,
        // and runs nothing of it in the window: binding it would run that step alone.
        if invoked.whole {
            return None;
        }
        self.reconciler
            .adapter()
            .bind(&invoked.resource, &invoked.action)
    }

    /// The address the event `name` of the node runs an action of the app's at, when the window
    /// publishes that action and the call gives it arguments: no unit binding runs it, so the
    /// press stays the view's own, and the control still names where the action stands.
    fn named(&self, name: &str) -> Option<tilo_actions::ActionAddress> {
        if !self.presses(name) {
            return None;
        }
        let invoked = self.node.events.get(name)?.invokes.as_ref()?;
        self.reconciler
            .adapter()
            .named(&invoked.resource, &invoked.action)
    }

    /// The address of the action the event `name` of the node hands to the app
    /// ([`Published::run_in_the_app`]): the control gives it no argument of its own, and the
    /// window does not run it, so it tells the app the press as that action's invocation.
    fn app_invokes(&self, name: &str) -> Option<tilo_actions::ActionAddress> {
        if !self.presses(name) {
            return None;
        }
        let invoked = self.node.events.get(name)?.invokes.as_ref()?;
        // A control whose press fires the view's whole event is the view's own, not this one
        // action's invocation: told as that action alone, the app would run one step of a chain.
        if invoked.whole {
            return None;
        }
        self.reconciler
            .adapter()
            .published
            .borrow_mut()
            .run_in_the_app(&invoked.resource, &invoked.action)
    }

    /// Whether the event `name` is a press of its control: the event the description declares for
    /// it, or one of the actions the control offers by a prop (`add`, `actions`), whose event runs
    /// the action it offers.
    fn presses(&self, name: &str) -> bool {
        if self
            .description
            .event(name)
            .is_some_and(|event| event.press)
        {
            return true;
        }
        tilo_render_protocol::patch::validate::offers(self.description, name)
    }
}

impl Source for NodeSource<'_> {
    fn key(&self) -> &str {
        &self.node.key
    }

    fn prop(&mut self, name: &str) -> Option<Prop> {
        let ty = &self.description.prop(name)?.ty;
        let prop = self.value(name, ty)?;
        // A song's or a video's address is Tilo's: a view names it as content (`tilo-blob://…`),
        // and the window hands the toolkit a medium it plays. Text is the only prop this rewrites.
        if matches!(
            self.description.name.as_str(),
            "VideoPlayer" | "MediaTransport"
        ) && name == "source"
            && let Prop::Text(address) = &prop
        {
            let title = match self.node.props.get("title") {
                Some(Value::Text(text)) => Some(text.as_str()),
                _ => None,
            };
            return Some(Prop::Text(crate::media_source::playable(address, title)));
        }
        Some(prop)
    }

    fn state(&mut self, name: &str) -> Option<Prop> {
        let ty = &self.description.state(name)?.ty;
        self.value(name, ty)
    }

    fn event(&mut self, name: &str) -> Event {
        let given = self.node.events.contains_key(name);
        let opens = (name == "activate" && presented(self.node, self.description).is_some())
            || name == tilo_rich_edit::OPEN_REFERENCE;
        if given || opens {
            // An event that runs an action the app publishes runs it the one way every action runs:
            // the control is bound to it, and the window that owns the tree hands the invocation to
            // the app. A press of an action the window does not run itself is told to the app as
            // that action's invocation, for the app to run and ask the person where it must. A
            // call that gives the action arguments the view decided is no unit binding: the press
            // stays the view's own, and the control names the action it stands for, so a person, an
            // agent or a reader finds it where that action is. A view event, and an action the app
            // has not published, stays the view's own.
            // The call the event makes, as the interpreter read it: what the person's device
            // signs for its press, and what a page writes on the control the event is a press of.
            let press = self
                .node
                .events
                .get(name)
                .and_then(|event| event.invokes.as_ref())
                .and_then(|invoked| invoked.press.clone());
            if let Some(binding) = self.published(name) {
                self.reconciler
                    .adapter()
                    .note_app_invoked(&self.node.key, name, (None, press));
                return Event::Action(self.reconciler.adapter().bound(
                    &self.node.key,
                    name,
                    binding,
                ));
            }
            let handed = self.app_invokes(name);
            self.reconciler.adapter().note_app_invoked(
                &self.node.key,
                name,
                (handed, press.clone()),
            );
            let press = press.as_deref().and_then(page_call);
            // What the control does, said on its own event too: a widget that draws this node as a
            // part of its own (a sidebar's place, a menu's command) says it where it draws it. An
            // action the control offers by a prop (`actions`) is no event of the node's own, and
            // the node's identity is not what it does.
            let identity = self
                .description
                .event(name)
                .and_then(|_| self.reconciler.adapter().identity_of(self.node));
            let intent = Intent::new(&self.reconciler.adapter().fired, &self.node.key, name)
                .pressing(press)
                .identifying(identity);
            Event::View(match self.named(name) {
                Some(address) => intent.naming(address),
                None => intent,
            })
        } else {
            Event::None
        }
    }

    fn binding(&mut self, name: &str) -> Option<BoundValue> {
        let Some(binding) = self.node.binding.as_ref() else {
            if let Some(shown) = shown_value(self.node, self.description, self.reconciler, name) {
                return Some(shown);
            }
            // A text field the view gave no value is its own draft, keyed by where it stands: the
            // entry at the end of a list keeps what is typed into it across the app's own changes,
            // and commits it through its submit.
            let ty = &self.description.binding(name)?.ty;
            if *ty != Type::Text || self.node.kind != kind("TextInput") {
                return None;
            }
            let key = self.node.key.clone();
            // A field whose first change begins a record (`on begin`) goes on editing it: the
            // record is made with the first letter, and every change after is the record's, found
            // by the field's key in the app, so the words typed are the title and never only the
            // first letter.
            let edits = self
                .node
                .events
                .contains_key("begin")
                .then(|| Intent::new(&self.reconciler.adapter().fired, &key, name));
            return Some(BoundValue::Text(Bound {
                state: self.reconciler.text_state(&key),
                edits,
                name: String::new(),
                path: Vec::new(),
                identity: None,
            }));
        };
        let named = match self.node.props.get("bind") {
            Some(Value::Text(bound)) => bound == name,
            _ => self.description.bindings.len() == 1,
        };
        if !named {
            return None;
        }
        let ty = &self.description.binding(name)?.ty;
        let edits = Some(Intent::new(
            &self.reconciler.adapter().fired,
            &self.node.key,
            name,
        ));
        let called = binding.name.clone();
        let path = presence_path(self.node);
        let key = self.node.key.clone();
        // Which field it edits, as the identity anyone looks it up by: a control drawn from the
        // binding of a field (a row's box) says what it edits, where it runs no action of its own.
        let mut identity = Published::field_of(self.node);
        Some(match ty {
            // A moment is held as its ISO text (or the day it names), a person as their identity,
            // and a case as its name: what its widget shows, and what an edit carries.
            Type::Text | Type::Time | Type::Actor | Type::Enum => BoundValue::Text(Bound {
                state: self.reconciler.text_state(&key),
                edits,
                name: called,
                path,
                identity: identity.take(),
            }),
            Type::Bool => BoundValue::Bool(Bound {
                state: self.reconciler.flag_state(&key),
                edits,
                name: called,
                path,
                identity: identity.take(),
            }),
            Type::Int => BoundValue::Int(Bound {
                state: self.reconciler.count_state(&key),
                edits,
                name: called,
                path,
                identity: identity.take(),
            }),
            Type::Float => BoundValue::Float(Bound {
                state: self.reconciler.number_state(&key),
                edits,
                name: called,
                path,
                identity: identity.take(),
            }),
            Type::RichText => BoundValue::Rich(Bound {
                state: self.reconciler.rich_state(&key),
                edits,
                name: called,
                path,
                identity: identity.take(),
            }),
            _ => return None,
        })
    }

    /// Each view built: a component as its widget (a header's button stays the button the header
    /// lays out), anything else in a pane the reconciler reaches again, each carrying the fit its
    /// node wrote so the component's part sizes it as the view asked ([`Fitted`]).
    fn children(&mut self, part: &str) -> Vec<Element> {
        if !self.build_views {
            return Vec::new();
        }
        part_nodes(self.node, self.description, part)
            .into_iter()
            .map(|child| self.reconciler.part_view(child))
            .collect()
    }

    fn builds_views(&mut self) -> bool {
        self.build_views
    }

    fn part_kinds(&mut self, part: &str) -> Vec<Option<String>> {
        part_components(self.node, self.description, part)
            .into_iter()
            .map(|child| component_name(&child.kind).map(str::to_owned))
            .collect()
    }

    fn holds(&mut self, part: &str) -> bool {
        !part_nodes(self.node, self.description, part).is_empty()
    }

    fn rows(&mut self, part: &str) -> Option<tilo_ui_base::component::SharedRows> {
        let is_rows = self
            .description
            .part(part)
            .is_some_and(|s| s.default && s.many);
        if !is_rows || !tilo_render_protocol::patch::is_virtual_list(&self.node.kind) {
            return None;
        }
        self.reconciler.rows_of(&self.node.key)
    }

    fn identity(&mut self) -> Option<String> {
        self.reconciler.adapter().identity_of(self.node)
    }

    fn press(&mut self) -> Option<String> {
        Published::press_of(self.node)
    }

    fn components(
        &mut self,
        part: &str,
        read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        let nodes = part_components(self.node, self.description, part);
        // The heading over the rows it holds: the group they stand in, where it names a day, else
        // the heading the rows above it stood under.
        let under = crate::date::group_heading(self.node).or_else(|| self.under.clone());
        let mut count = 0usize;
        for child in nodes {
            let Some(description) = description_of(child) else {
                return Err(format!(
                    "holds a `{}`, which is not a component",
                    child.kind
                ));
            };
            let mut source = NodeSource {
                node: child,
                description,
                reconciler: &mut *self.reconciler,
                build_views: self.build_views,
                remembers: self.remembers,
                under: under.clone(),
            };
            if source.remembers {
                source.reconciler.adapter().remember(child, description);
            }
            read(&mut source)?;
            count = count.saturating_add(1);
        }
        Ok(count)
    }
}

/// Whether two nodes of a component give its widget the same data: the same props, binding and
/// events (an event name bound to another action is another event: the widget holds the action it
/// was built with), and in the parts that accept components, the same components by the same rule.
#[must_use]
pub fn same_data(a: &UiNode, b: &UiNode, description: &Description) -> bool {
    // The rows of a virtual list change through the window's rows, never through the node.
    let virtual_rows = tilo_render_protocol::patch::is_virtual_list(&b.kind);
    a.props == b.props
        && a.binding == b.binding
        && a.events == b.events
        && description
            .parts
            .iter()
            .filter(|part| part.accepts.reads_components())
            .filter(|part| !(virtual_rows && part.default))
            .all(|part| {
                let (old, new) = (
                    part_components(a, description, &part.name),
                    part_components(b, description, &part.name),
                );
                old.len() == new.len()
                    && old.iter().zip(&new).all(|(x, y)| {
                        x.kind == y.kind
                            && x.key == y.key
                            && description_of(y).is_some_and(|d| {
                                // A part's own views (a hover toolbar's buttons) are its data.
                                same_data(x, y, d) && views_of(x, d) == views_of(y, d)
                            })
                    })
            })
}

/// The views in a component node's parts, in order, by part, key and kind: a component whose views
/// keep this shape keeps its widget, and its views are reconciled where they stand.
#[must_use]
pub fn views_of<'a>(node: &'a UiNode, description: &'a Description) -> Vec<(&'a str, &'a UiNode)> {
    description
        .parts
        .iter()
        .filter(|part| part.accepts == Accepts::View)
        .flat_map(|part| {
            part_nodes(node, description, &part.name)
                .into_iter()
                .map(move |child| (part.name.as_str(), child))
        })
        .collect()
}

/// The call `press`, a press's call as the view says it
/// ([`tilo_actions::remote::press_arguments::PressArguments`], as JSON), makes with nothing typed,
/// as [`tilo_actions::remote::press_call`] hashes it: what a page writes on the control, and the
/// press a person signs there is for.
fn page_call(press: &str) -> Option<String> {
    serde_json::from_str::<tilo_actions::remote::press_arguments::PressArguments>(press)
        .ok()?
        .call(&std::collections::BTreeMap::new())
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A button whose press is the view's own event says it is its node's key, the end of what it
    /// does, and each row's button apart from the next row's; a text, which answers nothing, says
    /// nothing.
    #[test]
    fn a_control_the_view_answers_itself_says_its_key() {
        let published = Published::new(Vec::new());
        let said = |node: &UiNode| published.identity_of(node);
        let ends_at = |identity: Option<String>| {
            identity.and_then(|identity| {
                let (said, key) = identity.rsplit_once(tilo_actions::KEY_SEP)?;
                (said == VIEW_CONTROL).then(|| key.to_owned())
            })
        };
        let pressed = |key: &str| {
            let mut button = UiNode::empty("ui.Button", key);
            button.events.insert(
                "press".to_owned(),
                tilo_render_protocol::patch::Event::default(),
            );
            button
        };
        assert_eq!(
            ends_at(said(&pressed("v7cub7aw.18"))).as_deref(),
            Some("v7cub7aw.18"),
            "a button whose press is the view's own says its key"
        );
        assert_eq!(
            ends_at(said(&pressed("v7cub7aw.21/note-1"))).as_deref(),
            Some("v7cub7aw.21/note-1"),
            "a row's button says its row's key"
        );
        assert_ne!(
            said(&pressed("v7cub7aw.21/note-1")),
            said(&pressed("v7cub7aw.21/note-2")),
            "and each row's is its own"
        );

        assert_eq!(
            said(&UiNode::empty("ui.Text", "v7cub7aw.30")),
            None,
            "a text answers nothing, and is no control"
        );
    }

    /// A document action that writes nothing.
    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    struct Archive;

    impl tilo_actions::Action for Archive {
        fn apply(&self, _doc: &mut tilo_actions::Doc) -> Result<(), tilo_actions::ActionError> {
            Ok(())
        }
    }

    /// The actions `resource` offers: an effect, a document action that runs at once and asks
    /// nobody, and a document action whose press waits for the person's yes.
    fn offered(resource: &str) -> Published {
        let send = tilo_actions::ActionSpec::operation(
            "send",
            "Send",
            tilo_actions::OperationKind::Effect,
            "test.send",
            &serde_json::json!({}),
        )
        .unwrap()
        .with_contract(tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Outside,
            ..tilo_actions::ActionContract::default()
        });
        let archive =
            tilo_actions::ActionSpec::immediate("archive", "Archive", "test.archive", &Archive)
                .unwrap()
                .with_contract(tilo_actions::ActionContract {
                    kind: tilo_actions::ActionKind::Undoable,
                    ..tilo_actions::ActionContract::default()
                });
        let confirm =
            tilo_actions::ActionSpec::immediate("confirm", "Confirm", "test.archive", &Archive)
                .unwrap()
                .with_contract(tilo_actions::ActionContract {
                    confirmation: tilo_actions::ConfirmationPolicy::Confirm,
                    ..tilo_actions::ActionContract::default()
                });
        let resource = tilo_actions::ResourceSpec::new(resource, "test.tasks", "Tasks")
            .with_action(send)
            .with_action(archive)
            .with_action(confirm);
        Published::new(vec![resource])
    }

    /// A control's event runs the action the app publishes one way or the other. A document
    /// action that runs at once and asks nobody is the window's, and binds. An effect, a document
    /// job the workspace decides, and a press waiting for the person's yes are the app's: the
    /// control names the action, and the window tells the app the press for it to run and ask
    /// them where it must.
    #[test]
    fn a_press_of_what_the_window_does_not_run_is_the_apps() {
        let mut published = offered("tasks:1");
        assert!(
            published.binding("tasks:1", "archive").is_some(),
            "an immediate document action is the window's"
        );
        for action in ["send", "confirm"] {
            assert!(
                published.binding("tasks:1", action).is_none(),
                "{action:?} is the app's"
            );
            let handed = published.run_in_the_app("tasks:1", action);
            let named = published.named("tasks:1", action);
            assert_eq!(
                handed, named,
                "the window tells the app the press of {action:?}"
            );
        }
    }

    /// A control bound to the view's own state says the key its view gave it, so a press by what
    /// it does reaches that field rather than another control whose name starts the same way; a
    /// control bound to a record's field still says the field it edits.
    #[test]
    fn a_control_bound_to_the_views_own_state_says_its_key() {
        let published = Published::new(Vec::new());
        let mut state = UiNode::empty("ui.TextInput", "window-host-9");
        state.binding = Some(crate::Binding {
            field: None,
            kind: None,
            name: String::new(),
        });
        let state_id = published
            .identity_of(&state)
            .expect("a state-bound control says what it does");
        assert!(
            state_id.starts_with(VIEW_CONTROL),
            "it says it edits the view's state: {state_id}"
        );
        assert_eq!(
            state_id.rsplit(tilo_actions::KEY_SEP).next(),
            Some("window-host-9"),
            "it ends at the key its view gave it"
        );
        let mut field = UiNode::empty("ui.TextInput", "window-name-4");
        field.binding = Some(crate::Binding {
            field: Some(("tl:so.tilo.notes:root-v7cub7aw".into(), "dpj7scfe".into())),
            kind: Some("tl.so.tilo.notes.Note".into()),
            name: "Title".into(),
        });
        assert_eq!(
            published.identity_of(&field).as_deref(),
            Some("tl:so.tilo.notes:root-v7cub7aw\u{1f}dpj7scfe")
        );
    }
}
