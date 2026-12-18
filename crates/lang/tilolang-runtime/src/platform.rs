//! What code reads of the platform (`actions(r)`, `lenses(r)`, `meta(r)`, `phrase(...)`) and
//! the value an event carries before it happens.
//!
//! Each answer is a value of the language: a host value type (`host.Action`, `host.Lens`,
//! `host.Meta`, [`tilolang::host::VALUE_TYPES`]) held as a tuple of its fields in their order.
//! What an answer depends on is read through the view's reads, so the view runs again when it
//! moves: an action's label that follows its target, a title, who is at a resource.

use std::rc::Rc;

use crate::authority::Refusal;
use crate::core::{Args, Core, HResult, trap};
use crate::engine::Wasm;
use crate::handles::{FrameKind, ViewState};
use crate::ids::{Actor, AppId, MemberId};
use crate::meta::{ActionMeta, Meta, ParamMeta, TypeMeta};
use crate::registry::Package;
use crate::render::Offer;
use crate::runtime::{Presentation, Reading};
use crate::seen::SeenMark;
use crate::value::{ActionRef, EnumValue, RefValue, ResourceRef, Value};
use crate::view_state::StateKey;
use tilo_resource::history::{StepFacts, same_step};
use tilolang::types::Ty;

/// What a member nobody named reads as where a sentence or a label must carry a name — the
/// history layer's stand-in, the same text on every device. A view words the unnamed case itself;
/// this is the wording a sentence uses, never a name.
pub(crate) const UNKNOWN_NAME: &str = "Unknown member";

/// What the system's Copy link reads, by its phrase and in the words a catalogue without the
/// language falls back to.
const COPY_LINK_WORDS: (&str, &str) = ("tilolang-copy-link", "Copy link");
/// What the system's Export reads, by its phrase and in the words a catalogue without the
/// language falls back to.
const EXPORT_WORDS: (&str, &str) = ("tilolang-export", "Export…");

/// The window who is in the system's call held on each resource is kept under, as view state of
/// no window: set by the host as the call service tells it, read by `call_members(r)`, and the
/// microphones it can send from, read by `call_inputs(r)`.
pub const CALL_WINDOW: &str = "$calls";
/// Where the runtime keeps how each resource's outside effects stand (`delivery(r)`).
pub const DELIVERY_WINDOW: &str = "$delivery";
/// The window the dispatch's invocations a view read are kept under, by id, as view state of no
/// window: set by the host as their records move, read by `invoked(id)`.
pub const INVOKED_WINDOW: &str = "$invoked";
/// The window the tilolang lines the person ran from each resource are kept under: set by the
/// host as each runs and answers, read by `lines_run(r)`.
pub const LINES_WINDOW: &str = "$lines";
/// The window the actions the host publishes as unavailable are kept under: one slot of no
/// window, whose value is the count of times the host said something different, so a view that
/// drew one runs again when it does ([`unavailable_key`], [`crate::unavailable`]).
pub const UNAVAILABLE_WINDOW: &str = "$unavailable";

/// One line of what suggesting an action with some arguments says: the words a change to the
/// field reads with, and the value they speak of as its type shows it, when they speak of one.
pub(crate) struct Says {
    /// The words, without the value ("set the due date to").
    pub(crate) words: String,
    /// What the words speak of as its type shows it, when they speak of a value.
    pub(crate) value: Option<Value>,
}

/// A name in sentence case: `new_note` and `NewNote` read "New note".
#[must_use]
pub fn sentence(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in name.chars() {
        if ch == '_' || ch == ' ' {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        } else if ch.is_uppercase() && !word.is_empty() {
            words.push(std::mem::take(&mut word));
            word.extend(ch.to_lowercase());
        } else {
            word.extend(ch.to_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    let joined = words.join(" ");
    let mut chars = joined.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Whether `ty` names a resource (a reference), rather than a value of one.
fn holds_resource(ty: &Ty) -> bool {
    match ty {
        Ty::Union(_) => true,
        Ty::Record(key) => !tilolang::host::is_value(key),
        Ty::Option(inner) => holds_resource(inner),
        _ => false,
    }
}

/// The words a person reads the field as: the label its type gives it, else its name in words.
fn field_label(field: &crate::registry::FieldInfo) -> String {
    field
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map_or_else(|| sentence(&field.name), str::to_owned)
}

/// A field's name as a sentence goes on with it: `Notes` reads "notes".
fn field_of_sentence(name: &str) -> String {
    let name = sentence(name);
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// The span the times among `fields` make, as `start/end` text a span is shown from: the first
/// two moments (an instant, or a wall time a calendar keeps) where it holds any, whole days where
/// both stand at midnight (the last day the one before the end), else the days it holds. `None`
/// where it holds no time at all.
fn span_of(fields: &[(&crate::registry::FieldInfo, Value)]) -> Option<String> {
    let wall = |text: &str| jiff::civil::DateTime::strptime("%Y-%m-%dT%H:%M:%S", text).ok();
    let mut moments: Vec<&str> = Vec::new();
    let mut days: Vec<&str> = Vec::new();
    for (_, value) in fields {
        let value = match value {
            Value::Opt(Some(held)) => held.as_ref(),
            other => other,
        };
        let Value::Text(text) = value else {
            continue;
        };
        if wall(text).is_some() || text.parse::<jiff::Timestamp>().is_ok() {
            moments.push(text);
        } else if text.len() == 10 && jiff::civil::Date::strptime("%Y-%m-%d", text).is_ok() {
            days.push(text);
        }
    }
    match moments.as_slice() {
        [start, end, ..] => {
            let midnight = jiff::civil::Time::midnight();
            if let (Some(from), Some(to)) = (wall(start), wall(end))
                && from.time() == midnight
                && to.time() == midnight
                && to.date() > from.date()
            {
                let last = to.date().yesterday().ok()?;
                return Some(format!("{}/{last}", from.date()));
            }
            Some(format!("{start}/{end}"))
        }
        [at] => Some((*at).to_owned()),
        [] => match days.as_slice() {
            [first, last, ..] => Some(format!("{first}/{last}")),
            [day] => Some(format!("{day}/{day}")),
            [] => None,
        },
    }
}

/// Whether a value shows nothing a person can read: no value at all, or empty words. A change
/// whose words go on with it ("moved it out of") then says the field changed and no more.
fn shows_nothing(shown: &Value) -> bool {
    match shown {
        Value::Opt(None) => true,
        Value::Text(text) => text.trim().is_empty(),
        Value::Tuple(parts) => parts
            .first()
            .is_some_and(|kind| kind.as_text() == Some("none")),
        _ => false,
    }
}

/// One field a change wrote, as history reads it: the field itself, what it held before and
/// after as its type shows them, and for a rich text the words that changed.
type ChangedField<'a> = (
    &'a crate::registry::FieldInfo,
    Value,
    Value,
    Option<(String, String)>,
);

/// One fact a change states, as history reads it: what it names (by its name in the source, and
/// in words), what it was and is as its type shows them, the words it reads with, and those words
/// in the reader's language.
type Fact = ((String, String), Value, Value, crate::did::Said, String);

/// The label an action is shown with: as the compiler derived it, else its name in sentence
/// case.
#[must_use]
pub fn label_of(action: &ActionMeta) -> String {
    if action.label.is_empty() {
        sentence(&action.name)
    } else {
        action.label.clone()
    }
}

/// `label` as a command for `action` reads where a person picks it: one that still asks for
/// something (`asks`) opens its form, and says so with "…", as a menu item that opens a dialog
/// does. A caller places a primary in the window's bar beside its key hint, where the row's one
/// labelled control reads what it does rather than a form-opening mark; it passes `asks` false.
#[must_use]
pub fn command_label(mut label: String, asks: bool) -> String {
    if asks && !label.ends_with('…') {
        label.push('…');
    }
    label
}

/// Whether the parameter type `name` (as metadata writes it) names the record type `id`:
/// either that type itself, or one of the types of a union it is written as
/// (`TextChannel | Thread`).
pub(crate) fn names_type(meta: &Meta, name: &str, id: &str) -> bool {
    let Some(ty) = meta.types.iter().find(|ty| ty.id == id) else {
        return false;
    };
    match crate::meta::parse_ty(name, &meta.app) {
        Ok(crate::meta::Ty::Record(key)) => key.name == ty.name,
        Ok(crate::meta::Ty::Union(keys)) => keys.iter().any(|key| key.name == ty.name),
        _ => false,
    }
}

/// Whether an invocation can be offered with only its first parameters given: each of the rest
/// has a default, or is a value its form asks the person for.
pub(crate) fn all_asked(meta: &Meta, params: &[ParamMeta]) -> bool {
    params
        .iter()
        .filter(|param| !param.place)
        .all(|param| param.default.is_some() || form_asks(meta, &param.ty))
}

/// One `host.Action` the system offers on a resource ([`Core::system_offers`]): the label and
/// icon a person reads, the action its row runs, the run it folds into, and the id the system
/// knows it by. A system action always applies and can always run where it stands.
fn system_row(label: String, icon: &str, run: ActionRef, group: Option<String>, id: &str) -> Value {
    Value::Tuple(vec![
        Value::Text(label),
        Value::some(Value::text(icon)),
        Value::text(""),
        Value::Bool(false),
        Value::Bool(false),
        Value::none(),
        Value::none(),
        Value::List(Vec::new()),
        Value::Action(run),
        group.map_or_else(Value::none, |group| Value::some(Value::Text(group))),
        Value::Bool(true),
        Value::text(""),
        Value::Bool(true),
        // Where the person can allow it themselves: a system offer is never refused, so none.
        Value::none(),
        Value::text(id),
    ])
}

/// How many parameters of `action` the view offering it supplies: the places that follow its
/// target (`above: Option<Task> (above)`).
fn places_of(action: &ActionMeta) -> usize {
    action
        .params
        .iter()
        .skip(1)
        .take_while(|param| param.place)
        .count()
}

/// What an offer of `action` on `target` gives before the parameters it asks for: the target,
/// then each place the view supplies, from `above` or as nothing when the offer stands in no
/// view of the item.
fn offered_args(action: &ActionMeta, target: &RefValue, above: &Value) -> Vec<Value> {
    let places = places_of(action);
    let mut args = Vec::with_capacity(places.saturating_add(1));
    args.push(Value::Ref(target.clone()));
    for _ in 0..places {
        args.push(above.clone());
    }
    args
}

/// Whether an action on a holder asks for one of the items it holds (`remove(tasks, t: Task)`):
/// such an action is offered on each item, which gives it, rather than on the holder.
fn asks_for_own_item(meta: &Meta, holder: &str, rest: &[ParamMeta]) -> bool {
    let Some(holder) = meta.types.iter().find(|ty| ty.id == holder) else {
        return false;
    };
    rest.iter()
        .filter(|param| param.default.is_none())
        .any(|param| {
            let item = param.ty.trim();
            holder.fields.iter().any(|field| {
                field
                    .ty
                    .strip_prefix("Collection<")
                    .and_then(|held| held.strip_suffix('>'))
                    .is_some_and(|held| held.trim() == item)
            })
        })
}

/// Whether an action's form can ask the person for a value of the type `ty` (as metadata writes
/// it): text, a number, a flag, a day or a moment, a person, a resource, or a case of the
/// package's own plain enum, or none of one of those. What a form shows for each is the
/// type's control.
#[must_use]
pub fn form_asks(meta: &Meta, ty: &str) -> bool {
    use crate::meta::Ty;
    fn plain(meta: &Meta, ty: &Ty) -> bool {
        match ty {
            Ty::Enum(key) => {
                key.app == meta.app
                    && meta.enums.iter().any(|declared| {
                        declared.name == key.name
                            && declared.variants.iter().all(|case| case.fields.is_empty())
                    })
            }
            Ty::Option(inner) => plain(meta, inner),
            _ => true,
        }
    }
    crate::meta::parse_ty(ty.trim(), &meta.app)
        .is_ok_and(|parsed| parsed.asked_by_form() && plain(meta, &parsed))
}

/// Whether `ty`, as metadata writes it, is what a person's own chooser fills: the one `File`
/// an action takes, or every file of a folder as a `List<File>` (`file.choose(a)`, or
/// `file.choose_folder(a)`), which no form asks for and no call gets from anywhere else.
#[must_use]
pub fn chooser_fills(meta: &Meta, ty: &str) -> bool {
    crate::meta::parse_ty(ty.trim(), &meta.app).is_ok_and(|ty| {
        ty == crate::meta::Ty::File
            || matches!(&ty, crate::meta::Ty::List(inner) if **inner == crate::meta::Ty::File)
    })
}

/// The state key `delivery(r)` reads for the resource `id`.
#[must_use]
pub fn delivery_key(id: &str) -> StateKey {
    StateKey::runtime(DELIVERY_WINDOW, None, id)
}

/// The key of the lenses on the resource `id`.
#[must_use]
pub fn lens_key(id: &str) -> StateKey {
    StateKey::runtime(crate::view_state::LENS_WINDOW, None, id)
}

/// The key of where each member is in the document of the resource `id`, as their app declared
/// it: what `spots(r)` reads.
#[must_use]
pub fn spot_key(id: &str) -> StateKey {
    StateKey::runtime(crate::view_state::SPOT_WINDOW, None, id)
}

/// The key of who is in the call held on the resource whose own id (an item's, or a document's
/// when it is no item) is `id`: what the call service names a call's place by.
#[must_use]
pub fn call_key(id: &str) -> StateKey {
    StateKey::runtime(CALL_WINDOW, None, id)
}

/// The key of the microphones the system's call held on `place` can send, as the host last read
/// its call service: what `call_inputs(r)` reads.
#[must_use]
pub fn call_inputs_key(id: &str) -> StateKey {
    StateKey::runtime(CALL_WINDOW, None, format!("{id}\u{1}inputs"))
}

/// The key of how the invocation `id` stands, as the host last read its record.
#[must_use]
pub fn invoked_key(id: &str) -> StateKey {
    StateKey::runtime(INVOKED_WINDOW, None, id)
}

/// The key of the lines the person ran from the resource whose own id is `id`.
#[must_use]
pub fn lines_key(id: &str) -> StateKey {
    StateKey::runtime(LINES_WINDOW, None, id)
}

/// The key of the actions the host publishes as unavailable now: what a view that drew a
/// control reads, so it runs again when the host says one can run where it could not, or the
/// other way ([`crate::Runtime::set_unavailable_actions`]).
#[must_use]
pub fn unavailable_key() -> StateKey {
    StateKey::runtime(UNAVAILABLE_WINDOW, None, "actions")
}

/// The id the call service names the call held on `target` by: the item's own id, or the
/// document's for a resource that is no item.
#[must_use]
pub fn call_place(target: &ResourceRef) -> String {
    target
        .item
        .as_ref()
        .map_or_else(|| target.doc.clone(), ToString::to_string)
}

/// The seen mark a slot holds ([`crate::Runtime::set_seen`]): `.some((change, at))`.
fn mark_of(held: Option<&Value>) -> Option<SeenMark> {
    let Some(Value::Opt(Some(mark))) = held else {
        return None;
    };
    match &**mark {
        Value::Tuple(fields) => match fields.as_slice() {
            [Value::Text(change), Value::Text(at)] => Some(SeenMark {
                change: change.clone(),
                at: at.clone(),
            }),
            _ => None,
        },
        _ => None,
    }
}

/// What decides whether an action can take an item now, or apply to it where a view offers it.
#[derive(Clone, Copy)]
enum Decides {
    /// Its `require` conditions: a menu shows it disabled, with the reason.
    Requirement,
    /// Its `applies` conditions: a menu leaves it out.
    Applies,
}

/// One action offered on a target, before it is presented.
pub(crate) struct Offered<'m> {
    pub(crate) action: &'m ActionMeta,
    /// What it is applied to: the target, or the resource holding the target and the target.
    pub(crate) args: Vec<Value>,
    /// Its parameters after those.
    pub(crate) rest: &'m [ParamMeta],
    /// Whether it is presented for the target: its own actions are, its holder's not.
    pub(crate) present: bool,
    /// The resource the invocation is made from, when it is made from one.
    pub(crate) from: Option<ResourceRef>,
    /// The group the menu folds it under, when it is not the action's own.
    pub(crate) group: Option<String>,
    /// The label the menu gives it, when it is not the action's own.
    pub(crate) label: Option<String>,
}

/// Which of the actions that make something of a target [`Core::offers_on`] offers: all of them,
/// as a menu lists them, or only those a key runs, which is all a row whose menu nobody opened
/// needs of them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Makes {
    All,
    Keyed,
}

/// Which actions of the loaded packages are offered on a resource of one type, held by one of
/// another ([`Core::offers_on`]), read once for each such pair while the same packages stay
/// loaded.
#[derive(Default)]
pub(crate) struct OfferShapes {
    /// The registry's generation they were read at ([`crate::registry::Registry::generation`]).
    generation: u64,
    /// By the target's type and its holder's.
    by_type: std::collections::HashMap<(String, Option<String>), Rc<OfferShape>>,
    /// The actions that could make something of a resource of any type: each package's create
    /// actions, by package and action, in the packages' order.
    makes: Option<Rc<[(usize, usize)]>>,
}

/// The actions offered on a resource of one type held by one of another, in a menu's order,
/// and those that could make something of one.
pub(crate) struct OfferShape {
    offered: Vec<OfferAt>,
    makes: Rc<[(usize, usize)]>,
}

/// One action offered on a target: the package of the loaded ones and the action of its
/// declarations, and whether it is its holder's, taking the holder and then the target.
#[derive(Clone, Copy)]
struct OfferAt {
    package: usize,
    action: usize,
    on_holder: bool,
}

impl OfferAt {
    fn own(package: usize, action: usize) -> Self {
        Self {
            package,
            action,
            on_holder: false,
        }
    }

    fn holder(package: usize, action: usize) -> Self {
        Self {
            package,
            action,
            on_holder: true,
        }
    }
}

/// Only actions intended for people belong in generated menus and window bars.
/// An explicit control can still supply the arguments for an agent action.
fn offered(action: &ActionMeta) -> bool {
    !action.scenario
        && !action.platform_applies()
        && action.role.as_deref() != Some("agents")
        && action.export.is_none()
}

/// Whether `action` of the package `meta` could make something of a resource, whatever its
/// type: what [`Core::make_offer`] asks of the action alone. It makes a type of its package that
/// has a title, and puts it in one of the package's roots.
fn could_make(meta: &Meta, action: &ActionMeta) -> bool {
    let Some(result) = action.result.as_deref() else {
        return false;
    };
    let Ok(crate::meta::Ty::Record(made)) = crate::meta::parse_ty(result, &meta.app) else {
        return false;
    };
    let Some(ty) = meta.types.iter().find(|ty| ty.name == made.name) else {
        return false;
    };
    ty.fields.iter().any(crate::meta::FieldMeta::holds_text)
        && action.params.first().is_some_and(|param| {
            meta.roots
                .iter()
                .any(|root| names_type(meta, &param.ty, root))
        })
}

/// What a make offer is made from: the title the made resource starts with, and the type the
/// target is, which a parameter of the action may take.
struct Source {
    title: String,
    app: String,
    name: String,
}

impl Source {
    /// Whether the type `ty`, written in the package `app`, is the type of this source.
    fn names_param(&self, ty: &str, app: &str) -> bool {
        let named = |key: &crate::meta::TypeKey| key.app == self.app && key.name == self.name;
        match crate::meta::parse_ty(ty, app) {
            Ok(crate::meta::Ty::Record(key)) => named(&key),
            Ok(crate::meta::Ty::Union(keys)) => keys.iter().any(named),
            _ => false,
        }
    }
}

/// The longest run of a conversation's unread messages a count reads: one page of them, so a
/// workspace nobody has read is not read message by message for a badge. A conversation holding
/// more unread than this says the page it read, its mentions and its unread count alike.
const UNREAD_SCAN: usize = 64;

/// A suggestion's opening words when the host has no locale string for them.
const SAYS_FALLBACK: &str = "{name} suggests:";

impl Core {
    /// `delivery(r)` of the document `doc`: how its last outside effect stands, as the host
    /// last said; a view that read it runs again when that moves.
    fn delivery_of(&self, doc: &str) -> Value {
        let key = delivery_key(doc);
        let (value, generation) = {
            let states = self.view_states.borrow();
            (
                states
                    .get(&key)
                    .cloned()
                    .map_or_else(Value::none, Value::some),
                states.generation(&key),
            )
        };
        self.note_state_read(key, generation, &value);
        value
    }

    /// `reach(r)`: how far this device's own changes of `at` have gone, as `host.Reach`. Of an
    /// item, the changes its versions name; of a whole record, every change of it. The record's
    /// sync says when an answer moves it, as it says another device's write: a view that read it
    /// runs again then. A resource of an app this runtime does not run is read where that app
    /// runs, and reads as reached here.
    fn reach_of(&self, at: &ResourceRef) -> HResult<Value> {
        let state = if crate::foreign::is_foreign(at) {
            "reached"
        } else {
            let reach = self.store.borrow().reach(&at.doc);
            self.read_versions_of(at);
            if at.item.is_none() {
                reach.state()
            } else {
                let versions = self
                    .store
                    .borrow()
                    .versions(at)
                    .map_err(|error| crate::engine::HostFail::Trap(error.to_string()))?;
                reach.state_of(versions.iter().map(|version| version.change.as_str()))
            }
        };
        Ok(Value::Tuple(vec![Value::Text(state.to_owned())]))
    }

    /// The list the host keeps under `key` for the views (empty while it said none); a view that
    /// read it runs again when it moves.
    fn host_list(&self, key: StateKey) -> Value {
        let (value, generation) = {
            let states = self.view_states.borrow();
            (
                states.get(&key).cloned().unwrap_or(Value::List(Vec::new())),
                states.generation(&key),
            )
        };
        self.note_state_read(key, generation, &value);
        value
    }

    pub(crate) fn platform_import(
        &self,
        imp: crate::abi::Imp,
        a: &Args<'_>,
    ) -> HResult<Option<Wasm>> {
        use crate::abi::Imp;
        match imp {
            Imp::EventValue => self.ret_h(Value::Event),
            Imp::EventPart => self.ret_h(Value::EventPart(usize::try_from(a.h(0)?).unwrap_or(0))),
            Imp::EventPress => self.ret_h(Value::EventPress),
            Imp::Actions => self.actions_import(a),
            Imp::Delivery | Imp::Reach | Imp::Lenses => self.relation_import(imp, a),
            Imp::Spots => {
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.host_list(spot_key(&target.target.id_string()));
                self.ret_h(value)
            }
            Imp::Invoked => self.invoked_import(a),
            Imp::LinesRun => {
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.host_list(lines_key(&call_place(&target.target)));
                self.ret_h(value)
            }
            Imp::CallMembers => {
                self.calls_read.set(true);
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.host_list(call_key(&call_place(&target.target)));
                self.ret_h(value)
            }
            Imp::CallInputs => {
                self.calls_read.set(true);
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.host_list(call_inputs_key(&call_place(&target.target)));
                self.ret_h(value)
            }
            Imp::VersionChange => {
                let value = self.val(a.h(0)?)?;
                let Value::Tuple(items) = value else {
                    return crate::core::trap("change_of takes a version");
                };
                let Some(Value::Text(change)) = items.last() else {
                    return crate::core::trap("that version names no change");
                };
                self.ret_h(Value::Text(change.clone()))
            }
            Imp::Versions
            | Imp::VersionEnd
            | Imp::FieldChanged
            | Imp::RunChanges
            | Imp::Unseen
            | Imp::Steps
            | Imp::ReviewRestore
            | Imp::HistoryCoverage
            | Imp::VersionGap => {
                let value = self.versions_import(imp, a)?;
                self.ret_h(value)
            }
            Imp::Ranked => {
                let value = self.ranked_import(a)?;
                self.ret_h(value)
            }
            Imp::Links => {
                let value = self.links_import(a)?;
                self.ret_h(value)
            }
            Imp::Unreadable => {
                let value = self.unreadable_import(a)?;
                self.ret_h(value)
            }
            Imp::Mentions => self.mentions_import(a),
            Imp::FirstUnseen => self.first_unseen_import(a),
            Imp::SeenBy => self.seen_by_import(a),
            Imp::MetaOf => self.meta_of_import(a),
            Imp::EntryParts => self.entry_import(imp, a),
            Imp::Phrase | Imp::Word => {
                let id = self.text(a.h(0)?)?;
                let args = match self.val(a.h(1)?)? {
                    Value::List(items) => items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Tuple(pair) => match pair.as_slice() {
                                [Value::Text(name), Value::Text(value)] => {
                                    Some((name.clone(), value.clone()))
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                // A phrase is the platform's, known by its id. A view's words fall back to the
                // text as the view wrote it, which its package's source catalogue says; a call
                // gives the text itself only for a key no loaded catalogue holds (the label of a
                // platform package's action).
                let source = if imp == Imp::Word {
                    let pattern = self.source_words.borrow().get(&id).cloned();
                    match pattern {
                        Some(pattern) => tilolang::messages::said(&pattern, &args),
                        None => self.text(a.h(2)?)?,
                    }
                } else {
                    id.clone()
                };
                let text = self.word_args(&id, &args, &source);
                self.ret_h(Value::Text(text))
            }
            _ => trap("not a platform import"),
        }
    }

    /// `actions(on, above:)`: the actions offered on an item, as the view shows it.
    fn actions_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let target = self.ref_arg(a.h(0)?)?;
        // Where the view shows the item: the item just above it in its group, which the actions
        // offered get as their place, never one read in storage order.
        let above = self.val(a.h(1)?)?;
        let offered = self.actions_on(&target, &above)?;
        self.ret_h(Value::List(offered))
    }

    /// `delivery`, `reach` and `lenses`: what the device knows of an item, kept by the host.
    fn relation_import(&self, imp: crate::abi::Imp, a: &Args<'_>) -> HResult<Option<Wasm>> {
        use crate::abi::Imp;
        match imp {
            Imp::Delivery => {
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.delivery_of(&target.target.doc);
                self.ret_h(value)
            }
            Imp::Reach => {
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.reach_of(&target.target)?;
                self.ret_h(value)
            }
            Imp::Lenses => {
                let target = self.ref_arg(a.h(0)?)?;
                let value = self.host_list(lens_key(&target.target.id_string()));
                self.ret_h(value)
            }
            _ => trap("not a platform import"),
        }
    }

    /// The record of an invocation a view asked for, by its id: the host reads it, and keeps
    /// reading it while it moves.
    fn invoked_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let id = self.text(a.h(0)?)?;
        let id = id.trim().to_owned();
        if id.is_empty() {
            return self.ret_h(Value::none());
        }
        // The host reads the record of every invocation a view asked for, and keeps
        // reading it while it moves.
        self.invoked_read.borrow_mut().insert(id.clone());
        let key = invoked_key(&id);
        let (value, generation) = {
            let states = self.view_states.borrow();
            (
                states.get(&key).cloned().unwrap_or_else(Value::none),
                states.generation(&key),
            )
        };
        self.note_state_read(key, generation, &value);
        self.ret_h(value)
    }

    /// What a type is, named or as a resource of it is.
    fn meta_of_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let target = self.val(a.h(0)?)?;
        let meta = match target {
            Value::Text(ty) => self.type_meta(&ty, None)?,
            Value::Ref(r) => self.type_meta(&r.target.ty, Some(&r))?,
            other => {
                return trap(format!(
                    "meta: expected a resource or a type, got {}",
                    other.kind_name()
                ));
            }
        };
        self.ret_h(meta)
    }

    /// `mentions(c, field, Message)`: how many of `c`'s items name the person looking,
    /// that they have not seen: a channel's mention count, next to its unread count.
    fn mentions_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let coll = self.ref_arg(a.h(0)?)?;
        let field = self.text(a.h(1)?)?;
        let item = self.text(a.h(2)?)?;
        let person = self.looking()?;
        let count = self
            .mentions_of(&person, &coll.target, &field, &item)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        self.read_versions_of(&coll.target);
        self.note_seen_read(&person, &coll.target.id_string());
        crate::core::ret_i64(i64::try_from(count).unwrap_or(i64::MAX))
    }

    /// `first_unseen(c, field, Message)`: where the first unread item of `c`'s
    /// collection begins, read by the frame running, so the view runs again when it
    /// moves.
    fn first_unseen_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let coll = self.ref_arg(a.h(0)?)?;
        let field = self.text(a.h(1)?)?;
        let item = self.text(a.h(2)?)?;
        // What another app's person has not seen is read where that app runs, and comes here in
        // its reading, which the view runs again on when it moves.
        if crate::foreign::is_foreign(&coll.target) {
            self.note_reading(crate::foreign::reading_key(&coll.target));
            let unseen = self.foreign.borrow_mut().unseen(&coll.target)?;
            let first = unseen
                .as_ref()
                .and_then(|unseen| unseen.get("first"))
                .and_then(serde_json::Value::as_str)
                .map(|id| Value::some(Value::resource(&coll.target.item(id, item.clone()))));
            return self.ret_h(first.unwrap_or_else(Value::none));
        }
        let person = self.looking()?;
        let found = self
            .first_unseen_of(&person, &coll.target, &field, &item)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        // The view read what the answer is made of: `c`'s own versions (which move
        // when an item is posted) and the person's seen mark and reviewed runs (which
        // move when they read on).
        self.read_versions_of(&coll.target);
        self.note_seen_read(&person, &coll.target.id_string());
        let value = found.map_or_else(Value::none, |id| {
            let at = coll.target.item(&id, item);
            Value::some(Value::resource(&at))
        });
        self.ret_h(value)
    }

    /// A `host.Version` built from the `$created` / `$updated` metadata carried in another app's
    /// reading (`Foreign::version_end`): same tuple shape as [`Self::act_value`], so views over a
    /// foreign resource read `created(r)?.who`, `.owner`, `.at`, `.actor`, `.mine` and `.from`
    /// identically to views inside the owning app.
    fn foreign_version_value(
        &self,
        v: crate::foreign::ForeignVersion,
        of: &ResourceRef,
        last: bool,
    ) -> Value {
        let looking = self.looking_now();
        let mine = looking.as_ref() == Some(&v.who);
        let actor = self.actor(&v.who, mine);
        let kind = if last { "edited" } else { "created" };
        let did = if last {
            String::new()
        } else {
            self.word("tilolang-did-created", "created it")
        };
        Value::Tuple(vec![
            Value::Actor(v.who),
            Value::Text(v.at),
            Value::Text(String::new()),
            Value::Opt(None),
            Value::Text(kind.to_owned()),
            Value::List(Vec::new()),
            Value::resource(of),
            Value::Opt(v.from.as_ref().map(|from| Box::new(Value::resource(from)))),
            Value::Bool(mine),
            Value::Text(actor),
            Value::Text(did),
            Value::Opt(None),
            Value::List(Vec::new()),
            Value::Text(String::new()),
            Value::Int(1),
            Value::Actor(v.owner),
            Value::Text(String::new()),
            Value::Text(String::new()),
            Value::Text(String::new()),
            Value::Text(String::new()),
        ])
    }

    /// A version of `of` as a `host.Version`: who, when, what, the run, its kind, the
    /// fields it changed by name, the resource, what its action says it does, what it did, its
    /// icon, each field it changed with what it held before and after, and how many items the
    /// change was made over; then the id of the action that made it and of its change, which
    /// code compares rather than reads (`tilolang::host::action_id_at`).
    fn version_value(&self, v: crate::store::Version, of: &ResourceRef) -> HResult<Value> {
        self.act_value(v, of, None)
    }

    /// [`Self::version_value`] of the last of a run of changes that are one act (the keystrokes
    /// of one burst of typing), the run opening with the change `since`: what each field held
    /// before the run and holds after it, so one entry says what the act did as a whole.
    fn act_value(
        &self,
        v: crate::store::Version,
        of: &ResourceRef,
        since: Option<&str>,
    ) -> HResult<Value> {
        let run = v.run.as_ref().map(|run| Box::new(run_value(run)));
        let info = self.type_of_ref(&of.ty).ok().map(|(_, info)| info);
        let named: Vec<String> = v
            .fields
            .iter()
            .map(|id| {
                info.as_ref()
                    .and_then(|info| info.field(id))
                    .map_or_else(|| id.clone(), |f| f.name.clone())
            })
            .collect();
        let fields = named.iter().cloned().map(Value::Text).collect();
        let declared = self
            .registry
            .borrow()
            .action_package(&v.action)
            .and_then(|pkg| pkg.action(&v.action).cloned());
        // What it did, in the words a sentence goes on with after who did it: the app's own
        // words for the action (`did:`) where it declares them, else what the change itself
        // says (`self.changes_value`), and for one that made or removed the resource, that.
        // Read through the catalogue, so a translation says it in the reader's language.
        let declared_did = self.declared_did(&v, 1);
        let did = match v.kind {
            // A mark stands under the record's own title, so it says "created it"; the history
            // line (`line`) names what was made.
            crate::store::VersionKind::Created if declared_did.is_empty() => {
                self.word("tilolang-did-created", "created it")
            }
            crate::store::VersionKind::Removed if declared_did.is_empty() => {
                self.word("tilolang-did-removed", "removed it")
            }
            _ => declared_did,
        };
        let icon = declared
            .as_ref()
            .and_then(|a| a.icon.clone())
            .map(|icon| Box::new(Value::Text(icon)));
        let who = self.made_by(&v, of);
        let owner = self.owner(&v, of);
        let looking = self.looking_now();
        let mine = v.run.is_none() && looking.as_ref() == Some(&who);
        let actor = self.actor(&who, mine);
        // Who proposed the action the person accepted, by the name the workspace calls them.
        let suggested = v.suggested_by.as_ref().map_or_else(String::new, |who| {
            self.unnamed(who).unwrap_or_else(|| UNKNOWN_NAME.to_owned())
        });
        let changes = match &info {
            Some(info) => self.changes_value((&v, since), of, info, looking.as_ref())?,
            None => Vec::new(),
        };
        // The one sentence it reads as, wherever it is told: what a history entry says, and what
        // a mark of the change says with who made it.
        let line = self.line_of(&v, of, &changes);
        Ok(Value::Tuple(vec![
            Value::Actor(who),
            Value::Text(v.at),
            Value::Text(self.action_label(&v.action)),
            Value::Opt(run),
            Value::Text(v.kind.word().to_owned()),
            Value::List(fields),
            Value::resource(of),
            Value::Opt(v.from.as_ref().map(|from| Box::new(Value::resource(from)))),
            Value::Bool(mine),
            Value::Text(actor),
            Value::Text(did),
            Value::Opt(icon),
            Value::List(changes),
            Value::Text(suggested),
            // How many items it changed, read by name; the action and the change it names
            // stand after the fields code reads by name (`host::action_id_at`).
            Value::Int(i64::from(v.count)),
            Value::Actor(owner),
            Value::Text(line),
            Value::Text(v.named.clone().unwrap_or_default()),
            Value::Text(v.action),
            Value::Text(v.change),
        ]))
    }

    /// The words the action that made `v` declares it does (`did:`), read through the
    /// catalogue, or empty where it declares none. `count` is how many changes the words speak
    /// of: an action whose words say how many ("wrote 7 messages") reads its catalogue with it.
    /// Words that name an argument or pick by one read the change's own
    /// ([`crate::did::did_args`]).
    fn declared_did(&self, v: &crate::store::Version, count: usize) -> String {
        let Some(pkg) = self.registry.borrow().action_package(&v.action) else {
            return String::new();
        };
        let Some(action) = pkg.action(&v.action) else {
            return String::new();
        };
        let Some(source) = &action.did else {
            return String::new();
        };
        let key = format!("{}.did", tilolang::messages::key_of(&action.id));
        let mut args = vec![("count".to_owned(), count.to_string())];
        let mut source = source.clone();
        for (name, value) in crate::did::did_args(&pkg.meta, action, &v.args) {
            let said = match value {
                serde_json::Value::String(text) => text,
                other => other.to_string(),
            };
            source = source.replace(&format!("{{{name}}}"), &said);
            args.push((name, said));
        }
        self.word_args(&key, &args, &source)
    }

    /// The words a step of `versions` says its changes with, where every change it folds is the
    /// same action's and that action's words say how many ("wrote 7 messages"): the sentence a
    /// history entry and a catch-up row read in place of the newest change's words and a count
    /// beside them. `None` where the step reads its newest change's words, with how many changes
    /// it folds said beside them.
    pub(crate) fn counted_said(
        &self,
        versions: &[crate::store::Version],
        changes: usize,
    ) -> Option<String> {
        if changes < 2 {
            return None;
        }
        let newest = versions.last()?;
        if !versions.iter().all(|v| v.action == newest.action) {
            return None;
        }
        let one = self.declared_did(newest, 1);
        let many = self.declared_did(newest, changes);
        (!one.is_empty() && many != one).then_some(many)
    }

    /// What a version of `of` did, as one line of text: the sentence history says of it
    /// (`std.version_said`), its values as their types show them in a phrase. A row says it
    /// under its title, and a step of a catch-up popover reads it, so what a person reads is
    /// worded once wherever it stands.
    pub(crate) fn version_line(
        &self,
        v: &crate::store::Version,
        of: &ResourceRef,
        viewer: &Actor,
    ) -> String {
        let told = v.count > 1
            || v.kind != crate::store::VersionKind::Changed
            || !self.declared_did(v, 1).is_empty();
        let changes = match self.type_of_ref(&of.ty).ok().map(|(_, info)| info) {
            Some(info) if !told => self
                .changes_value((v, None), of, &info, Some(viewer))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        self.line_of(v, of, &changes)
    }

    /// [`Self::version_line`] of `v`, the fields it changed read already (`changes`, each a
    /// `host.Change`): the one sentence a history entry, a title bar's mark and a row's mark say
    /// it with, so the three never read apart.
    fn line_of(&self, v: &crate::store::Version, of: &ResourceRef, changes: &[Value]) -> String {
        if v.count > 1 {
            // The items' name in the reader's language, from the type's own catalogue: never an
            // English plural inside a sentence of another language.
            let kind = self
                .item_nouns(&of.ty)
                .map_or_else(String::new, |(_, many)| many);
            return self.word_args(
                "tilolang-did-many",
                &[
                    ("count".to_owned(), v.count.to_string()),
                    ("kind".to_owned(), kind),
                ],
                "changed { $count }",
            );
        }
        // A version a person named says so: a checkpoint names the version it stands at, and
        // its own change holds no field of the record to read.
        if v.named.is_some() {
            return self.word("tilolang-did-checkpoint", "named this version");
        }
        let declared = self.declared_did(v, 1);
        if !declared.is_empty() {
            return declared;
        }
        // A restore says so: the change it wrote is the field edit it made, and History would read
        // it by that edit's verb. The person who restored it is said either way.
        if v.action == crate::store::RESTORE_ACTION {
            return self.word("tilolang-did-restored", "restored it");
        }
        match v.kind {
            crate::store::VersionKind::Created => return self.created_words(of),
            crate::store::VersionKind::Removed => {
                return self.word("tilolang-did-removed", "removed it");
            }
            crate::store::VersionKind::Changed => {}
        }
        let parts: Vec<&[Value]> = changes
            .iter()
            .filter_map(|change| match change {
                Value::Tuple(parts) => Some(parts.as_slice()),
                _ => None,
            })
            .collect();
        // More than a sentence reads well: the first two fields it changed, then how many more
        // stand under the entry for the person to open.
        if parts.len() > 3 {
            let name = |at: usize| {
                parts
                    .get(at)
                    .and_then(|parts| parts.first())
                    .and_then(Value::as_text)
                    .map(field_of_sentence)
                    .unwrap_or_default()
            };
            let names = format!("{}, {}", name(0), name(1));
            let count = parts.len().saturating_sub(2).to_string();
            return self.word_args(
                "tilolang-did-changed-list",
                &[("names".to_owned(), names), ("count".to_owned(), count)],
                "changed { $names } and { $count } more",
            );
        }
        let said: Vec<String> = parts
            .iter()
            .filter_map(|parts| {
                let words = parts.get(4).and_then(Value::as_text)?.to_owned();
                let held = match parts.get(5).and_then(Value::as_text) {
                    Some("after") => parts.get(3),
                    Some("before") => parts.get(2),
                    _ => None,
                };
                Some(held.map_or_else(
                    || words.clone(),
                    |held| format!("{words} {}", self.said(held)),
                ))
            })
            .collect();
        if said.is_empty() {
            self.action_label(&v.action)
        } else {
            said.join(" ")
        }
    }

    /// What making `of` reads as: the thing it made, by the title its page shows
    /// ("created Design review"), or that it made it, where it has no title yet.
    fn created_words(&self, of: &ResourceRef) -> String {
        match self.program_title(of) {
            Some(title) if !title.trim().is_empty() => self.word_args(
                "tilolang-did-created-record",
                &[("title".to_owned(), title.clone())],
                &format!("created {title}"),
            ),
            _ => self.word("tilolang-did-created", "created it"),
        }
    }

    /// What suggesting `action` with `args` would change, in the words history says a change
    /// with ([`crate::did`]): one line per argument it names, over the field of its type
    /// ("set the due date to Saturday", "assigned it to Bo"), holding the value the type
    /// shows it as when the words speak of one. A parameter that names no value says nothing.
    pub(crate) fn proposal_lines(&self, action: &str, args: &[Value]) -> Vec<Says> {
        let params = {
            let reg = self.registry.borrow();
            let pkg = reg.action_package(action);
            match pkg.and_then(|pkg| {
                pkg.action(action)
                    .map(|a| (pkg.meta.app.clone(), a.params.clone()))
            }) {
                Some(found) => found,
                None => return Vec::new(),
            }
        };
        let (app, params) = params;
        let looking = self.looking_now();
        let mut out = Vec::new();
        for (param, arg) in params.iter().zip(args) {
            if matches!(arg, Value::Unit | Value::Opt(None)) {
                continue;
            }
            let Ok(ty) = crate::meta::parse_ty(&param.ty, &app) else {
                continue;
            };
            // The resource an action is about is where the change goes, not what it changes:
            // the sentences say the values suggested for it.
            if holds_resource(&ty) {
                continue;
            }
            let field = crate::registry::FieldInfo {
                id: param.name.clone(),
                name: param.name.clone(),
                ty: ty.clone(),
                kind: crate::meta::FieldKind::Register,
                default: None,
                secret: false,
                register: false,
                label: None,
            };
            let named = field_of_sentence(&param.name);
            // A suggestion is read against nothing: as a change that sets the value.
            let nothing = self
                .change_shown(&ty, &Value::none(), looking.as_ref())
                .unwrap_or_else(|_| Value::none());
            let verbs = crate::did::said(&field, &named, &nothing, arg);
            let fills: Vec<(String, String)> = verbs
                .field
                .iter()
                .map(|name| ("field".to_owned(), name.clone()))
                .collect();
            let source = match &verbs.field {
                Some(name) => verbs.source.replace("{ $field }", name),
                None => verbs.source.to_owned(),
            };
            let voices = self.word_args(verbs.key, &fills, &source);
            let value = match verbs.shows {
                crate::did::Shows::After => self.change_shown(&ty, arg, looking.as_ref()).ok(),
                _ => None,
            };
            out.push(Says {
                words: voices,
                value,
            });
        }
        out
    }

    /// `proposal_note(r)`: what waits on `r` for a person's yes, as one line of text — who
    /// suggested it and each suggestion's arguments in the words a change to them reads with,
    /// their values as the person reads them, or the action's name when they say nothing; empty
    /// when nothing waits.
    pub(crate) fn proposal_note(&self, r: i32) -> HResult<Value> {
        let target = self.ref_arg(r)?;
        let mut says: Vec<String> = Vec::new();
        for (_, rec) in self.proposals_of(&target.target) {
            let mut lines: Vec<String> = self
                .proposal_lines(&rec.action, &rec.arguments().unwrap_or_default())
                .into_iter()
                .map(|line| match line.value {
                    Some(value) => format!("{} {}", line.words, self.said(&value)),
                    None => line.words,
                })
                .collect();
            if lines.is_empty() {
                lines.push(self.action_label(&rec.action));
            }
            let name = self.name_of(&rec.author);
            let said = self.word_args(
                "tilolang-suggestion-says",
                &[("name".to_owned(), name)],
                SAYS_FALLBACK,
            );
            says.push(format!("{said} {}", lines.join(", ")));
        }
        if says.is_empty() {
            return Ok(Value::text(""));
        }
        Ok(Value::text(says.join("; ")))
    }

    /// What the workspace calls `who`, as a sentence names them: the person looking as the
    /// platform's word for them, anyone else by their name.
    pub(crate) fn name_of(&self, who: &Actor) -> String {
        let mine = self.looking_now().as_ref() == Some(who);
        self.actor(who, mine)
    }

    /// Whose what the version `v` of `of` made is ([`crate::store::Version::whose`]): the
    /// person a record its type says its author reads is read by. Whoever made it where it is no
    /// person's, as [`Core::made_by`] names them.
    pub(crate) fn whose(&self, v: &crate::store::Version, of: &ResourceRef) -> Actor {
        v.whose().unwrap_or_else(|| self.made_by(v, of))
    }

    /// Whose what the version `v` of `of` made is to a check of who may change it: whoever made
    /// it ([`Core::made_by`]), except that a Shortcut's run writes for its person, and an app's
    /// own process writes a record only its author reads for the person it is for (a draft made
    /// as a conversation opens), so what either made for someone is theirs. The run and the app
    /// own nothing they wrote, and an agent owns what it wrote, as history names them all.
    pub(crate) fn owner(&self, v: &crate::store::Version, of: &ResourceRef) -> Actor {
        match (&v.who, v.acted_for.as_deref()) {
            (Some(Actor::Automation(_) | Actor::App(_)), Some(person)) => {
                Actor::from(crate::ids::MemberId::person(person))
            }
            _ => self.made_by(v, of),
        }
    }

    /// Who made the version `v` of `of`: its actor, or for a change the platform made that
    /// names no one, the app whose resource it is.
    pub(crate) fn made_by(&self, v: &crate::store::Version, of: &ResourceRef) -> Actor {
        v.who.clone().unwrap_or_else(|| {
            Actor::App(
                self.type_of_ref(&of.ty)
                    .map(|(pkg, _)| AppId::from(pkg.meta.app.as_str()))
                    .unwrap_or_default(),
            )
        })
    }

    /// Each field the version `v` of `of` changed, as a `host.Change`: its name, its name in
    /// words, what it held before and after as its type shows it, and the words history says it
    /// with ([`crate::did`]), read from the change itself, or from before the change `since`
    /// where `v` ends a run of changes that are one act. None for a version that made or
    /// removed the resource, or one not committed yet. A time of day that moved with its day
    /// reads with it ("Tomorrow 9:00 AM"), not as a change of its own.
    fn changes_value(
        &self,
        (v, since): (&crate::store::Version, Option<&str>),
        of: &ResourceRef,
        info: &crate::registry::TypeInfo,
        viewer: Option<&Actor>,
    ) -> HResult<Vec<Value>> {
        if v.fields.is_empty()
            || v.change.is_empty()
            || matches!(
                v.kind,
                crate::store::VersionKind::Created | crate::store::VersionKind::Removed
            )
        {
            return Ok(Vec::new());
        }
        let specs: Vec<crate::store::FieldSpec> = v
            .fields
            .iter()
            .filter_map(|id| info.field(id))
            .filter(|f| f.kind != crate::meta::FieldKind::Collection)
            .map(|f| crate::store::FieldSpec {
                id: f.id.clone(),
                kind: f.kind,
            })
            .collect();
        let written = if specs.is_empty() {
            Vec::new()
        } else {
            self.store
                .borrow()
                .written(of, &specs, (since.unwrap_or(&v.change), &v.change))
                .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?
        };
        // Each field it wrote, with what it held before and after as its type shows it. The field
        // a record is named by reads, while empty, as every surface names the record then: the
        // words its type gives it while untitled, as the field's placeholder stands, dimmed.
        let named = info.name_field().map(|field| field.id.as_str());
        let untitled = self.untitled_words(of);
        // Each field the change wrote, with what it held before and after, and for a rich text
        // the words that changed rather than the whole text either side of them.
        let mut held: Vec<ChangedField<'_>> = Vec::with_capacity(written.len());
        for (id, before, after) in written {
            let Some(field) = info.field(&id) else {
                continue;
            };
            let words = Self::rich_words(field, &before, &after, named);
            let side = |held: crate::store::FieldValue| -> HResult<Value> {
                let value = self
                    .field_value(of, field, held, None)
                    .map_err(crate::engine::HostFail::Trap)?;
                if named == Some(field.id.as_str())
                    && matches!(&value, Value::Text(text) if text.trim().is_empty())
                {
                    return Ok(Value::Tuple(vec![
                        Value::text("placeholder"),
                        Value::Text(untitled.clone()),
                        Value::none(),
                    ]));
                }
                self.change_shown(&field.ty, &value, viewer)
            };
            held.push((field, side(before)?, side(after)?, words));
        }
        // A field the type hides is the app's own bookkeeping, not a fact its places offer: an
        // assignment keeps who gave it and when beside the person it went to, and history says
        // the person, never the bookkeeping. So a change's sentence and notes name no hidden
        // field; one that wrote only hidden fields reads as the action's own words instead.
        held.retain(|entry| !info.hidden.contains(&entry.0.id));
        // A write by an outside service's sync holds what the service last said: its register
        // fields are the service's own bookkeeping (an address, a version tag), so history names
        // none of them. What a person's own change wrote reads whole, register or not.
        let synced = v.action == crate::store::ORIGIN_ACTION;
        held.retain(|entry| !(synced && entry.0.register));
        let mut out = Vec::with_capacity(held.len());
        // A group's fields read as one fact (`group when: start, end`): the first of them the
        // change wrote stands for the group, and the rest say nothing of their own.
        let mut told: Vec<&str> = Vec::new();
        let changes = (since.unwrap_or(&v.change), v.change.as_str());
        for (field, before, after, changed) in &held {
            let one = match info.group_of(&field.id) {
                Some(group) if told.contains(&group.name.as_str()) => continue,
                Some(group) => {
                    told.push(group.name.as_str());
                    self.group_change(of, info, group, changes, viewer)?
                }
                None => self
                    .one_change(info, field, before, after, changed.as_ref(), viewer)?
                    .map(|(before, after, said, voices)| {
                        (
                            (field.name.clone(), field_label(field)),
                            before,
                            after,
                            said,
                            voices,
                        )
                    }),
            };
            if let Some(fact) = one {
                self.state(&mut out, fact);
            }
        }
        // What it put into a collection or took out of one, named: the items are resources of
        // their own, so no field of this one holds them either side.
        let collections: Vec<&crate::registry::FieldInfo> = v
            .fields
            .iter()
            .filter_map(|id| info.field(id))
            .filter(|f| f.kind == crate::meta::FieldKind::Collection)
            .filter(|f| !info.hidden.contains(&f.id))
            .collect();
        for field in collections {
            if let Some(fact) = self.collection_change(of, field, changes, viewer)? {
                self.state(&mut out, fact);
            }
        }
        Ok(out)
    }

    /// `fact` as the next `host.Change` of a version's `out`: one sentence for the whole
    /// version, who made it standing once in the version's own row and "and" going on with what
    /// a later change of it did. One version may write the same thing twice (two fields that
    /// moved to the same day): to a person that is one change, and it stands once.
    fn state(&self, out: &mut Vec<Value>, ((name, label), before, after, said, voices): Fact) {
        let and = format!("{} {voices}", self.word("tilolang-did-and", "and"));
        let stated = |change: &Value| {
            matches!(change, Value::Tuple(parts)
                if parts.get(4).and_then(Value::as_text).is_some_and(|w| w == voices || w == and))
        };
        if out.iter().any(stated) {
            return;
        }
        let words = if out.is_empty() { voices } else { and };
        out.push(Value::Tuple(vec![
            Value::Text(name),
            Value::Text(label),
            before,
            after,
            Value::Text(words),
            Value::Text(said.shows.word().to_owned()),
        ]));
    }

    /// A change of the fields of `group` between the changes `first` and `last`, as history reads
    /// it: one fact named by the group, what it was either side read whole. A group of times
    /// reads as the span they make (`Today 2:00–3:00 PM`, `Tomorrow, all day`); any other as its
    /// fields' values one after another. `None` where the group reads the same either side.
    fn group_change(
        &self,
        of: &ResourceRef,
        info: &crate::registry::TypeInfo,
        group: &tilolang::meta::GroupMeta,
        (first, last): (&str, &str),
        viewer: Option<&Actor>,
    ) -> HResult<Option<Fact>> {
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let members: Vec<&crate::registry::FieldInfo> = group
            .fields
            .iter()
            .filter_map(|id| info.field(id))
            .collect();
        let mut sides: [Vec<(&crate::registry::FieldInfo, Value)>; 2] = [Vec::new(), Vec::new()];
        for field in &members {
            let spec = crate::store::FieldSpec {
                id: field.id.clone(),
                kind: field.kind,
            };
            let (was, now) = {
                let store = self.store.borrow();
                (
                    store.read_before(of, &spec, first).map_err(trapped)?,
                    store.read_at(of, &spec, last).map_err(trapped)?,
                )
            };
            for (side, held) in sides.iter_mut().zip([was, now]) {
                let value = self
                    .field_value(of, field, held, None)
                    .map_err(crate::engine::HostFail::Trap)?;
                side.push((field, value));
            }
        }
        let [was, now] = sides;
        let named = sentence(&group.name);
        let (before, after, said) =
            if let (Some(before), Some(after)) = (span_of(&was), span_of(&now)) {
                (
                    Value::Tuple(vec![
                        Value::text("span"),
                        Value::Text(before),
                        Value::none(),
                    ]),
                    Value::Tuple(vec![Value::text("span"), Value::Text(after), Value::none()]),
                    crate::did::rescheduled(),
                )
            } else {
                let read = |side: &[(&crate::registry::FieldInfo, Value)]| -> HResult<Value> {
                    let mut said = Vec::with_capacity(side.len());
                    for (field, value) in side {
                        let shown = self.change_shown(&field.ty, value, viewer)?;
                        if !shows_nothing(&shown) {
                            said.push(self.said(&shown));
                        }
                    }
                    Ok(Value::Tuple(vec![
                        Value::text("text"),
                        Value::Text(said.join(", ")),
                        Value::none(),
                    ]))
                };
                let (before, after) = (read(&was)?, read(&now)?);
                (
                    before,
                    after,
                    crate::did::changed(&field_of_sentence(&named)),
                )
            };
        if before == after {
            return Ok(None);
        }
        let voices = self.voiced(&said, &[]);
        Ok(Some((
            (group.name.clone(), named),
            before,
            after,
            said,
            voices,
        )))
    }

    /// One field a version wrote, as history reads it: what it held either side, the words the
    /// change reads with, and those words as the reader's catalogue has them. `None` for a change
    /// that shows nothing either side: no change a person reads.
    fn one_change(
        &self,
        info: &crate::registry::TypeInfo,
        field: &crate::registry::FieldInfo,
        before: &Value,
        after: &Value,
        words: Option<&(String, String)>,
        viewer: Option<&Actor>,
    ) -> HResult<Option<(Value, Value, crate::did::Said, String)>> {
        let named = field_of_sentence(&field_label(field));
        let mut said = crate::did::renamed(info, &field.id)
            .unwrap_or_else(|| crate::did::said(field, &named, before, after));
        let (before, after) = self.change_sides(words, before, after, viewer)?;
        // A change that shows nothing either side (a value written and written back, or a part
        // this record copies as it stands) is no change a person reads.
        if shows_nothing(&before) && shows_nothing(&after) {
            return Ok(None);
        }
        // Words that go on with a value say nothing where that side shows nothing to read
        // ("moved it out of" no place it names): the field changed, and the sentence stops there
        // rather than leaving a hole.
        if said.shows != crate::did::Shows::None {
            let shown = match said.shows {
                crate::did::Shows::Before => &before,
                _ => &after,
            };
            if shows_nothing(shown) {
                said = crate::did::changed(&named);
            }
        }
        // What went into a set or came out of it is named, the way a person says it ("added
        // Friends to groups"), rather than the whole set either side.
        if let (Value::List(was), Value::List(now)) = (&before, &after) {
            let put: Vec<&Value> = now.iter().filter(|item| !was.contains(item)).collect();
            let taken: Vec<&Value> = was.iter().filter(|item| !now.contains(item)).collect();
            let what = |items: &[&Value]| {
                items
                    .iter()
                    .map(|item| self.said(item))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let named_change = match (put.is_empty(), taken.is_empty()) {
                (false, true) => Some(crate::did::added(&named, &what(&put))),
                (true, false) => Some(crate::did::removed(&named, &what(&taken))),
                _ => None,
            };
            if let Some((said, args)) = named_change {
                let voices = self.voiced(&said, &args);
                return Ok(Some((before, after, said, voices)));
            }
        }
        let voices = self.voiced(&said, &[]);
        Ok(Some((before, after, said, voices)))
    }

    /// The words `said` reads with in the reader's language, the field it names and `args`
    /// filled in.
    fn voiced(&self, said: &crate::did::Said, args: &[(String, String)]) -> String {
        let mut filled: Vec<(String, String)> = said
            .field
            .iter()
            .map(|name| ("field".to_owned(), name.clone()))
            .collect();
        filled.extend(args.iter().cloned());
        let mut source = said.source.to_owned();
        for (name, value) in &filled {
            source = source.replace(&format!("{{ ${name} }}"), value);
        }
        self.word_args(said.key, &filled, &source)
    }

    /// What a change did to the collection `field` of `of` between the changes `first` and
    /// `last`: the items it put in or took out, named by their titles ("added Sam Rivera to
    /// guests"), or, where it changed one of them in place, that it changed the collection.
    fn collection_change(
        &self,
        of: &ResourceRef,
        field: &crate::registry::FieldInfo,
        (first, last): (&str, &str),
        viewer: Option<&Actor>,
    ) -> HResult<Option<Fact>> {
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let spec = crate::store::FieldSpec {
            id: field.id.clone(),
            kind: field.kind,
        };
        // What it held before the first change: what it held at the change before it, and
        // nothing before the change that made the resource.
        let before_first = {
            let store = self.store.borrow();
            let versions = store.versions(of).map_err(trapped)?;
            versions
                .iter()
                .position(|v| v.change == first)
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| versions.get(at))
                .map(|v| v.change.clone())
        };
        let items = |held: crate::store::FieldValue| -> HResult<Vec<Value>> {
            let value = self
                .field_value(of, field, held, None)
                .map_err(crate::engine::HostFail::Trap)?;
            Ok(if let Value::List(items) = value {
                items
            } else {
                Vec::new()
            })
        };
        let was = match &before_first {
            Some(change) => {
                let held = self.store.borrow().read_at(of, &spec, change);
                items(held.map_err(trapped)?)?
            }
            None => Vec::new(),
        };
        let held = self.store.borrow().read_at(of, &spec, last);
        let now = items(held.map_err(trapped)?)?;
        let item_ty = match &field.ty {
            tilolang::types::Ty::Collection(inner) => inner.as_ref().clone(),
            other => other.clone(),
        };
        // An item reads by its title; one whose title cannot be read any more reads as nothing,
        // and the change is then told as one of the collection.
        let titles = |items: &[&Value]| -> String {
            items
                .iter()
                .filter_map(|item| self.change_shown(&item_ty, item, viewer).ok())
                .map(|shown| self.said(&shown))
                .filter(|title| !title.trim().is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let put: Vec<&Value> = now.iter().filter(|item| !was.contains(item)).collect();
        let taken: Vec<&Value> = was.iter().filter(|item| !now.contains(item)).collect();
        let named = field_of_sentence(&field_label(field));
        let (said, args) = match (put.is_empty(), taken.is_empty()) {
            (false, true) if !titles(&put).is_empty() => crate::did::added(&named, &titles(&put)),
            (true, false) if !titles(&taken).is_empty() => {
                crate::did::removed(&named, &titles(&taken))
            }
            _ => {
                let mut said = crate::did::changed(&named);
                said.shows = crate::did::Shows::Words;
                (said, Vec::new())
            }
        };
        let voices = self.voiced(&said, &args);
        let nothing = Value::Tuple(vec![Value::text("none"), Value::Unit, Value::none()]);
        Ok(Some((
            (field.name.clone(), field_label(field)),
            nothing.clone(),
            nothing,
            said,
            voices,
        )))
    }

    /// The words a change of the rich text `field` took away and put there; `None` for a field
    /// of another kind, and for the field that names the resource, whose empty value reads as
    /// its placeholder rather than as a change of text.
    fn rich_words(
        field: &crate::registry::FieldInfo,
        before: &crate::store::FieldValue,
        after: &crate::store::FieldValue,
        named: Option<&str>,
    ) -> Option<(String, String)> {
        match (before, after) {
            (crate::store::FieldValue::Rich(was), crate::store::FieldValue::Rich(now))
                if field.kind == crate::meta::FieldKind::RichText
                    && named != Some(field.id.as_str()) =>
            {
                Some(now.changed_words(was))
            }
            _ => None,
        }
    }

    /// What one field of a change shows as either side of its arrow: a rich text as the words
    /// that changed (`words`), so a long body reads as what a person did to it and not as the
    /// body; any other field as its type shows it.
    fn change_sides(
        &self,
        words: Option<&(String, String)>,
        before: &Value,
        after: &Value,
        viewer: Option<&Actor>,
    ) -> HResult<(Value, Value)> {
        match words {
            Some((removed, added)) => Ok((
                self.change_shown(
                    &tilolang::types::Ty::Text,
                    &Value::text(removed.as_str()),
                    viewer,
                )?,
                self.change_shown(
                    &tilolang::types::Ty::Text,
                    &Value::text(added.as_str()),
                    viewer,
                )?,
            )),
            None => Ok((before.clone(), after.clone())),
        }
    }

    /// The platform's words for `key`, in the reader's language; `source` where no catalogue
    /// holds it.
    pub(crate) fn word(&self, key: &str, source: &str) -> String {
        self.word_args(key, &[], source)
    }

    /// [`Self::word`] with the `args` a count or a name goes in. A view that shows a word shows
    /// something only the window knows ([`Self::read_person`]): a window that speaks another
    /// language runs again the boundaries that show one, and no others.
    pub(crate) fn word_args(&self, key: &str, args: &[(String, String)], source: &str) -> String {
        self.read_person();
        self.words.borrow().word(key, args, source)
    }

    /// Who made a version, as a sentence names them: the person looking as the platform's word
    /// for them, anyone else by the name the avatar beside it shows.
    pub(crate) fn actor(&self, who: &Actor, mine: bool) -> String {
        if mine {
            return self.word("tilolang-you", "You");
        }
        self.named(who).unwrap_or_else(|| UNKNOWN_NAME.to_owned())
    }

    /// What several people are called, as a sentence names them: "Bo", "Bo and Scout", "Bo, Scout
    /// and Kit", and past three "Bo, Scout and 3 others" — the faces beside them count the rest.
    pub(crate) fn names(&self, people: &[String]) -> String {
        let args = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        let first = people.first().cloned().unwrap_or_default();
        let second = people.get(1).cloned().unwrap_or_default();
        match people.len() {
            0 | 1 => first,
            2 => self.word_args(
                "tilolang-names-two",
                &args(&[("first", &first), ("second", &second)]),
                &format!("{first} and {second}"),
            ),
            3 => {
                let third = people.get(2).cloned().unwrap_or_default();
                self.word_args(
                    "tilolang-names-three",
                    &args(&[("first", &first), ("second", &second), ("third", &third)]),
                    &format!("{first}, {second} and {third}"),
                )
            }
            more => {
                let rest = more.saturating_sub(2).to_string();
                self.word_args(
                    "tilolang-names-more",
                    &args(&[("first", &first), ("second", &second), ("count", &rest)]),
                    &format!("{first}, {second} and {rest} others"),
                )
            }
        }
    }

    /// What several people are called, as a sentence offers one of them: "Bo", "Bo or Scout",
    /// "Bo, Scout or Kit", and past three "Bo, Scout or 3 others".
    pub(crate) fn either(&self, people: &[String]) -> String {
        let args = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        let first = people.first().cloned().unwrap_or_default();
        let second = people.get(1).cloned().unwrap_or_default();
        match people.len() {
            0 | 1 => first,
            2 => self.word_args(
                "tilolang-names-or-two",
                &args(&[("first", &first), ("second", &second)]),
                &format!("{first} or {second}"),
            ),
            3 => {
                let third = people.get(2).cloned().unwrap_or_default();
                self.word_args(
                    "tilolang-names-or-three",
                    &args(&[("first", &first), ("second", &second), ("third", &third)]),
                    &format!("{first}, {second} or {third}"),
                )
            }
            more => {
                let rest = more.saturating_sub(2).to_string();
                self.word_args(
                    "tilolang-names-or-more",
                    &args(&[("first", &first), ("second", &second), ("count", &rest)]),
                    &format!("{first}, {second} or {rest} others"),
                )
            }
        }
    }

    /// What the host calls `who`, and that a view showing it read it: the window calling someone
    /// something else runs again the boundaries that show a name, and no others. `None` when the
    /// host has no name for them.
    pub(crate) fn named(&self, who: &Actor) -> Option<String> {
        self.read_person();
        self.names.borrow().as_ref().and_then(|host| host.name(who))
    }

    /// What the host calls `who`, without noting that the running view read it.
    fn unnamed(&self, who: &Actor) -> Option<String> {
        self.names.borrow().as_ref().and_then(|host| host.name(who))
    }

    /// Note that the code running shows something only the window knows, when it draws a view: a
    /// member's name, a day or a time of day in the person's formats, a word in the language
    /// their window speaks. The boundary runs again when any of them changes, and no other does.
    pub(crate) fn read_person(&self) {
        self.in_view(crate::handles::ViewState::read_person);
    }

    /// `value`, of the type `ty`, as `c.before` and `c.after` show it ([`Self::change_view`]):
    /// the kind of thing it is, what stands for it, and what goes with it (a case's icon, a
    /// person's name). A list of these for a set or a list.
    fn change_shown(
        &self,
        ty: &tilolang::types::Ty,
        value: &Value,
        viewer: Option<&Actor>,
    ) -> HResult<Value> {
        use tilolang::types::Ty;
        let one = |kind: &str, value: Value, icon: Option<String>| {
            Value::Tuple(vec![
                Value::Text(kind.to_owned()),
                value,
                Value::Opt(icon.map(|icon| Box::new(Value::Text(icon)))),
            ])
        };
        Ok(match (ty, value) {
            (Ty::Option(_), Value::Opt(None)) => one("none", Value::Unit, None),
            (Ty::Option(inner), Value::Opt(Some(held))) => {
                return self.change_shown(inner, held, viewer);
            }
            (Ty::Date, Value::Text(day)) => one("date", Value::Text(day.clone()), None),
            (Ty::Time, Value::Text(at)) => one("time", Value::Text(at.clone()), None),
            (Ty::Actor, Value::Actor(who)) => {
                // A person is named as a sentence names them: the person looking as the word
                // for them ("assigned it to you"), anyone else by their name.
                let name = if viewer == Some(who) {
                    self.word("tilolang-you-lower", "you")
                } else {
                    self.unnamed(who).unwrap_or_else(|| UNKNOWN_NAME.to_owned())
                };
                one("actor", Value::Actor(who.clone()), Some(name))
            }
            (_, Value::Bool(flag)) => one("bool", Value::Bool(*flag), None),
            (_, Value::Int(_) | Value::Float(_)) => one("number", value.clone(), None),
            (_, Value::Enum(e)) => {
                let case = self.registry.borrow().enum_meta(&e.ty).and_then(|meta| {
                    meta.variants
                        .into_iter()
                        .find(|c| c.id == e.variant || c.name == e.variant)
                });
                match case {
                    Some(case) => one("case", Value::Text(case.label), case.icon),
                    None => one("case", Value::Text(sentence(&e.variant)), None),
                }
            }
            (_, Value::Ref(r)) => {
                let title = match self.type_meta(&r.target.ty, Some(r))? {
                    Value::Tuple(fields) => fields.into_iter().next(),
                    _ => None,
                };
                one(
                    "resource",
                    title.unwrap_or_else(|| Value::Text(String::new())),
                    None,
                )
            }
            (Ty::Set(inner) | Ty::List(inner), Value::List(items)) => Value::List(
                items
                    .iter()
                    .map(|item| self.change_shown(inner, item, viewer))
                    .collect::<HResult<_>>()?,
            ),
            // A map: each entry as its key and what it holds, as people read it ("👍 Ada, Bo").
            (Ty::Map(inner), Value::List(entries)) => Value::List(
                entries
                    .iter()
                    .map(|entry| match entry {
                        Value::Tuple(pair) => match pair.as_slice() {
                            [Value::Text(key), held] => {
                                let shown = self.said(&self.change_shown(inner, held, viewer)?);
                                Ok(one("text", Value::Text(format!("{key} {shown}")), None))
                            }
                            _ => trap("a map entry is a key and its value"),
                        },
                        other => trap(format!("a map entry holds {}", other.kind_name())),
                    })
                    .collect::<HResult<_>>()?,
            ),
            // A file a change put in a field or took out: what it is called, as a person reads
            // it; where its content is, a picture beside the row tells.
            (_, Value::File(file)) => one("text", Value::Text(file.name.clone()), None),
            // A rich text a change made: its paragraphs, the runs it inserted marked and the
            // runs it deleted struck, shown by the shared rich text component.
            (_, Value::Rich(rich)) => one("rich", Value::Rich(rich.clone()), None),
            // Text that holds a day or a moment (a wall time a calendar keeps, an instant a
            // service sent) reads as a person reads a time, never as its ISO words.
            (_, Value::Text(text))
                if jiff::civil::DateTime::strptime("%Y-%m-%dT%H:%M:%S", text).is_ok() =>
            {
                one("time", Value::Text(text.clone()), None)
            }
            (_, Value::Text(text))
                if text.len() == 10 && jiff::civil::Date::strptime("%Y-%m-%d", text).is_ok() =>
            {
                one("date", Value::Text(text.clone()), None)
            }
            (_, Value::Text(text)) => one("text", Value::Text(text.clone()), None),
            (_, other) => {
                return trap(format!(
                    "a change of a field of type {ty:?} holds {}",
                    other.kind_name()
                ));
            }
        })
    }

    /// Reflection on versions: `history(r)`, `created(r)` and `updated(r)`, `changes(of:)` and
    /// `unseen(r)`.
    fn versions_import(&self, imp: crate::abi::Imp, a: &Args<'_>) -> HResult<Value> {
        use crate::abi::Imp;
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        if imp == Imp::RunChanges {
            return self.run_changes_value(a.h(0)?);
        }
        let target = self.ref_arg(a.h(0)?)?;
        let at = &target.target;
        // Which kind of history a resource keeps, and why one of its versions is not here, are
        // asked of every resource, another app's included: that is how a view says the words
        // instead of drawing an empty history.
        if imp == Imp::HistoryCoverage {
            return Ok(self.history_coverage_value(at));
        }
        if imp == Imp::VersionGap {
            return self.version_gap_value(at, a.h(1)?);
        }
        // The history of a resource of an app this runtime does not run is kept where that app
        // runs; its first and newest version stamps (`$created` / `$updated`) arrive in its
        // reading so views over foreign resources draw authors, timestamps, day dividers, and
        // embedded views identically to views inside the owning app.
        if crate::foreign::is_foreign(at) {
            if imp == Imp::ReviewRestore {
                return trap("this kind keeps no history to restore");
            }
            if imp == Imp::VersionEnd {
                let last = a.h(1)? != 0;
                let key = crate::foreign::reading_key(at);
                self.note_reading(key);
                let end = self.foreign.borrow_mut().version_end(at, last)?;
                return Ok(match end {
                    Some(v) => Value::some(self.foreign_version_value(v, at, last)),
                    None => Value::none(),
                });
            }
            return Ok(match imp {
                Imp::FieldChanged => Value::none(),
                _ => Value::List(Vec::new()),
            });
        }
        Ok(match imp {
            Imp::VersionEnd => {
                let last = a.h(1)? != 0;
                let end = self.store.borrow().version_end(at, last).map_err(trapped)?;
                self.read_versions_of(at);
                match end {
                    Some(v) => Value::some(self.version_value(v, at)?),
                    None => Value::none(),
                }
            }
            Imp::FieldChanged => {
                let field = self.text(a.h(1)?)?;
                let changed = self
                    .store
                    .borrow()
                    .field_changed(at, &field)
                    .map_err(trapped)?;
                self.read_field_of(at, &field);
                match changed {
                    Some(v) => Value::some(self.version_value(v, at)?),
                    None => Value::none(),
                }
            }
            Imp::Unseen => {
                let person = self.looking()?;
                let unseen = self.unseen_read(&person, at)?;
                Value::List(
                    unseen
                        .into_iter()
                        .map(|v| self.version_value(v, at))
                        .collect::<HResult<_>>()?,
                )
            }
            Imp::Steps => self.steps_value(at)?,
            Imp::ReviewRestore => self.review_restore_value(at, a.h(1)?)?,
            _ => {
                let versions = self.store.borrow().versions(at).map_err(trapped)?;
                self.read_versions_of(at);
                Value::List(
                    versions
                        .into_iter()
                        .map(|v| self.version_value(v, at))
                        .collect::<HResult<_>>()?,
                )
            }
        })
    }

    /// `ranked(items)`: the resources of the list held at `h`, the ones the person looking chose
    /// most often and most lately first. Each change they made to one is a choice of it, read
    /// from its history and weighed as every ranking by use weighs it ([`tilo_resource::frecency`]):
    /// a record of what the person did, never a count an app keeps. What was never chosen stays
    /// behind, and equals keep the order they came in. A view that ranks reads each history, so
    /// it ranks again when one changes.
    fn ranked_import(&self, a: &Args<'_>) -> HResult<Value> {
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let items = self.items_of(self.val(a.h(0)?)?, "ranked")?;
        let now = seconds_of(&self.now_text()?);
        let looking = self.looking_now();
        let mut weighed = Vec::with_capacity(items.len());
        for item in items {
            let weight = match &item {
                Value::Ref(r) if !crate::foreign::is_foreign(&r.target) => {
                    let at = &r.target;
                    let versions = self.store.borrow().versions(at).map_err(trapped)?;
                    self.read_versions_of(at);
                    // A choice of any record of the list can move every other: the order is
                    // read again on any change in its document.
                    self.read_versions_of(&ResourceRef::root(at.doc.clone(), String::new()));
                    let chosen: Vec<u64> = versions
                        .iter()
                        .filter(|v| looking.as_ref().is_none_or(|me| self.made_by(v, at) == *me))
                        .map(|v| seconds_of(&v.at))
                        .collect();
                    let count = u32::try_from(chosen.len()).unwrap_or(u32::MAX);
                    let last = chosen.iter().copied().max().unwrap_or_default();
                    if count == 0 {
                        0.0
                    } else {
                        tilo_resource::frecency(count, last, now)
                    }
                }
                _ => 0.0,
            };
            weighed.push((weight, item));
        }
        // Stable: equals keep the order they came in.
        weighed.sort_by(|one, other| other.0.total_cmp(&one.0));
        Ok(Value::List(
            weighed.into_iter().map(|(_, item)| item).collect(),
        ))
    }

    /// `review_restore(of, version)`: what restoring `of` to `version` (a change, a checkpoint's
    /// change, or a checkpoint's name) would change, as a `host.Review`: the version asked for,
    /// the heads of the documents it reads, pinned, and the resources that differ. It writes
    /// nothing; the review is what a person confirms.
    fn review_restore_value(&self, at: &ResourceRef, version: i32) -> HResult<Value> {
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let version = self.text(version)?;
        let review = self
            .store
            .borrow()
            .review_restore(at, &version)
            .map_err(trapped)?;
        // What it read is the resource's history, and the documents whose heads it pinned: a
        // view that reviewed it reads again when either moves.
        self.read_versions_of(at);
        self.read_versions_of(&ResourceRef::root(at.doc.clone(), String::new()));
        Ok(Value::Tuple(vec![
            Value::resource(at),
            Value::Text(version),
            Value::List(review.live.into_keys().map(Value::Text).collect()),
            Value::List(review.differing.into_iter().map(Value::Text).collect()),
        ]))
    }

    /// `history_coverage(at)`: why History cannot show this kind's versions, in the person's
    /// words, or empty when it keeps a content history ([`HistoricalSupport`]). History is
    /// simply not offered for a kind that keeps none, which a person reads as that, never as an
    /// empty list.
    fn history_coverage_value(&self, at: &ResourceRef) -> Value {
        use tilo_resource::history::{HistoricalGap, HistoricalSupport};
        let support = HistoricalSupport::of(!crate::foreign::is_foreign(at));
        if support.restorable() {
            return Value::Text(String::new());
        }
        let unsupported = self.word("tilolang-history-unsupported", "this kind keeps no history");
        Value::Text(HistoricalGap::unsupported(unsupported).reason().to_owned())
    }

    /// `version_gap(at, version)`: why this version is not here, in the person's words, or empty
    /// when the record holds it ([`HistoricalGap`]). A version is named by its change or by the
    /// name a checkpoint gave it.
    fn version_gap_value(&self, at: &ResourceRef, version: i32) -> HResult<Value> {
        use tilo_resource::history::HistoricalGap;
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let version = self.text(version)?;
        if version.is_empty() {
            return Ok(Value::Text(String::new()));
        }
        if crate::foreign::is_foreign(at) {
            let unsupported =
                self.word("tilolang-history-unsupported", "this kind keeps no history");
            return Ok(Value::Text(
                HistoricalGap::unsupported(unsupported).reason().to_owned(),
            ));
        }
        let held = self.store.borrow().versions(at).map_err(trapped)?;
        self.read_versions_of(at);
        let found = held.iter().any(|v| {
            v.change.starts_with(version.as_str()) || v.named.as_deref() == Some(version.as_str())
        });
        if found {
            return Ok(Value::Text(String::new()));
        }
        let missing = self.word(
            "tilolang-history-missing",
            "it is not in this record's history",
        );
        Ok(Value::Text(
            HistoricalGap::unavailable(missing).reason().to_owned(),
        ))
    }

    /// `steps(at)`: the changes made to a resource, newest first, each with the versions one
    /// change made together, the count of changes it folds, and where it stands among the visits
    /// history reads: whether it opens one, and whether the page ends with it. Which changes fold
    /// into one step is [`same_step`]'s, the rule every history reads.
    fn steps_value(&self, at: &crate::value::ResourceRef) -> HResult<Value> {
        let trapped = |e: crate::store::StoreError| crate::engine::HostFail::Trap(e.to_string());
        let versions = self.store.borrow().versions(at).map_err(trapped)?;
        self.read_versions_of(at);
        let mut steps: Vec<Vec<crate::store::Version>> = Vec::new();
        for v in versions {
            match steps.last_mut() {
                Some(step)
                    if step
                        .last()
                        .is_some_and(|last| same_step(&step_facts(last), &step_facts(&v))) =>
                {
                    step.push(v);
                }
                _ => steps.push(vec![v]),
            }
        }
        let mut out = Vec::with_capacity(steps.len());
        // The step above the one being built: the newest one opens a visit, and each below it
        // joins that visit when it is the same hand's a moment later. Steps say this of
        // themselves, so one entry of a history reads what it shows and nothing of the step
        // above it.
        let mut above: Option<crate::store::Version> = None;
        for step in steps.into_iter().rev() {
            let Some(last) = step.last() else {
                continue;
            };
            let made_by = self.made_by(last, at);
            let at_time = Value::Text(last.at.clone());
            let run = Value::Opt(last.run.as_ref().map(|run| Box::new(run_value(run))));
            let mine = last.run.is_none() && self.looking_now().as_ref() == Some(&made_by);
            let who = Value::Actor(made_by);
            let opens = above.as_ref().is_none_or(|above| opens_visit(above, last));
            let latest = above.is_none();
            above = Some(last.clone());
            // The acts the step folds: versions of one change are one command over many items,
            // and the changes of one gesture are the keystrokes of one burst of typing. History
            // says how many acts, lists each act once, and Undo takes each back whole.
            let acts = acts_of(&step);
            let changes = acts.len();
            // What the step did, where its changes are one action's and its words say how many:
            // the count stands in the sentence, not beside it.
            let said = self
                .counted_said(&step, changes)
                .map_or_else(|| Value::Text(String::new()), Value::Text);
            // Each act as its last change, saying what the whole act did: a burst of typing
            // reads from before its first keystroke to after its last.
            let mut versions = Vec::with_capacity(acts.len());
            for act in acts {
                let (Some(first), Some(last)) = (act.first(), act.last()) else {
                    continue;
                };
                let since = (first.change != last.change).then(|| first.change.clone());
                let mut whole = last.clone();
                // An act that made the resource made it, whatever it wrote of it after.
                if act
                    .iter()
                    .any(|v| v.kind == crate::store::VersionKind::Created)
                {
                    whole.kind = crate::store::VersionKind::Created;
                }
                for v in act {
                    for field in &v.fields {
                        if !whole.fields.contains(field) {
                            whole.fields.push(field.clone());
                        }
                    }
                }
                versions.push(self.act_value(whole, at, since.as_deref())?);
            }
            out.push(Value::Tuple(vec![
                who,
                at_time,
                run,
                Value::List(versions),
                Value::Bool(mine),
                Value::Int(i64::try_from(changes).unwrap_or(i64::MAX)),
                Value::Bool(opens),
                Value::Bool(latest),
                said,
            ]));
        }
        Ok(Value::List(out))
    }

    /// `changes(of: run)` of the `host.Run` held at `h`: every version it made, oldest
    /// first, each of the resource it is a version of.
    fn run_changes_value(&self, h: i32) -> HResult<Value> {
        let run = match self.val(h)? {
            Value::Tuple(fields) => match fields.into_iter().next() {
                Some(Value::Text(id)) => id,
                _ => return trap("changes: a run names its group first"),
            },
            other => {
                return trap(format!(
                    "changes: expected a run, got {}",
                    other.kind_name()
                ));
            }
        };
        let versions = self
            .store
            .borrow()
            .run_changes(&run)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        let mut list = Vec::with_capacity(versions.len());
        for v in versions {
            let Some(at) = ResourceRef::parse_id(&v.resource, String::new()) else {
                return trap(format!("changes: `{}` names no resource", v.resource));
            };
            // A resource the run removed has no type any more; its version is still the run's.
            let ty = match self.store.borrow().type_of(&at) {
                Ok(ty) => ty,
                Err(crate::store::StoreError::NotFound(_)) => String::new(),
                Err(error) => return trap(error.to_string()),
            };
            let at = ResourceRef { ty, ..at };
            self.read_versions_of(&at);
            list.push(self.version_value(v, &at)?);
        }
        Ok(Value::List(list))
    }

    /// Who is looking, when someone is: [`Self::looking`] in a view or an action, `None` in
    /// code no one is looking through (a function an agent's query runs).
    pub(crate) fn looking_now(&self) -> Option<Actor> {
        let frames = self.frames.borrow();
        let top = frames.deciding()?;
        match &top.kind {
            FrameKind::View(_) | FrameKind::Action(_) => {
                drop(frames);
                self.looking().ok()
            }
            _ => None,
        }
    }

    /// Who is looking: the person a view shows to, or the invoker of the action running.
    pub(crate) fn looking(&self) -> HResult<Actor> {
        let frames = self.frames.borrow();
        let Some(frame) = frames.deciding() else {
            return trap("unseen: only a view or an action has someone looking");
        };
        Ok(match &frame.kind {
            FrameKind::View(view) => view.viewer.clone(),
            FrameKind::Action(state) => state
                .invocations
                .last()
                .map_or(&state.invoker, |inv| &inv.who)
                .clone(),
            _ => return trap("unseen: only a view or an action has someone looking"),
        })
    }

    /// The app whose process `who` calls the running action through: the app the action API
    /// admitted the call from, while `who` is the action's invoker. An app acting by itself is its
    /// own. `None` for anyone else, and for a person a scenario names.
    pub(crate) fn app_of_invoker(&self, who: &Actor) -> Option<String> {
        if let Some(app) = who.app() {
            return Some(app.as_str().to_owned());
        }
        let frames = self.frames.borrow();
        let frame = frames.deciding()?;
        match &frame.kind {
            FrameKind::Action(state) if state.invocations.is_empty() && state.invoker == *who => {
                state.run.journal.app.clone()
            }
            _ => None,
        }
    }

    /// Whether `who`, the running action's invoker, calls through the program the device launched
    /// for the app's connection on behalf of the person who holds it, as the host that verified
    /// its launch attestation said. False for anyone else, and for a call that code made on.
    pub(crate) fn holds_connection(&self, who: &Actor) -> bool {
        let frames = self.frames.borrow();
        let Some(frame) = frames.deciding() else {
            return false;
        };
        match &frame.kind {
            FrameKind::Action(state) => {
                state.invocations.is_empty()
                    && state.invoker == *who
                    && state.run.journal.app.is_some()
                    && state.run.journal.holds_connection
            }
            // A requirement decided before the action runs, for the program its host verified.
            FrameKind::View(state) => {
                state.decides && state.holds_connection && state.viewer == *who
            }
            _ => false,
        }
    }

    /// `person`'s seen mark of `resource`, as the runtime holds it.
    pub(crate) fn seen_mark(&self, person: &Actor, resource: &str) -> Option<SeenMark> {
        let key = crate::seen::seen_key(person, resource);
        mark_of(self.view_states.borrow().get(&key))
    }

    /// `person`'s seen mark that covers `resource`: its own, else the mark of what it was made
    /// from and of whatever holds it, then of what those were made from or holds. Opening a
    /// conversation marks seen what its window showed (task-legibility.md §4), and what it
    /// showed is the messages in it: items are stored flat by id (convergence.md, "Items"), so
    /// the collection holding one names its holder, never the path down to it. Reading what a
    /// record was made from reads the record, as a task's page shows the comments under it.
    pub(crate) fn seen_mark_of_tree(&self, person: &Actor, at: &ResourceRef) -> Option<SeenMark> {
        let mut at = at.clone();
        // A record is made from one record and held by a few containers (a board's card, a
        // card's comment): the walk up ends either way in a few steps.
        for _ in 0..8 {
            if let Some(mark) = self.seen_mark(person, &at.id_string()) {
                return Some(mark);
            }
            let from = self
                .store
                .borrow()
                .version_end(&at, false)
                .ok()
                .flatten()
                .and_then(|made| made.from);
            at = match from {
                Some(from) => from,
                None => match self.store.borrow().container(&at) {
                    Ok(Some((holder, _))) => holder,
                    _ => return None,
                },
            };
        }
        None
    }

    /// The versions of `at` `person` has not seen.
    pub(crate) fn unseen_of(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> Result<Vec<crate::store::Version>, crate::store::StoreError> {
        let versions = self.store.borrow().versions(at)?;
        let mark = self.seen_mark_of_tree(person, at);
        let runs = self.seen_runs(person);
        Ok(crate::seen::unseen(&versions, person, mark.as_ref(), &runs))
    }

    /// A different change at the seen instant may follow the mark. Only the
    /// record's history can decide that tie. A window already reads that
    /// history for each candidate, while a row needs it only for a tie.
    pub(crate) fn may_be_unseen(
        person: &Actor,
        newest: &crate::store::Version,
        mark: Option<&SeenMark>,
        runs: &[String],
    ) -> bool {
        crate::seen::is_marked(newest, person)
            && !newest
                .run
                .as_ref()
                .is_some_and(|run| runs.contains(&run.id))
            && mark.is_none_or(|seen| {
                newest.at > seen.at || (newest.at == seen.at && newest.change != seen.change)
            })
    }

    /// Check the indexed version of a live or removed row. If the mark
    /// fell out of the log, `versions_since` applies the timestamp fallback.
    pub(crate) fn row_is_unseen(
        &self,
        person: &Actor,
        at: &ResourceRef,
        newest: &crate::store::Version,
        mark: Option<&SeenMark>,
        runs: &[String],
    ) -> Result<bool, crate::store::StoreError> {
        if !Self::may_be_unseen(person, newest, mark, runs) {
            return Ok(false);
        }
        if mark.is_some_and(|seen| seen.at == newest.at) {
            return Ok(self.store.borrow().versions_since(at, mark, 1)?.total > 0);
        }
        Ok(true)
    }

    /// The newest version of `at` `person` has not seen, if any.
    pub(crate) fn newest_unseen_of(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> Result<Option<crate::store::Version>, crate::store::StoreError> {
        let Some(newest) = self.store.borrow().newest(at)? else {
            return Ok(None);
        };
        let mark = self.seen_mark_of_tree(person, at);
        let runs = self.seen_runs(person);
        Ok(self
            .row_is_unseen(person, at, &newest, mark.as_ref(), &runs)?
            .then_some(newest))
    }

    /// The first item of `at`'s collection `field` that `person` has not seen, oldest first (a
    /// conversation's first unread message), as a transcript shows it: the first of
    /// [`Self::unread_items`], which is where its "New messages" divider stands.
    pub(crate) fn first_unseen_of(
        &self,
        person: &Actor,
        at: &ResourceRef,
        field: &str,
        item: &str,
    ) -> Result<Option<String>, crate::store::StoreError> {
        Ok(self
            .unread_items(person, at, field, item, 1)?
            .into_iter()
            .next())
    }

    /// The items of `at`'s collection `field` (of `item`) `person` has not seen, oldest first,
    /// `most` of them at most: what the divider of a transcript stands before and so what the
    /// place that opens it and the window of it count. One count, read here, however many
    /// numbers a person is shown.
    ///
    /// Read item by item from where the person read to, a page at most: an item is unseen when
    /// a version of it is newer than what the person has seen of `at` (its mark), and an item
    /// they wrote is one they saw. A channel the person is caught up with costs the page it
    /// looks through, and one they never opened costs its first page, never its whole
    /// conversation: what a person is shown is a page, so counting it reads a page. Writing a
    /// message reads nothing above it: a reply counts as neither a mark nor a reading of what
    /// came before it.
    pub(crate) fn unread_items(
        &self,
        person: &Actor,
        at: &ResourceRef,
        field: &str,
        item: &str,
        most: usize,
    ) -> Result<Vec<String>, crate::store::StoreError> {
        // How many items are looked through: one index page, which is what a listing reads to
        // place an item, and what a transcript shows in one frame.
        const PAGE: usize = 64;
        let mut unread = Vec::new();
        let store = self.store.borrow();
        let storage = self
            .record_type_of(at)
            .and_then(|info| info.field_by_id_or_name(field).map(|f| f.id.clone()));
        let Some(storage) = storage else {
            return Ok(unread);
        };
        // A record the store does not hold yet (one just made, or empty) has nothing unseen.
        let Ok(items) = store.listing(
            at,
            &crate::store::FieldSpec {
                id: storage,
                kind: crate::meta::FieldKind::Collection,
            },
        ) else {
            return Ok(unread);
        };
        let len = items.len();
        if len == 0 {
            return Ok(unread);
        }
        let runs = self.seen_runs(person);
        let mark = self.seen_mark(person, &at.id_string());
        // Where the person read to, by the log rather than by a clock: the newest item whose
        // change their mark of the channel names (a store with no channel versions names the
        // newest item it holds). It is looked for in the tail, a page deep.
        let mut read_to: Option<usize> = None;
        for index in (len.saturating_sub(PAGE)..len).rev() {
            let Some(id) = items.get(index) else {
                continue;
            };
            let versions = store.versions(&at.item(&id, item.to_owned()))?;
            if mark
                .as_ref()
                .is_some_and(|mark| versions.iter().any(|v| v.change == mark.change))
            {
                read_to = Some(index);
                break;
            }
        }
        // The first item after where they read that someone changed since, oldest first: a
        // version of theirs is one they saw, so it never makes an item unread of its own. A mark
        // that named nothing in the tail is older than the page shown from it, so the page is
        // all after it, and one who never read anything is read from the conversation's first
        // page.
        let from = match read_to {
            Some(index) => index.saturating_add(1),
            None if mark.is_some() => len.saturating_sub(PAGE),
            None => 0,
        };
        // The items looked through are the page from there, never the conversation: an unread
        // item beyond it is one the count says nothing of, as a transcript shows a page.
        let upto = len.min(from.saturating_add(PAGE));
        for index in from.min(len)..upto {
            let Some(id) = items.get(index) else {
                break;
            };
            let candidate = at.item(&id, item.to_owned());
            if store.type_of(&candidate).is_err() {
                continue;
            }
            let versions = store.versions(&candidate)?;
            // An item nothing changed is not one anyone said: nothing unseen in it.
            if versions.is_empty() {
                continue;
            }
            let seen = self.seen_mark(person, &candidate.id_string());
            let un = crate::seen::unseen(&versions, person, seen.as_ref(), &runs);
            if !un.is_empty() {
                unread.push(id.to_string());
                if unread.len() >= most {
                    break;
                }
            }
        }
        Ok(unread)
    }

    /// The type `at` is of: the one its ref names, or — for a ref that names none, as a window's
    /// does — the one the store holds the record under.
    fn record_type_of(&self, at: &ResourceRef) -> Option<Rc<crate::registry::TypeInfo>> {
        self.type_of_ref(&at.ty)
            .ok()
            .or_else(|| {
                let ty = self.store.borrow().type_of(at).ok()?;
                self.type_of_ref(&ty).ok()
            })
            .map(|(_, info)| info)
    }

    /// The collection of records `at` holds, and the type of its items: what a fact about the
    /// items of a resource reads (`first_unseen`, `mentions`), which is the list a window of it
    /// shows and a place that opens it counts. A resource holding none has no items of its own.
    pub(crate) fn item_collection_of(&self, at: &ResourceRef) -> Option<(String, String)> {
        let info = self.record_type_of(at)?;
        let field = info.fields.iter().find(|field| {
            field.kind == crate::meta::FieldKind::Collection && self.item_type(&field.ty).is_ok()
        })?;
        let item = self.item_type(&field.ty).ok()?;
        Some((field.id.clone(), item.id.clone()))
    }

    /// How many of the items `at` holds `person` has not seen, oldest first: the number a place
    /// that opens it shows on its badge and a window of it in its header, both read here. `None`
    /// for a resource that holds no collection of records: nothing of it is an item.
    pub(crate) fn unread_count_of(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> Result<Option<i64>, crate::store::StoreError> {
        let Some((field, item)) = self.item_collection_of(at) else {
            return Ok(None);
        };
        let unread = self.unread_items(person, at, &field, &item, UNREAD_SCAN)?;
        Ok(Some(i64::try_from(unread.len()).unwrap_or(i64::MAX)))
    }

    /// The members, the person looking aside, whose reading of `coll` ends at `at`: their seen
    /// mark of `coll` names the change that made `at`, so the last line they read is that one.
    ///
    /// Read from the marks the host gives of everyone's reading (`crate::Runtime::set_seen`),
    /// so a conversation shows who read to a line without counting anything: `at`'s own versions
    /// say which change it is, and each member is one slot read. A member without a mark of
    /// `coll` reads nothing of it; a mark that names another line read further.
    pub(crate) fn seen_by_of(
        &self,
        looking: &Actor,
        coll: &ResourceRef,
        at: &ResourceRef,
    ) -> Result<Vec<crate::members::Member>, crate::store::StoreError> {
        let versions = self.store.borrow().versions(at)?;
        if versions.is_empty() {
            return Ok(Vec::new());
        }
        let resource = coll.id_string();
        let mut read = Vec::new();
        for member in self.read_members() {
            let who = Actor::Member(member.id.clone());
            if who == *looking {
                continue;
            }
            // Every member's mark is read, so the view runs again when any of them reads on.
            self.note_seen_read(&who, &resource);
            let Some(mark) = self.seen_mark(&who, &resource) else {
                continue;
            };
            if versions.iter().any(|version| version.change == mark.change) {
                read.push(member);
            }
        }
        Ok(read)
    }

    /// `seen_by(c, m)`: the members whose reading of `c` ends at `m`, the person looking aside:
    /// who has read to that line. A view that reads it runs again when `m` moves or when one of
    /// them reads on.
    fn seen_by_import(&self, a: &Args<'_>) -> HResult<Option<Wasm>> {
        let coll = self.ref_arg(a.h(0)?)?;
        let at = self.ref_arg(a.h(1)?)?;
        let person = self.looking()?;
        let read = self
            .seen_by_of(&person, &coll.target, &at.target)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        // What the answer is made of: `m`'s own versions, noted as read by the answer itself.
        self.read_versions_of(&at.target);
        self.ret_h(crate::members::actors(read.iter()))
    }

    /// How many of the items of `at`'s collection `field` (of `item`) name `person` in their
    /// rich text and are not seen by them: a channel's mention count, beside its unread count.
    ///
    /// A mention is a `mention` mark whose value is the person's id
    /// ([`crate::rich::MENTION`]), as the system's mention notices read it. Only the messages
    /// the person has not seen are read — from `first_unseen` on — so a channel the person is
    /// caught up with costs one message, never its whole history. (A reference column in the
    /// index would answer it in one read; none is kept yet.)
    pub(crate) fn mentions_of(
        &self,
        person: &Actor,
        at: &ResourceRef,
        field: &str,
        item: &str,
    ) -> Result<usize, crate::store::StoreError> {
        let store = self.store.borrow();
        let storage = self
            .type_of_ref(&at.ty)
            .ok()
            .and_then(|(_, info)| info.field_by_id_or_name(field).map(|f| f.id.clone()));
        let Some(storage) = storage else {
            return Ok(0);
        };
        let Ok(items) = store.listing(
            at,
            &crate::store::FieldSpec {
                id: storage,
                kind: crate::meta::FieldKind::Collection,
            },
        ) else {
            return Ok(0);
        };
        let len = items.len();
        // From the first unread message on: the only ones that can name the person unseen.
        let from = match self.first_unseen_of(person, at, field, item)? {
            Some(id) => items.position(&id).flatten().unwrap_or(0),
            None => return Ok(0),
        };
        // The item's type, which the caller named: its rich text fields are what a mention is
        // written in.
        let Ok((_, info)) = self.type_of_ref(item) else {
            return Ok(0);
        };
        let texts: Vec<String> = info
            .fields
            .iter()
            .filter(|f| f.kind == crate::meta::FieldKind::RichText)
            .map(|f| f.id.clone())
            .collect();
        // The longest run of unread messages read for a count: a workspace nobody has read counts
        // mentions in its first page of new messages, not in every one.
        let upto = from.saturating_add(UNREAD_SCAN).min(len);
        let mut found: usize = 0;
        for index in from..upto {
            let Some(id) = items.get(index) else {
                break;
            };
            let candidate = at.item(&id, item.to_owned());
            // The item may have been removed since: it names nobody.
            if store.type_of(&candidate).is_err() {
                continue;
            }
            for field in &texts {
                let spec = crate::store::FieldSpec {
                    id: field.clone(),
                    kind: crate::meta::FieldKind::RichText,
                };
                let Ok(crate::store::FieldValue::Rich(rich)) = store.read(&candidate, &spec) else {
                    continue;
                };
                if person
                    .member_id()
                    .is_some_and(|member| rich.mentions(member))
                {
                    found = found.saturating_add(1);
                    break;
                }
            }
        }
        Ok(found)
    }

    /// The runs `person` reviewed, as the runtime holds them.
    pub(crate) fn seen_runs(&self, person: &Actor) -> Vec<String> {
        match self
            .view_states
            .borrow()
            .get(&crate::seen::runs_key(person))
        {
            Some(Value::List(runs)) => runs
                .iter()
                .filter_map(|run| run.as_text().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// [`Self::unseen_of`], read by the frame running: it runs again when the versions of
    /// `at`, the person's mark of it or the runs they reviewed move.
    pub(crate) fn unseen_read(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> HResult<Vec<crate::store::Version>> {
        for key in [
            crate::seen::seen_key(person, &at.id_string()),
            crate::seen::runs_key(person),
        ] {
            let (value, generation) = {
                let states = self.view_states.borrow();
                (
                    states.get(&key).cloned().unwrap_or_else(Value::none),
                    states.generation(&key),
                )
            };
            self.note_state_read(key, generation, &value);
        }
        self.read_versions_of(at);
        self.unseen_of(person, at)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))
    }

    /// `person` has seen every version of `at` there is now, and of what it holds when it is a
    /// container (a conversation's messages): the time they read to, which each item's version
    /// is later or earlier than. What the record's page shows as made from it (the comments
    /// under a task) is read with it, and is marked seen too. Whether any mark moved.
    pub(crate) fn mark_seen(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> Result<bool, crate::store::StoreError> {
        let mut moved = false;
        let mut pending = vec![at.clone()];
        let mut looked = std::collections::BTreeSet::new();
        while let Some(at) = pending.pop() {
            if !looked.insert(at.id_string()) {
                continue;
            }
            moved |= self.mark_one_seen(person, &at)?;
            // A record made from this one stands under it on its page: a task's comments, and
            // their replies. Reading the page reads them, as `seen_mark_of_tree` reads the
            // mark of what a record was made from when a person opens a comment.
            let linked = self.store.borrow().linked(&at)?;
            for link in linked {
                if link.how == crate::store::LinkHow::CreatedFrom {
                    pending.push(link.of);
                }
            }
        }
        Ok(moved)
    }

    /// Mark what `at` holds and its own versions seen, if the mark moves: one step of
    /// [`Self::mark_seen`], which also reads what the record's page shows as made from it.
    fn mark_one_seen(
        &self,
        person: &Actor,
        at: &ResourceRef,
    ) -> Result<bool, crate::store::StoreError> {
        let newest_item = self.newest_item_version(at);
        let resource = at.id_string();
        let versions = self.store.borrow().versions(at)?;
        // A store that keeps a version per item names the mark by the newest of what it holds;
        // one that keeps the container's own versions names it by theirs. The later of the two
        // stands: a person who read a channel has read everything in it.
        let by_container = versions.last().cloned();
        let mark = match (by_container, newest_item) {
            (Some(container), Some(item)) if item.at > container.at => SeenMark::of(&item),
            (Some(container), _) => SeenMark::of(&container),
            (None, Some(item)) => SeenMark::of(&item),
            (None, None) => return Ok(false),
        };
        if self.seen_mark(person, &resource).as_ref() == Some(&mark) {
            return Ok(false);
        }
        self.view_states.borrow_mut().set(
            crate::seen::seen_key(person, &resource),
            Value::some(Value::Tuple(vec![
                Value::Text(mark.change.clone()),
                Value::Text(mark.at.clone()),
            ])),
        );
        self.seen_writes
            .borrow_mut()
            .push(crate::seen::SeenWrite::Resource {
                person: person.clone(),
                resource,
                mark: Some(mark),
            });
        Ok(true)
    }

    /// `person` marked everything they had not seen of `resources` seen, in one move: the
    /// *Mark all seen* of a catch-up. What each mark was before is kept, so that the move can
    /// be taken back ([`Self::undo_seen`]); hands the host one write for each mark it moved.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of one of them.
    pub(crate) fn mark_all_seen(
        &self,
        person: &Actor,
        resources: &[String],
    ) -> Result<usize, crate::store::StoreError> {
        let mut before = Vec::with_capacity(resources.len());
        let mut marked: usize = 0;
        for resource in resources {
            let Some(at) = ResourceRef::parse_id(resource, String::new()) else {
                continue;
            };
            before.push((resource.clone(), self.seen_mark(person, resource)));
            if self.mark_seen(person, &at)? {
                marked = marked.saturating_add(1);
            }
        }
        *self.seen_undo.borrow_mut() = Some(crate::seen::SeenUndo {
            person: person.clone(),
            before,
        });
        Ok(marked)
    }

    /// Give back what the last catch-up took away: every mark it moved, as it was. Whether
    /// anything was given back; what the host is handed to keep says so too.
    pub(crate) fn undo_seen(&self, person: &Actor) -> bool {
        let Some(undo) = self.seen_undo.borrow_mut().take() else {
            return false;
        };
        if undo.person != *person {
            return false;
        }
        for (resource, mark) in undo.before {
            let key = crate::seen::seen_key(person, &resource);
            let value = match &mark {
                Some(mark) => Value::some(Value::Tuple(vec![
                    Value::Text(mark.change.clone()),
                    Value::Text(mark.at.clone()),
                ])),
                None => Value::none(),
            };
            self.view_states.borrow_mut().set(key, value);
            self.seen_writes
                .borrow_mut()
                .push(crate::seen::SeenWrite::Resource {
                    person: person.clone(),
                    resource,
                    mark,
                });
        }
        true
    }

    /// The title `at` is called by, as a catch-up names the group it changes: its `title`,
    /// `name` or `label` field, else its first text field, else what its newest change's
    /// action is called.
    pub(crate) fn item_title(
        &self,
        at: &ResourceRef,
        version: Option<&crate::store::Version>,
    ) -> String {
        if let Some(title) = self.program_title(at) {
            return title;
        }
        version.map_or_else(String::new, |v| self.action_label(&v.action))
    }

    /// What assistive technology calls the control a catch-up row opens `at` by: what pressing
    /// it does, the item it opens by `title` (or by what its type calls one, when its title
    /// cannot be read), and the fields `versions` changed ("Open Budget 2027, total changed").
    /// Each row of a catch-up names its own item and change, so a person moving through the
    /// rows tells them apart.
    pub(crate) fn catch_up_name(
        &self,
        at: &ResourceRef,
        title: &str,
        versions: &[crate::store::Version],
    ) -> String {
        let item = if title.trim().is_empty() {
            self.untitled_words(at)
        } else {
            title.to_owned()
        };
        let mut fields: Vec<String> = Vec::new();
        if let Ok((_, info)) = self.type_of_ref(&at.ty) {
            for id in versions.iter().rev().flat_map(|version| &version.fields) {
                if let Some(field) = info.field(id) {
                    let named = field_of_sentence(&field_label(field));
                    if !fields.contains(&named) {
                        fields.push(named);
                    }
                }
            }
        }
        if fields.is_empty() {
            return self.word_args(
                "tilolang-open-named-item",
                &[("item".to_owned(), item.clone())],
                &format!("Open {item}"),
            );
        }
        let fields = fields.join(", ");
        self.word_args(
            "tilolang-open-changed-item",
            &[
                ("item".to_owned(), item.clone()),
                ("fields".to_owned(), fields.clone()),
            ],
            &format!("Open {item}, {fields} changed"),
        )
    }

    /// The newest item's version among `at`'s collections, when it holds any: the time a read
    /// of `at` reaches, found from the end a page at most rather than by walking the items.
    fn newest_item_version(&self, at: &ResourceRef) -> Option<crate::store::Version> {
        // How many items from the end are looked through for one that says something.
        const TAIL: usize = 8;
        let Ok((_, info)) = self.type_of_ref(&at.ty) else {
            return None;
        };
        let mut newest: Option<crate::store::Version> = None;
        for spec in info.specs() {
            if spec.kind != crate::meta::FieldKind::Collection {
                continue;
            }
            let Some(crate::meta::Ty::Record(item_ty)) = info.field(&spec.id).map(|f| f.ty.clone())
            else {
                continue;
            };
            let Ok(items) = self.store.borrow().listing(at, &spec) else {
                continue;
            };
            let len = items.len();
            for index in (len.saturating_sub(TAIL)..len).rev() {
                let Some(id) = items.get(index) else {
                    continue;
                };
                let Ok(versions) = self
                    .store
                    .borrow()
                    .versions(&at.item(&id, item_ty.name.clone()))
                else {
                    continue;
                };
                let Some(last) = versions.last() else {
                    continue;
                };
                if newest.as_ref().is_none_or(|held| held.at < last.at) {
                    newest = Some(last.clone());
                }
                break;
            }
        }
        newest
    }

    /// The runs `person` reviewed are `runs` now.
    pub(crate) fn set_seen_runs(&self, person: &Actor, runs: &[String]) {
        let key = crate::seen::runs_key(person);
        let mut sorted = runs.to_vec();
        sorted.sort();
        sorted.dedup();
        let value = Value::List(sorted.into_iter().map(Value::Text).collect());
        let mut states = self.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// `unreadable(r)`: why the reading of a resource of another app says it could not be read,
    /// in the words of whatever asked; nothing when it answers, and for a resource this app
    /// holds itself, which it always reads. A screen shows it in place of the values it would
    /// otherwise read as the empty ones their types start with.
    fn unreadable_import(&self, a: &Args<'_>) -> HResult<Value> {
        let target = self.ref_arg(a.h(0)?)?;
        let at = &target.target;
        if !crate::foreign::is_foreign(at) {
            return Ok(Value::none());
        }
        let key = crate::foreign::reading_key(at);
        self.note_reading(key);
        let why = self.foreign.borrow_mut().unreadable(at);
        Ok(match why {
            Some(why) => Value::some(Value::Text(why)),
            None => Value::none(),
        })
    }

    /// `linked(r)`: the resources made from `r`, mentioning it in their rich text or naming it
    /// in a reference field, as a `host.Link` each: the resource and how it is linked.
    fn links_import(&self, a: &Args<'_>) -> HResult<Value> {
        let target = self.ref_arg(a.h(0)?)?;
        let at = &target.target;
        // What links to a resource of another app is kept where that app runs, and comes here
        // in its reading (`$links`), which the view runs again on when it moves.
        if crate::foreign::is_foreign(at) {
            let key = crate::foreign::reading_key(at);
            self.note_reading(key);
            let links = self.foreign.borrow_mut().links(at)?;
            return Ok(Value::List(
                links
                    .into_iter()
                    .map(|(of, how)| {
                        Value::Tuple(vec![
                            Value::resource(&of),
                            Value::Text(how.word().to_owned()),
                        ])
                    })
                    .collect(),
            ));
        }
        self.read_links_of(at);
        let links = self
            .links_to(at, None)
            .map_err(|e| crate::engine::HostFail::Trap(e.to_string()))?;
        Ok(Value::List(
            links
                .into_iter()
                .map(|link| {
                    Value::Tuple(vec![
                        Value::resource(&link.of),
                        // How it links, as the `host.LinkHow` case its word names.
                        Value::Enum(EnumValue {
                            ty: tilolang::host::LINK_HOW_TYPE.to_owned(),
                            variant: link.how.word().to_owned(),
                            fields: std::collections::BTreeMap::new(),
                        }),
                    ])
                })
                .collect(),
        ))
    }

    /// Record, in a view's frame, that it read what links to `target`: it runs again when
    /// something is made from it, mentions it or names it in a field.
    pub(crate) fn read_links_of(&self, target: &ResourceRef) {
        if let Some(vs) = self.frames.borrow_mut().view_mut() {
            vs.reads
                .push((target.id_string(), crate::store::LINKS.to_owned()));
        }
    }

    /// Record, in a view's frame, that it read the versions of `target`: it runs again when a
    /// version of the resource comes, which every change to it makes one of — the version, not
    /// each field, so a view that reads a resource's history reads one thing of it and not its
    /// every field.
    pub(crate) fn read_versions_of(&self, target: &crate::value::ResourceRef) {
        if let Some(vs) = self.frames.borrow_mut().view_mut() {
            vs.reads
                .push((target.id_string(), crate::marks::DOC_VERSIONS.to_owned()));
        }
    }

    /// Record in a view's frame that it read when the field `field` of `target` last changed: it
    /// runs again when that field changes, and when a change that set it at creation is taken
    /// back.
    pub(crate) fn read_field_of(&self, target: &crate::value::ResourceRef, field: &str) {
        if let Some(vs) = self.frames.borrow_mut().view_mut() {
            vs.reads
                .push((target.id_string(), crate::store::changed_field(field)));
            vs.reads.push((
                target.id_string(),
                crate::store::Reflected::CREATED.to_owned(),
            ));
        }
    }

    /// What an action is called where history names it: its label, or what the host did.
    pub(crate) fn action_label(&self, id: &str) -> String {
        if let Some(found) = self
            .registry
            .borrow()
            .action_package(id)
            .and_then(|pkg| pkg.action(id).map(label_of))
        {
            return found;
        }
        // A bound control's edit is the platform's, and no package declares it: it reads as
        // what it did, never as the id a change is stamped with.
        if id == crate::store::EDIT_TEXT_ACTION || id == crate::store::EDIT_FLAG_ACTION {
            return self.word("tilolang-did-edited", "edited it");
        }
        // A step taken through History (an undo, or a revert from it) is the person's change
        // through its own view, not a write the platform made for them: it reads as History.
        if id == crate::store::STEP_ACTION {
            return sentence(id.trim_start_matches('$'));
        }
        // A write the platform itself makes (a service's sync, a fixture's data, a view's state)
        // names no words of its own: what changed says what happened, never the write's name.
        if id.starts_with('$') {
            return String::new();
        }
        sentence(id)
    }

    /// Take a view state slot read into the running view's reads, when a view runs.
    pub(crate) fn note_state_read(&self, key: StateKey, generation: u64, seen: &Value) {
        let mut frames = self.frames.borrow_mut();
        if let Some(vs) = frames.view_mut() {
            vs.state_reads.push((key.clone(), generation));
            vs.state_seen.push((key, seen.clone()));
        }
    }

    /// Record, in a view's frame, that it read `person`'s seen mark of `resource`: it runs
    /// again when the mark moves.
    pub(crate) fn note_seen_read(&self, person: &Actor, resource: &str) {
        let key = crate::seen::seen_key(person, resource);
        let (generation, value) = {
            let states = self.view_states.borrow();
            (
                states.generation(&key),
                states.get(&key).cloned().unwrap_or_else(Value::none),
            )
        };
        self.note_state_read(key, generation, &value);
    }

    /// Take `(resource, field)` reads into the running view's reads, when a view runs.
    pub(crate) fn note_reads(&self, reads: impl IntoIterator<Item = (String, String)>) {
        let mut frames = self.frames.borrow_mut();
        if let Some(vs) = frames.view_mut() {
            vs.reads.extend(reads);
        }
    }

    /// Record, in a view's frame, that what it read of the time reads differently at
    /// `changes_at` (seconds since 1970, UTC): it runs again then. Outside a view nothing
    /// follows the time: an action reads one time throughout.
    pub(crate) fn note_time(&self, changes_at: Option<i64>) {
        if changes_at.is_none() {
            return;
        }
        let mut frames = self.frames.borrow_mut();
        if let Some(vs) = frames.view_mut() {
            vs.changes_at = crate::render::earliest(vs.changes_at, changes_at);
        }
    }

    /// What the platform shows of the type `ty`, and of the resource `r` of it when there is
    /// one: a `host.Meta`.
    fn type_meta(&self, ty: &str, r: Option<&RefValue>) -> HResult<Value> {
        // Another app's resource names its type `app#Type`, as its readings come in: a type
        // whose package is not loaded here asks for it, and the call runs again when it comes.
        let (pkg, info) = self.type_of_ref(ty)?;
        let meta = &pkg.meta;
        let ty = info.id.as_str();
        let Some(declared) = meta.types.iter().find(|t| t.id == ty) else {
            return trap(format!("meta: type `{ty}` is not declared"));
        };
        let type_name = sentence(&declared.name);
        let title = match r {
            Some(r) => self.title_of(&r.target, meta, declared)?,
            None => type_name.clone(),
        };
        let (one, many) = self.record_nouns(declared);
        Ok(Value::Tuple(vec![
            Value::Text(title),
            Value::Text(type_name),
            Value::Text(one),
            Value::Text(many),
            meta.icon
                .clone()
                .map_or_else(Value::none, |icon| Value::some(Value::Text(icon))),
            Value::Bool(meta.default_view(ty).is_some()),
            Value::Bool(meta.row_view(ty).is_some()),
        ]))
    }

    /// What one (`count` 1) or several of the type `id` are called, in the reader's language:
    /// its catalogue's noun, else `source`.
    fn noun(&self, id: &str, count: i64, source: &str) -> String {
        let key = format!("{}.noun", tilolang::messages::key_of(id));
        self.word_args(&key, &[("count".to_owned(), count.to_string())], source)
    }

    /// The record itself, even when it contains collections of other records.
    pub(crate) fn record_nouns(&self, ty: &TypeMeta) -> (String, String) {
        (
            self.noun(&ty.id, 1, &ty.noun()),
            self.noun(&ty.id, 2, &ty.plural()),
        )
    }

    /// What one item the window of `ty` shows is called, singular and plural, in the reader's
    /// language: the type's own noun, or of what it holds when it is a document (a window of
    /// tasks says "tasks"). A window's mark stands for the document's own resource, whose type
    /// only the store names, so `ty` may be either. `None` when neither type is known.
    ///
    /// The declared English words are only the source a catalogue without the language reads:
    /// both numbers come from the type's one `<id>.noun` message, so a window never says an
    /// English plural in a sentence of another language.
    pub(crate) fn item_nouns(&self, ty: &str) -> Option<(String, String)> {
        let (_, info) = self.type_of_ref(ty).ok()?;
        let item = info
            .fields
            .iter()
            .find(|field| field.kind == crate::meta::FieldKind::Collection)
            .and_then(|field| crate::meta::element_record(&field.ty))
            .and_then(|key| self.type_of_ref(&format!("{}#{}", key.app, key.name)).ok())
            .map_or_else(
                || (info.id.clone(), info.name.clone()),
                |(_, item)| (item.id.clone(), item.name.clone()),
            );
        let (id, name) = item;
        let words = tilolang::meta::in_words(&name);
        Some((
            self.noun(&id, 1, &words),
            self.noun(&id, 2, &tilolang::meta::plural(&words)),
        ))
    }

    /// The title of `target`: the first line its first text field holds, when it holds more
    /// than spaces (a record is named by what it says, rich text as its reader reads it); else,
    /// for a root of its package, the package's title; else what the type says it is called
    /// while its title is empty (`(untitled: "Untitled")`); else its type's name.
    pub(crate) fn title_of(
        &self,
        target: &ResourceRef,
        meta: &Meta,
        ty: &TypeMeta,
    ) -> HResult<String> {
        let (_, info) = self.type_of_ref(&target.ty)?;
        if let Some(name) = info.name_field() {
            let field = name.clone();
            self.note_reads([(target.id_string(), field.id.clone())]);
            let value = self.read_value(target, &field, None)?;
            let text = match value {
                Value::Text(text) => text
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or_default()
                    .to_owned(),
                Value::Rich(rich) => self.read_rich(&rich, true),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                return Ok(text);
            }
        }
        if target.item.is_none() && meta.roots.contains(&ty.id) {
            return Ok(self.word_args(&tilolang::messages::key_of(&meta.app), &[], &meta.title));
        }
        if let Some(untitled) = &ty.untitled {
            let key = format!("{}.untitled", tilolang::messages::key_of(&ty.id));
            return Ok(self.word_args(&key, &[], untitled));
        }
        Ok(sentence(&ty.name))
    }

    /// What a record of `of`'s type is called while its title is empty: the words its type
    /// declares for it (`(untitled: "Untitled")`), else its type's name, as [`Self::title_of`]
    /// names it.
    fn untitled_words(&self, of: &ResourceRef) -> String {
        let Ok((pkg, info)) = self.type_of_ref(&of.ty) else {
            return String::new();
        };
        let Some(declared) = pkg.meta.types.iter().find(|ty| ty.id == info.id) else {
            return sentence(&info.name);
        };
        match &declared.untitled {
            Some(untitled) => {
                let key = format!("{}.untitled", tilolang::messages::key_of(&declared.id));
                self.word_args(&key, &[], untitled)
            }
            None => sentence(&declared.name),
        }
    }

    /// The actions offered on `target`: its type's own that need nothing else (what else it
    /// takes has a default, which the invocation gets, or a form asks), and the actions of the
    /// resource holding it that take it as their second argument — in the order their packages
    /// declare them, the primary one first, each a `host.Action`. An app declares its actions in
    /// the order a person reads them, so a menu of one item lists them as it wrote them.
    ///
    /// Last stand the system's Export and Copy link, on every resource a link opens
    /// ([`Self::system_offers`]): no app writes its own.
    pub(crate) fn actions_on(&self, target: &RefValue, above: &Value) -> HResult<Vec<Value>> {
        let mut out = self.offers_on(target, above, Makes::All, |offers| {
            let mut out = Vec::with_capacity(offers.len().saturating_add(2));
            for shown in offers {
                out.extend(self.action_value(shown, Some(target))?);
            }
            Ok(out)
        })?;
        out.extend(self.system_offers(target));
        Ok(out)
    }

    /// What the system offers on `target`, each a `host.Action`: Export, which saves it as a
    /// file ([`crate::host_ui::EXPORT_ACTION`]), and Copy link, which mints its link and copies
    /// it ([`crate::host_ui::COPY_LINK_ACTION`]). Both are run by the window's host, and offered
    /// on every resource whose link opens something, as the workspace publishes the link (a
    /// resource a view shows, and a package's root); nothing on anything else.
    ///
    /// An export action its app declares (`export: "Markdown"`) is an Export of its own format:
    /// the rows stand together under the one Export… the menu folds them into, and each runs the
    /// action, saving the file it answers where the person says. A resource whose app declares
    /// none keeps the system's Markdown export of what it holds.
    pub(crate) fn system_offers(&self, target: &RefValue) -> Vec<Value> {
        let held = &target.target;
        let found = {
            let registry = self.registry.borrow();
            registry
                .type_id(&held.ty)
                .and_then(|id| registry.type_info(&id))
        };
        let Some((pkg, info)) = found else {
            return Vec::new();
        };
        let root = held.item.is_none() && pkg.meta.roots.contains(&info.id);
        if pkg.library || (!root && pkg.meta.views_showing(&info.name).is_empty()) {
            return Vec::new();
        }
        let group = self.word_args(EXPORT_WORDS.0, &[], EXPORT_WORDS.1);
        let mut out: Vec<Value> = Vec::new();
        // The formats the app publishes for this type, each a row of the one Export…, in the
        // order the app declares them.
        for action in pkg.meta.actions.iter().filter(|action| {
            action.export.is_some()
                && action
                    .params
                    .first()
                    .is_some_and(|first| names_type(&pkg.meta, &first.ty, info.id.as_str()))
                && action
                    .params
                    .iter()
                    .skip(1)
                    .all(|param| param.default.is_some())
        }) {
            let format = action.export.clone().unwrap_or_default();
            let key = tilolang::messages::key_of(&action.id);
            let label = self.word_args(&format!("{key}.export"), &[], &format);
            let export = ActionRef::new(action.id.clone(), vec![Value::Ref(target.clone())]);
            // The action runs, and what it made is saved where the person says, under the file's
            // own name.
            let save = ActionRef::new(
                crate::host_ui::SAVE_ACTION,
                vec![Value::Action(export), Value::text("")],
            );
            let icon = action.icon.as_deref().unwrap_or("download");
            out.push(system_row(
                label,
                icon,
                save,
                Some(group.clone()),
                crate::host_ui::EXPORT_ACTION,
            ));
        }
        // A resource whose app declares no format keeps the system's export of what it holds:
        // its Markdown, or everything it keeps as JSON.
        if out.is_empty() {
            out.push(system_row(
                self.word_args(EXPORT_WORDS.0, &[], EXPORT_WORDS.1),
                "download",
                ActionRef::new(
                    crate::host_ui::EXPORT_ACTION,
                    vec![Value::Ref(target.clone()), Value::text(&pkg.meta.app)],
                ),
                None,
                crate::host_ui::EXPORT_ACTION,
            ));
        }
        out.push(system_row(
            self.word_args(COPY_LINK_WORDS.0, &[], COPY_LINK_WORDS.1),
            "link",
            ActionRef::new(
                crate::host_ui::COPY_LINK_ACTION,
                vec![Value::Ref(target.clone()), Value::text(&pkg.meta.app)],
            ),
            None,
            crate::host_ui::COPY_LINK_ACTION,
        ));
        out
    }

    /// What `f` makes of the actions offered on `target` ([`Self::actions_on`]), none of them
    /// presented or decided yet: a caller that needs only some of them decides only those.
    pub(crate) fn offers_on<R>(
        &self,
        target: &RefValue,
        above: &Value,
        makes: Makes,
        f: impl FnOnce(&[Offered<'_>]) -> HResult<R>,
    ) -> HResult<R> {
        let held = &target.target;
        let packages = self.registry.borrow().packages();
        // The target's own. Another app's resource names its type as `app#Type`, which
        // resolves to the id its package declares before the package is looked up.
        let own = self.registry.borrow().type_id(&held.ty).and_then(|id| {
            let registry = self.registry.borrow();
            registry.type_info(&id)
        });
        let holder = self.holder_of(held);
        let shape = self.offer_shape(
            &held.ty,
            holder.as_ref().map(|holder| holder.ty.as_str()),
            own.as_ref().and_then(|(pkg, info)| {
                let at = packages.iter().position(|p| Rc::ptr_eq(p, pkg))?;
                Some((at, info.id.as_str()))
            }),
            &packages,
        );
        let mut offers: Vec<Offered<'_>> = Vec::with_capacity(shape.offered.len());
        for at in &shape.offered {
            let Some(action) = packages
                .get(at.package)
                .and_then(|pkg| pkg.meta.actions.get(at.action))
            else {
                continue;
            };
            let shown = match &holder {
                // The holder's, on it.
                Some(holder) if at.on_holder => Offered {
                    action,
                    args: vec![
                        Value::Ref(RefValue {
                            target: Rc::new(holder.clone()),
                            author: target.author.clone(),
                        }),
                        Value::Ref(target.clone()),
                    ],
                    rest: action.params.get(2..).unwrap_or_default(),
                    present: false,
                    from: None,
                    group: None,
                    label: None,
                },
                _ if at.on_holder => continue,
                _ => Offered {
                    action,
                    args: offered_args(action, target, above),
                    rest: action
                        .params
                        .get(places_of(action).saturating_add(1)..)
                        .unwrap_or_default(),
                    present: true,
                    from: None,
                    group: None,
                    label: None,
                },
            };
            offers.push(shown);
        }
        // What it already offers as itself is not offered again as something to make: an
        // action written for the target is where a person finds it.
        // Last, under the menu's one group, what can be made from it: a submenu of its own at
        // the end, so what the app offers the item stays what a person reads first.
        for shown in self.make_offers(target, own.as_ref(), &packages, &shape.makes, makes)? {
            if !offers
                .iter()
                .any(|direct| direct.action.id == shown.action.id)
            {
                offers.push(shown);
            }
        }
        f(&offers)
    }

    /// Which actions of the loaded `packages` are offered on a resource of the type `ty` (whose
    /// package of those and declared id are `own`, when a loaded package declares it) held by one of the type
    /// `holder`, in the order a menu shows them, and which could make something of one. What
    /// the packages declare, which no item changes: a list of thousands reads it once, and each
    /// row builds only its own arguments. Read again when a package loads or goes.
    fn offer_shape(
        &self,
        ty: &str,
        holder: Option<&str>,
        own: Option<(usize, &str)>,
        packages: &[Rc<Package>],
    ) -> Rc<OfferShape> {
        let generation = self.registry.borrow().generation();
        let key = (ty.to_owned(), holder.map(str::to_owned));
        {
            let mut shapes = self.offer_shapes.borrow_mut();
            if shapes.generation != generation {
                shapes.by_type.clear();
                shapes.makes = None;
                shapes.generation = generation;
            }
            if let Some(shape) = shapes.by_type.get(&key) {
                return Rc::clone(shape);
            }
        }
        let mut found: Vec<(bool, usize, usize, OfferAt)> = Vec::new();
        if let Some((at, own)) = own
            && let Some(pkg) = packages.get(at)
        {
            for (index, action) in pkg.meta.actions.iter().enumerate() {
                if !offered(action) {
                    continue;
                }
                let takes_it = action.params.split_first().is_some_and(|(first, rest)| {
                    all_asked(&pkg.meta, rest)
                        && !asks_for_own_item(&pkg.meta, own, rest)
                        && names_type(&pkg.meta, &first.ty, own)
                });
                if takes_it {
                    let primary = action.role.as_deref() == Some("primary");
                    found.push((primary, at, index, OfferAt::own(at, index)));
                }
            }
        }
        if let Some(holder) = holder {
            for (at, pkg) in packages.iter().enumerate() {
                let Some(holder_info) = pkg.type_by_id(holder) else {
                    continue;
                };
                for (index, action) in pkg.meta.actions.iter().enumerate() {
                    if !offered(action) {
                        continue;
                    }
                    let [first, second, rest @ ..] = action.params.as_slice() else {
                        continue;
                    };
                    if !all_asked(&pkg.meta, rest) {
                        continue;
                    }
                    let on_holder = names_type(&pkg.meta, &first.ty, holder_info.id.as_str());
                    if on_holder && names_type(&pkg.meta, &second.ty, ty) {
                        let primary = action.role.as_deref() == Some("primary");
                        found.push((primary, at, index, OfferAt::holder(at, index)));
                    }
                }
            }
        }
        found.sort_by_key(|(primary, pkg, index, _)| (!primary, *pkg, *index));
        let makes = {
            let mut shapes = self.offer_shapes.borrow_mut();
            Rc::clone(shapes.makes.get_or_insert_with(|| {
                let mut makes = Vec::new();
                for (at, pkg) in packages.iter().enumerate() {
                    for (index, action) in pkg.meta.actions.iter().enumerate() {
                        if !action.scenario
                            && !action.platform_applies()
                            && could_make(&pkg.meta, action)
                        {
                            makes.push((at, index));
                        }
                    }
                }
                makes.into()
            }))
        };
        let shape = Rc::new(OfferShape {
            offered: found.into_iter().map(|(_, _, _, at)| at).collect(),
            makes,
        });
        self.offer_shapes
            .borrow_mut()
            .by_type
            .insert(key, Rc::clone(&shape));
        shape
    }

    /// The actions that can make something of `target`: for every type of the packages this
    /// runtime runs, the create action that makes it — one whose result is that type, whose
    /// first parameter is the package's root it puts it in, and whose other parameters are a
    /// title (the title its type is called by) and what it may default. The made resource is
    /// made from `target` and starts with its title. One per type: the action that takes a
    /// source of `target`'s type when the package declares one, since that action was written
    /// for what the target is.
    fn make_offers<'m>(
        &self,
        target: &RefValue,
        own: Option<&(Rc<Package>, Rc<crate::registry::TypeInfo>)>,
        packages: &'m [Rc<Package>],
        could: &[(usize, usize)],
        makes: Makes,
    ) -> HResult<Vec<Offered<'m>>> {
        // What the target's own app makes of it is that app's to offer: a view of another app
        // that shows the target (Assistant drawing Chat's messages) offers what other apps make
        // of it, never the target's own app's channels and categories.
        let framed = self.module_of_frame().ok();
        let borrowed = |pkg: &Rc<Package>| {
            own.is_some_and(|(own, _)| Rc::ptr_eq(own, pkg))
                && framed.as_ref().is_some_and(|framed| {
                    *framed != pkg.hash
                        && packages
                            .iter()
                            .any(|other| other.hash == *framed && !other.library)
                })
        };
        let asked: Vec<(&'m Rc<Package>, usize, &'m crate::meta::ActionMeta)> = could
            .iter()
            .filter_map(|&(rank, index)| {
                let pkg = packages.get(rank)?;
                let action = pkg.meta.actions.get(index)?;
                (!borrowed(pkg) && (makes == Makes::All || action.key.is_some()))
                    .then_some((pkg, rank, action))
            })
            .collect();
        // A caller that asks only for what a key runs, where no key runs a make action, reads
        // nothing of the target for them: not its title, not its packages' create actions.
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        let source = match own {
            Some((pkg, info)) => {
                let Some(ty) = pkg.meta.types.iter().find(|ty| ty.id == info.id) else {
                    return Ok(Vec::new());
                };
                Some(Source {
                    title: self.title_of(&target.target, &pkg.meta, ty)?,
                    app: pkg.meta.app.clone(),
                    name: info.name.clone(),
                })
            }
            None => None,
        };
        let group = self.word_args("tilolang-make", &[], "Make");
        let mut found: Vec<(usize, usize, bool, Offered<'m>)> = Vec::new();
        for (pkg, rank, action) in asked {
            {
                let Some((at, source_arg, shown)) =
                    self.make_offer(pkg, action, source.as_ref(), target, &group)
                else {
                    continue;
                };
                match found
                    .iter_mut()
                    .find(|(pkg, ty, _, _)| *pkg == rank && *ty == at)
                {
                    // A source of its type beats the plain create action of the same type.
                    Some(held) if source_arg && !held.2 => {
                        *held = (rank, at, source_arg, shown);
                    }
                    Some(_) => {}
                    None => found.push((rank, at, source_arg, shown)),
                }
            }
        }
        found.sort_by_key(|(pkg, ty, _, _)| (*pkg, *ty));
        Ok(found.into_iter().map(|(_, _, _, shown)| shown).collect())
    }

    /// The offer of making what `action` makes from a target of the `source`'s type: `action`
    /// makes a type its package declares, puts it in the package's root its first parameter
    /// names, and takes the source, when a parameter's type is the source's type, and the title
    /// its type is called by; what it leaves to default means a menu runs it as it is, and an
    /// optional one before the title is passed `.none`, which is what its default is. Answers
    /// the type it makes, whether the source is a parameter of it, and the offer.
    fn make_offer<'m>(
        &self,
        pkg: &'m Rc<Package>,
        action: &'m crate::meta::ActionMeta,
        source: Option<&Source>,
        target: &RefValue,
        group: &str,
    ) -> Option<(usize, bool, Offered<'m>)> {
        let meta = &pkg.meta;
        // What it makes: the type as code writes it (`Task`), one the package declares.
        let result = action.result.as_deref()?;
        let Ok(crate::meta::Ty::Record(made)) = crate::meta::parse_ty(result, &meta.app) else {
            return None;
        };
        let (at, ty) = meta
            .types
            .iter()
            .enumerate()
            .find(|(_, ty)| ty.name == made.name)?;
        let title = ty.fields.iter().find(|field| field.holds_text())?;
        let root = action.params.first().and_then(|param| {
            meta.roots
                .iter()
                .find(|root| names_type(meta, &param.ty, root))
        })?;
        // The package's root the made resource stands in: one this runtime holds, or, for an
        // app it sends to, one that app holds.
        let root = ResourceRef::root(format!("root-{root}"), root.clone());
        if !pkg.foreign && self.store.borrow().type_of(&root).is_err() {
            return None;
        }
        let source = source?;
        let mut args = vec![Value::Ref(RefValue {
            target: Rc::new(root),
            author: None,
        })];
        let mut source_arg = false;
        let mut title_arg = false;
        let mut fits = true;
        for param in action.params.iter().skip(1) {
            if !source_arg && source.names_param(&param.ty, &meta.app) {
                args.push(Value::Ref(target.clone()));
                source_arg = true;
            } else if !title_arg && param.name == title.name && param.ty == "Text" {
                args.push(Value::Text(source.title.clone()));
                title_arg = true;
            } else if param
                .default
                .as_ref()
                .is_some_and(crate::meta::DefaultMeta::is_none)
            {
                // A parameter whose default is `.none` needs nothing before it: the offer passes
                // it there, so the title the action takes after it still stands.
                args.push(Value::none());
            } else if param.default.is_some() {
                break;
            } else {
                fits = false;
                break;
            }
        }
        // An action left asking for something after what this offer gives is one a menu cannot
        // run.
        let done = action
            .params
            .iter()
            .skip(args.len())
            .all(|param| param.default.is_some());
        if !(fits && title_arg && done) {
            return None;
        }
        Some((
            at,
            source_arg,
            Offered {
                action,
                args,
                rest: &[],
                present: false,
                from: Some(ResourceRef::clone(&target.target)),
                group: Some(group.to_owned()),
                label: Some(sentence(&ty.name)),
            },
        ))
    }

    /// The action `reference` names (`new_project(t)`, as a view hands it to a prop that shows
    /// one: `ui.NavSection(add: new_project(t))`) as the `host.Action` a control shows it by.
    pub(crate) fn action_ref_value(&self, reference: &ActionRef) -> HResult<Value> {
        let pkg = self
            .registry
            .borrow()
            .action_package(&reference.action)
            .ok_or_else(|| format!("`{}` is no action of a loaded package", reference.action))?;
        let action = pkg
            .action(&reference.action)
            .ok_or_else(|| format!("`{}` is no action", reference.action))?;
        let shown = Offered {
            action,
            args: reference.args.clone(),
            rest: &[],
            present: false,
            from: reference.from.clone(),
            group: None,
            label: None,
        };
        let value = self
            .action_value(&shown, None)?
            .ok_or_else(|| format!("`{}` is offered as nothing", reference.action))?;
        Ok(value)
    }

    /// The resource holding the item `target`, with its type: where the store has it now.
    fn holder_of(&self, target: &ResourceRef) -> Option<ResourceRef> {
        let (holder, _) = self.store.borrow().container(target).ok()??;
        Some(holder)
    }

    /// Whether the action `action`, offered with `args` on a target, applies where it is offered
    /// and can run on it now, as `viewer` sees it: the conditions its target and place decide,
    /// the person's state, and the availability its own app publishes
    /// ([`Self::refused_now`]). The answer is `(applies, available, why it cannot run, where the
    /// person can allow it themselves)`; the reason is empty while it can, and the page stands
    /// only for a refusal they can turn back on.
    fn offered_state(
        &self,
        action: &ActionMeta,
        args: &[Value],
        viewer: &Actor,
    ) -> HResult<(bool, bool, String, Option<String>)> {
        let mut applies = true;
        let mut available = true;
        let mut why = String::new();
        let mut open = None;
        // An action the person's state denies them (a viewer's change) stands disabled too.
        if let (Some(refused), _) =
            self.decided(&action.id, args, (viewer, false), Decides::Applies)?
        {
            applies = false;
            available = false;
            why = refused;
        } else if !self.may_decide(viewer, &action.id) {
            available = false;
            let refusal = self
                .info_of(&action.id)
                .and_then(|info| self.authority.refused(viewer, &[], &info));
            (why, open) = self.refusal_words(refusal);
        } else if let (Some(refused), _) =
            self.decided(&action.id, args, (viewer, false), Decides::Requirement)?
        {
            available = false;
            why = refused;
        } else if let Some(refused) = self.refused_now(&action.id, args) {
            // The action's app publishes it as unable to run on this resource now: it is offered
            // disabled, with the reason, as the action layer refuses it.
            available = false;
            why = refused;
        }
        Ok((applies, available, why, open))
    }

    /// The words a control shows for `refusal`, and the page where the person can turn it back
    /// on when it is their own setting. A refusal of the workspace's that names its owners reads
    /// with their names; one that names nobody, or a window that cannot read the members, says
    /// "a workspace owner".
    fn refusal_words(&self, refusal: Option<Refusal>) -> (String, Option<String>) {
        match refusal {
            Some(Refusal::Own) => (
                self.word_args(
                    "tilolang-ask-denied-own",
                    &[],
                    "You turned this off in Permissions.",
                ),
                Some("settings://permissions".to_owned()),
            ),
            Some(Refusal::Members(members)) => match self.member_names(&members) {
                Some(owners) => (
                    self.word_args(
                        "tilolang-ask-denied-members",
                        &[("owners".to_owned(), owners)],
                        "You don't have permission to make this change here. Ask { $owners } for \
                         access.",
                    ),
                    None,
                ),
                None => (self.refusal_unnamed(), None),
            },
            Some(Refusal::Unnamed) | None => (self.refusal_unnamed(), None),
        }
    }

    /// What a refusal says when no member who can allow it is named.
    fn refusal_unnamed(&self) -> String {
        self.word_args(
            "tilolang-ask-denied",
            &[],
            "You don't have permission to make this change here. Ask a workspace owner for \
             access.",
        )
    }

    /// The display names of `members`, as the workspace's members name them, joined as a choice
    /// ("Ana or Bo"): `None` when this window cannot read the members, and so names nobody.
    fn member_names(&self, members: &[MemberId]) -> Option<String> {
        self.read_person();
        let host = self.names.borrow();
        let host = host.as_ref()?;
        // A host that has not read the workspace's members cannot name them.
        if !host.readable() {
            return None;
        }
        let mut names = Vec::new();
        for member in members {
            let who = Actor::from(member.clone());
            let name = host.name(&who)?;
            // A window that cannot read the members has no name for them, and must not show
            // their id: it says that a workspace owner can allow it instead.
            if name.is_empty() || name == who.id() {
                return None;
            }
            names.push(name);
        }
        if names.is_empty() {
            return None;
        }
        Some(self.either(&names))
    }

    /// An offered action as a `host.Action`: presented for the target (its label, icon and
    /// toggled state as its presentation view gives them now), the view taking what that read,
    /// and whether it can run on the target now (`available`, with the `reason` it cannot).
    /// Without a target it is offered as it stands, its presentation unread.
    pub(crate) fn action_value(
        &self,
        shown: &Offered<'_>,
        target: Option<&RefValue>,
    ) -> HResult<Option<Value>> {
        let action = shown.action;
        let mut label = match &shown.label {
            Some(label) => label.clone(),
            None => self.word_args(
                &tilolang::messages::key_of(&action.id),
                &[],
                &label_of(action),
            ),
        };
        let mut icon = action.icon.clone();
        let mut on: Option<bool> = None;
        if let Some(target) = target
            && shown.present
            && let Some(view) = &action.present
            && let Some(node) = self.present(view, target)?
        {
            let presented = presentation_of(&node);
            if let Some(text) = presented.label {
                label = text;
            }
            if let Some(name) = presented.icon {
                icon = Some(name);
            }
            on = presented.on;
        }
        // Whether it applies to the item where the view offers it at all, and whether it can
        // run on it now: a menu leaves out what cannot apply, and a control for what cannot run
        // stands disabled with the reason.
        let viewer = self.viewer_here()?;
        let (applies, available, why, open) = self.offered_state(action, &shown.args, &viewer)?;
        // An action that still asks for something opens its form: its label says so, as a menu
        // item that opens a dialog does. What it asks is what this offer left unbound — the
        // parameters after the ones it gave, the target and its places among them — so a
        // command the view or the host answers every question of runs, and reads, as it is.
        let bound = shown
            .args
            .iter()
            .position(|arg| *arg == Value::Missing)
            .unwrap_or(shown.args.len());
        let role = action.role.clone().unwrap_or_default();
        // The app's primary in the bar says its whole words: the row's one labelled control
        // reads what it does rather than a form-opening mark beside a key hint.
        let asks = role != "primary" && action.unbound(bound).next().is_some();
        let label = command_label(label, asks);
        let params = shown
            .rest
            .iter()
            .map(|param| {
                Value::Tuple(vec![
                    Value::Text(param.name.clone()),
                    Value::Text(param.ty.clone()),
                    param.default.as_ref().map_or_else(Value::none, |default| {
                        Value::some(Value::Text(default.text.clone()))
                    }),
                ])
            })
            .collect();
        let author = Some(self.module_of_frame()?);
        Ok(Some(Value::Tuple(vec![
            Value::Text(label),
            icon.map_or_else(Value::none, |icon| Value::some(Value::Text(icon))),
            Value::Text(role.clone()),
            Value::Bool(role == "primary" && shown.present),
            Value::Bool(role == "destructive"),
            on.map_or_else(Value::none, |on| Value::some(Value::Bool(on))),
            action
                .key
                .clone()
                .map_or_else(Value::none, |key| Value::some(Value::Text(key))),
            Value::List(params),
            Value::Action(ActionRef {
                action: action.id.clone(),
                args: shown.args.clone(),
                author,
                from: shown.from.clone(),
            }),
            shown
                .group
                .clone()
                .or_else(|| action.group.clone())
                .map_or_else(Value::none, |group| Value::some(Value::Text(group))),
            Value::Bool(available),
            Value::Text(why),
            Value::Bool(applies),
            // Where the person can allow it themselves, when they turned it off: the Settings
            // page a link beside the control opens. Empty when nobody here can name a page.
            open.map_or_else(Value::none, |open| Value::some(Value::Text(open))),
            // After its fields, the action's id, which `a.is(edit)` compares
            // (`tilolang::host::action_id_at`).
            Value::Text(action.id.clone()),
        ])))
    }

    /// Why the action `action` cannot run on `target` now, as the requirements its target
    /// alone decides say: the first that does not hold, in `viewer`'s words. `None` when they
    /// all hold, or when the app keeps none the target could decide. A place the view would
    /// supply is given as nothing: the item stands in no view here.
    pub(crate) fn refusal(
        &self,
        action: &str,
        target: &RefValue,
        viewer: &Actor,
    ) -> HResult<Option<String>> {
        self.refusal_reading(action, target, viewer, false)
            .map(|(reason, _)| reason)
    }

    /// As [`Self::refusal`], with what reading the requirements read: the resources, and whether
    /// they read more than the workspace holds (the clock, the window), which no change in the
    /// workspace moves.
    pub(crate) fn refusal_reading(
        &self,
        action: &str,
        target: &RefValue,
        viewer: &Actor,
        holds_connection: bool,
    ) -> HResult<(Option<String>, Reading)> {
        self.decided(
            action,
            &self.target_args(action, target),
            (viewer, holds_connection),
            Decides::Requirement,
        )
    }

    /// Why the invocation `run` does not apply where it was offered, as its action's `applies`
    /// says it in `viewer`'s words: what leaves it out of a menu.
    pub(crate) fn inapplicable(&self, run: &ActionRef, viewer: &Actor) -> HResult<Option<String>> {
        self.decided(&run.action, &run.args, (viewer, false), Decides::Applies)
            .map(|(reason, _)| reason)
    }

    /// Why the invocation `run` would be refused now, as its action's `require` says it in
    /// `viewer`'s words: what a control bound to it says while it stands dimmed.
    pub(crate) fn unmet(&self, run: &ActionRef, viewer: &Actor) -> HResult<Option<String>> {
        self.decided(
            &run.action,
            &run.args,
            (viewer, false),
            Decides::Requirement,
        )
        .map(|(reason, _)| reason)
    }

    /// Why the action `action` cannot apply to `target` where a view offers it, as its
    /// `applies` conditions say: the first that does not hold, in `viewer`'s words, or `None`
    /// when it can.
    pub(crate) fn applies_reading(
        &self,
        action: &str,
        target: &RefValue,
        viewer: &Actor,
    ) -> HResult<(Option<String>, Reading)> {
        self.decided(
            action,
            &self.target_args(action, target),
            (viewer, false),
            Decides::Applies,
        )
    }

    /// What the action `action` shows offered on `target` now: the label, icon and toggled
    /// state its presentation gives it, with what reading them read. `None` for an action whose
    /// app presents nothing of it there.
    pub(crate) fn presentation_reading(
        &self,
        action: &str,
        target: &RefValue,
        viewer: &Actor,
    ) -> HResult<(Option<Presentation>, Reading)> {
        let (pkg, presents) = {
            let registry = self.registry.borrow();
            let Some(pkg) = registry.action_package(action) else {
                return Ok((None, Reading::default()));
            };
            let presents = pkg.action(action).and_then(|meta| meta.present.clone());
            (pkg, presents)
        };
        let Some(view) = presents else {
            return Ok((None, Reading::default()));
        };
        self.frames.borrow_mut().push(
            pkg.hash.clone(),
            FrameKind::View(ViewState {
                decides: true,
                ..ViewState::of(viewer.clone(), pkg.hash.clone())
            }),
        );
        // The presentation runs in a frame of its own, as a requirement does, so a failure
        // leaves nothing behind and what it read is taken with the rest.
        let node = self.present(&view, target);
        let frame = self.frames.borrow_mut().pop();
        let Some(FrameKind::View(reads)) = frame.map(|f| f.kind) else {
            return trap("the presentation frame vanished");
        };
        let mut at = reads.reads.clone();
        at.sort_unstable();
        at.dedup();
        let beyond = reads.changes_at.is_some()
            || !reads.state_reads.is_empty()
            || !reads.space_reads.is_empty();
        let shown = node?.as_ref().map(presentation_of);
        Ok((shown, Reading { reads: at, beyond }))
    }

    /// What a condition of `action` is decided on: its target, and the places after it left to
    /// their own.
    fn target_args(&self, action: &str, target: &RefValue) -> Vec<Value> {
        let places = {
            let registry = self.registry.borrow();
            registry
                .action_package(action)
                .and_then(|pkg| pkg.action(action).map(places_of))
                .unwrap_or(0)
        };
        let mut args = vec![Value::Ref(target.clone())];
        args.extend((0..places).map(|_| Value::none()));
        args
    }

    /// Why the action `action` cannot do what `which` asks — run on the item now, or apply to
    /// the item where the view offers it — as the conditions its target and the place it is
    /// offered in decide say: the first that does not hold, in `viewer`'s words, or `None` when
    /// they all hold. `args` is what the offer gives before the parameters it asks for.
    fn decided(
        &self,
        action: &str,
        args: &[Value],
        (viewer, holds_connection): (&Actor, bool),
        which: Decides,
    ) -> HResult<(Option<String>, Reading)> {
        let (pkg, params, export) = {
            let registry = self.registry.borrow();
            let Some(pkg) = registry.action_package(action) else {
                return Ok((None, Reading::default()));
            };
            let Some(meta) = pkg.action(action) else {
                return Ok((None, Reading::default()));
            };
            let exported = match which {
                Decides::Requirement => meta.guard,
                Decides::Applies => meta.applies,
            };
            if !exported {
                return Ok((None, Reading::default()));
            }
            let decided = places_of(meta).saturating_add(1);
            let params = meta.params.get(..decided).unwrap_or_default().to_vec();
            let export = match which {
                Decides::Requirement => tilolang::ir::guard_export(action),
                Decides::Applies => tilolang::ir::applies_export(action),
            };
            (pkg.clone(), params, export)
        };
        self.frames.borrow_mut().push(
            pkg.hash.clone(),
            FrameKind::View(ViewState {
                decides: true,
                holds_connection,
                ..ViewState::of(viewer.clone(), pkg.hash.clone())
            }),
        );
        let given = args.get(..params.len()).unwrap_or(args);
        let answered = self
            .call_in_frame(&pkg, &export, &params, given, Some("Text"))
            .map_err(|e| e.to_string());
        let frame = self.frames.borrow_mut().pop();
        let Some(FrameKind::View(reads)) = frame.map(|f| f.kind) else {
            return trap("the guard frame vanished");
        };
        let reason = match answered? {
            Value::Text(text) => text,
            other => {
                return trap(format!(
                    "the guard of `{action}` answered {} where a reason is",
                    other.kind_name()
                ));
            }
        };
        self.note_time(reads.changes_at);
        self.note_reads(reads.reads.clone());
        {
            // The view offering the action reads what its requirement read: the fields, and the
            // collections it went through, so a change to any item of one (a task checked off
            // that a "delete finished" counts) decides the action again.
            let mut frames = self.frames.borrow_mut();
            if let Some(vs) = frames.view_mut() {
                vs.state_reads.extend(reads.state_reads.clone());
                vs.state_seen.extend(reads.state_seen);
                vs.space_reads.extend(reads.space_reads.clone());
                vs.colls.extend(reads.colls);
                vs.listings.extend(reads.listings);
            }
        }
        // What the requirement read of the workspace, each field once: what reading it again
        // waits on. A requirement that read the clock, the window's space or the person's view
        // state reads beyond the workspace, and is read again whatever changes.
        let mut at = reads.reads.clone();
        at.sort_unstable();
        at.dedup();
        let beyond = reads.changes_at.is_some()
            || !reads.state_reads.is_empty()
            || !reads.space_reads.is_empty();
        Ok((
            (!reason.is_empty()).then_some(reason),
            Reading { reads: at, beyond },
        ))
    }

    /// Why the host publishes the action `action`, bound with `args` in a view, as unable to run
    /// now: the reason in the person's words, or `None` while it can, or when its host keeps
    /// nothing of it. A Rust app's action states this in its resource's contract
    /// ([`crate::unavailable`]), and the action layer refuses a press of it with the same
    /// reason; a control drawn from this says so before the person presses it.
    pub(crate) fn refused_now(&self, action: &str, args: &[Value]) -> Option<String> {
        // The view that drew the control runs again when the host says something different of
        // an action: what it read here is that statement, whatever the action.
        let key = unavailable_key();
        let generation = self.view_states.borrow().generation(&key);
        self.note_state_read(key, generation, &Value::none());
        let unavailable = self.unavailable.borrow();
        if let Some(reason) = unavailable.get(action) {
            return Some(reason.to_owned());
        }
        // A verb a resource publishes without a package declaring it is held under the address
        // the resource and the verb make, and the resource is the action's first argument.
        let Value::Ref(target) = args.first()? else {
            return None;
        };
        unavailable
            .get(&crate::unavailable::address_key(
                &target.target.id_string(),
                action,
            ))
            .map(str::to_owned)
    }

    /// The person the code running is for: whom an action offered now would be offered to.
    fn viewer_here(&self) -> HResult<Actor> {
        let frames = self.frames.borrow();
        match frames.deciding().map(|f| &f.kind) {
            Some(FrameKind::View(vs)) => Ok(vs.viewer.clone()),
            Some(FrameKind::Action(state)) => Ok(state.invoker.clone()),
            _ => trap("an action is offered only in a view or an action"),
        }
    }

    /// The `present` node the presentation view `view` builds for `target`, rendered as part
    /// of the running view: what it read is the running view's too.
    fn present(&self, view: &str, target: &RefValue) -> HResult<Option<crate::view::UiNode>> {
        let (space, window, viewer, depth) = {
            let frames = self.frames.borrow();
            match frames.deciding().map(|f| &f.kind) {
                Some(FrameKind::View(vs)) => (vs.space, vs.window.clone(), vs.viewer.clone(), 1),
                _ => return trap("`present` draws only in a view"),
            }
        };
        let view_target = self.view_target(view).map_err(|e| e.to_string())?;
        let offer = Offer {
            space,
            viewer: &viewer,
            window: &window,
            depth,
        };
        let rendered = self
            .render_at(&view_target, &[Value::Ref(target.clone())], offer, None)
            .map_err(|e| e.to_string())?;
        self.note_reads(rendered.reads.iter().cloned());
        self.note_time(rendered.changes_at);
        {
            let mut frames = self.frames.borrow_mut();
            if let Some(vs) = frames.view_mut() {
                vs.state_reads.extend(rendered.state_reads.iter().cloned());
                vs.state_seen.extend(rendered.state_seen.iter().cloned());
                vs.space_reads.extend(rendered.space_reads.iter().cloned());
                if rendered.person_reads {
                    vs.read_person();
                }
            }
        }
        Ok(Some(rendered.root))
    }
}

/// What the presentation `node` says of the action it presents: the label it is called there,
/// the icon beside it, and whether the state it toggles is on.
fn presentation_of(node: &crate::view::UiNode) -> Presentation {
    let text = |prop: &str| match node.props.get(prop) {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    };
    Presentation {
        label: text("label"),
        icon: text("icon"),
        on: match node.props.get("on") {
            Some(Value::Bool(flag)) => Some(*flag),
            Some(Value::Int(flag)) => Some(*flag != 0),
            _ => None,
        },
    }
}

/// The run `run` as a `host.Run`: its group, the work it is a run of, and what it was asked.
fn run_value(run: &crate::store::Run) -> Value {
    Value::Tuple(vec![
        Value::Text(run.id.clone()),
        Value::Text(run.of().to_owned()),
        Value::Text(run.title.clone()),
    ])
}

/// What the version `version` of an app's own store records of the act it is one change of: who
/// made it, the run it was made in, the gesture it is one keystroke of, and the invocation it ran
/// in. The changes of one run, one gesture or one invocation are one step; a change naming none
/// of them folds beside another the same person made.
fn step_facts(version: &crate::store::Version) -> StepFacts<'_> {
    StepFacts {
        who: version.who.as_ref().map(Actor::id),
        run: version.run.as_ref().map(|run| run.id.as_str()),
        gesture: version.gesture.as_deref(),
        invocation: version.invocation.as_deref(),
    }
}

/// The acts the versions of one step (oldest first) are, each a run of them in order: versions
/// of one change (one command over many items), of one gesture (the keystrokes of one burst of
/// typing), or of one invocation (one action and the actions it called, which the store writes
/// a burst of keystrokes as), are one act.
fn acts_of(step: &[crate::store::Version]) -> Vec<&[crate::store::Version]> {
    let mut acts = Vec::new();
    let mut start = 0;
    for (at, pair) in step.windows(2).enumerate() {
        let [before, next] = pair else { continue };
        let continues = before.change == next.change
            || (before.gesture.is_some() && before.gesture == next.gesture)
            || (before.invocation.is_some() && before.invocation == next.invocation);
        if !continues {
            acts.push(step.get(start..=at).unwrap_or_default());
            start = at.saturating_add(1);
        }
    }
    if start < step.len() {
        acts.push(step.get(start..).unwrap_or_default());
    }
    acts
}

/// How long after one step the next one by the same hand still joins its visit: a person's
/// steps moments apart read as one visit, under the face of the step that opened it.
const VISIT_SECONDS: i64 = 60 * 60;

/// Whether a step whose last version is `next` opens a visit of its own under `above`, the step
/// history lists just before it (newer): another hand's, or made [`VISIT_SECONDS`] or more after
/// it. The newest step opens the visit history reads from it.
fn opens_visit(above: &crate::store::Version, next: &crate::store::Version) -> bool {
    if above.who != next.who {
        return true;
    }
    match (
        tilolang::calendar::instant(&above.at),
        tilolang::calendar::instant(&next.at),
    ) {
        (Some(above), Some(next)) => above.saturating_sub(next) >= VISIT_SECONDS,
        _ => true,
    }
}

impl Core {
    /// What a value as `c.before` and `c.after` show it says as text, where it is part of a
    /// phrase (an entry of a map, a row's line): a person by name, a case by its label, a day
    /// or a time of day as the host writes it, a list one item after another.
    pub(crate) fn said(&self, shown: &Value) -> String {
        match shown {
            Value::List(items) => items
                .iter()
                .map(|item| self.said(item))
                .collect::<Vec<_>>()
                .join(", "),
            Value::Tuple(parts) => match parts.as_slice() {
                [Value::Text(kind), _, Value::Opt(Some(name))] if kind == "actor" => {
                    said_value(name)
                }
                [Value::Text(kind), held, _]
                    if kind == "date" || kind == "time" || kind == "span" =>
                {
                    let text = said_value(held);
                    self.read_person();
                    self.shown
                        .borrow()
                        .as_ref()
                        .map_or_else(|| text.clone(), |host| host.shown(kind, &text))
                }
                [_, held, _] => said_value(held),
                _ => String::new(),
            },
            Value::Actor(who) => self.name_of(who),
            other => said_value(other),
        }
    }
}

fn said_value(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => x.to_string(),
        Value::Actor(who) => who.id().to_owned(),
        _ => String::new(),
    }
}

/// A moment the log or the clock writes (`2026-11-24T09:00:00Z`), in seconds since the epoch;
/// the epoch itself for one that does not read as a moment.
fn seconds_of(at: &str) -> u64 {
    at.parse::<jiff::Timestamp>()
        .map_or(0, |t| u64::try_from(t.as_second()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::{chooser_fills, form_asks};

    fn meta() -> crate::meta::Meta {
        tilolang::compile_package(
            "app t.forms \"Forms\"\n\
             enum Colour {\n    red,\n    green\n}\n\
             type Thing {\n    name: Text\n}\n\
             action touch(t: Thing) {\n}\n",
            &tilolang::IdsLock::new(),
            &[],
        )
        .expect("the package compiles")
        .meta
    }

    /// A chooser fills the one file an action takes, or every file of a folder it takes as a
    /// `List<File>`, and nothing else: a `choice` of one such parameter is a call a view may
    /// leave that argument to the person.
    #[test]
    fn a_chooser_fills_one_file_or_the_files_of_a_folder() {
        let meta = meta();
        for ty in ["File", "List<File>"] {
            assert!(chooser_fills(&meta, ty), "{ty} is what a chooser fills");
        }
        for ty in ["Text", "Option<File>", "List<Text>", "Collection<File>"] {
            assert!(
                !chooser_fills(&meta, ty),
                "{ty} is not what a chooser fills"
            );
        }
    }

    /// A form asks for each type that has a control, and for none of the types only an
    /// argument or a default reaches: an enum of this package's plain cases, or none of what
    /// a form asks for.
    #[test]
    fn a_form_asks_for_every_type_it_has_a_control_for() {
        let meta = meta();
        for ty in [
            "Int",
            "Float",
            "Bool",
            "Text",
            "RichText",
            "Date",
            "Time",
            "Duration",
            "std.Identifier",
            "Actor",
            "Thing",
            "Option<Thing>",
            "Option<Duration>",
            "enum Colour",
            "Option<enum Colour>",
        ] {
            assert!(form_asks(&meta, ty), "a form asks for {ty}");
        }
        for ty in [
            "Bytes",
            "Response",
            "json.Value",
            "()",
            "Action",
            "View",
            "List<Text>",
            "Set<Text>",
            "Map<Text>",
            "Collection<Thing>",
            "Filter<Thing>",
            "Option<List<Text>>",
            "Option<Option<Text>>",
        ] {
            assert!(!form_asks(&meta, ty), "no form asks for {ty}");
        }
    }
}
