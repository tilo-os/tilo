//! What a call that waits for a person's yes says about itself, and how the
//! questions that wait for a person are listed.
//!
//! A call the caller's grants leave to a person is refused by its provider
//! with [`super::ActionCallError::ConfirmationRequired`], carrying
//! [`AskedFacts`]: what the person is shown. The dispatch keeps the call as
//! its own `tilo.invocations` record in status asked, readable by the caller
//! and the person asked, and that record is the question: there is no store
//! of asks beside it. The person answers it with the record's `resolve`
//! action; on approve the dispatch admits the same call again, bound to that
//! record, and a provider reads that it was approved
//! ([`super::InvokeRequest::approval`]).
//!
//! The reading of a workspace's invocations carries each asked record a person may answer as
//! an [`Asked`] row.
//!
//! The person answers with `<record>#`[`RESOLVE`] ([`Resolve`]), which tilo-remote-actions'
//! `AskedStore` admits: only the person the record asks, only while it is asked, and at most once. An approve hands
//! the call back to the dispatch that keeps it ([`AskedDispatch`]), which admits it again under
//! its id for its original caller, checking that caller's grants as they stand then.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::RemoteActionTarget;

/// What a frame carrying an approve no resolve handed back is refused with
/// ([`ApprovalsHanded::admits_approval`]).
pub const FORGED: &str = "This call carries an approve its person did not give";

/// Where the approves a person gave are kept: the asked records a host keeps
/// (tilo-remote-actions' `AskedStore`), which hand an approved call back to its dispatch.
pub trait ApprovalsHanded: Send + Sync {
    /// Whether `request`, arriving as a frame from outside a dispatch, may carry the person's
    /// approve it carries: only the call a resolve of its record approved and handed back,
    /// byte for byte the same, under the same id, and once. A frame that carries an approve
    /// this does not admit is refused whole, never run without it: a caller cannot approve
    /// its own call. A frame that carries none is admitted as it is.
    fn admits_approval(&self, request: &super::InvokeRequest) -> bool;
}

/// Admit `request`, a caller's frame, as its approve stands: refused where it carries an
/// approve `store` did not hand back ([`ApprovalsHanded::admits_approval`]), or any approve
/// where no store keeps asked records here.
///
/// # Errors
/// [`FORGED`], refused.
pub fn admit_frame(
    store: Option<&dyn ApprovalsHanded>,
    request: &super::InvokeRequest,
) -> Result<(), super::ActionCallError> {
    if request.approval().is_none() || store.is_some_and(|store| store.admits_approval(request)) {
        Ok(())
    } else {
        Err(super::ActionCallError::Refused {
            reason: FORGED.to_owned(),
        })
    }
}

/// What a resolve from anything but the system's own confirmation is refused with: the
/// person's shell asks them.
pub const CONFIRMED_BY_THE_SYSTEM: &str =
    "Only you answer this, where Tilo asks you on your screen";

/// Answer an asked record: `<record>#resolve` with a [`Resolve`], on the
/// [`super::WORKSPACE_INVOCATIONS_PROVIDER`] provider.
pub const RESOLVE: &str = "resolve";
/// What an asked invocation the person declined ends with: cancelled, its message this.
pub const DECLINED: &str = "declined";
/// The phase of an invocation's progress while it waits in its asked record: its message
/// names the record (`<workspace>/<record>`).
pub const ASKED_PHASE: &str = "asked";

/// One fact the person reads before answering: a label and its value, as a
/// reviewer reads it, long values cut and secrets withheld.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub label: String,
    pub value: String,
}

impl Fact {
    #[must_use]
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// One record an action writes besides its own, as its declaration says it: the app by the
/// name a person reads, and what the step does there in their words, with the step's own
/// app, kind and verb for a caller that decides on them rather than reads them
/// ([`crate::ActionDescriptor::effects`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredEffect {
    /// The app that keeps the record, by the name it shows.
    pub app: String,
    /// What the action's step does there, in the person's words.
    pub what: String,
    /// The app's id, as the declaration names it.
    #[serde(default)]
    pub app_id: String,
    /// The record's kind (`passwords.workspace-vault`).
    #[serde(default)]
    pub kind: String,
    /// The verb the step runs there.
    #[serde(default)]
    pub verb: String,
}

impl DeclaredEffect {
    /// The step `step` of a declaration on the app `app_id`, whose display name is `app` and
    /// whose verb `what` does there, in the person's words.
    #[must_use]
    pub fn new(
        app: impl Into<String>,
        what: impl Into<String>,
        step: &crate::ActionEffect,
    ) -> Self {
        Self {
            app: app.into(),
            what: what.into(),
            app_id: step.app.clone(),
            kind: step.kind.clone(),
            verb: step.verb.clone(),
        }
    }
}

/// One argument an action shows the person before they answer its ask, as
/// its declaration names it: the parameter, optionally one field of it, and
/// how its value reads. Admission fills the ask's [`Fact`]s from the call's
/// arguments with these, so the card shows what the call would do without
/// asking the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// The parameter, by its declared name; it is also the fact's label.
    pub param: String,
    /// One field of the parameter's value, when only that field is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default)]
    pub render: ShownAs,
}

/// How a shown value reads on the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShownAs {
    /// Plain text, cut when long.
    #[default]
    Text,
    /// A list of addresses (mail recipients, members), each its own line.
    Addresses,
    /// A long value (a message body) shown folded, opened on request.
    Long,
    /// A value the person must not read on the card: shown withheld.
    Secret,
}

/// Who a member is, by id and by the name the person knows them under.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// Who asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AskedBy {
    /// An agent, working in a turn or on its own, or a key a person's calls came in on: the
    /// member the workspace names each of them by.
    Agent(Named),
    /// An app's code, by the app and its title, and who wrote it.
    App {
        app: String,
        title: String,
        #[serde(default)]
        author: Option<Named>,
    },
    /// A device of the person's, or the server that keeps their workspaces.
    Device(Named),
    /// A program outside Tilo on the device (a Linux program reaching the session through the
    /// desktop portal, polkit or `NetworkManager`), by its name and the app id it gives, if any.
    Program {
        name: String,
        #[serde(default)]
        app_id: Option<String>,
    },
}

impl Default for AskedBy {
    fn default() -> Self {
        Self::Device(Named::default())
    }
}

/// What a call that waits for a person's yes shows them: what the asked
/// record keeps beside the call itself, and what a [`Asked`] row lists.
/// Every part is written, empty or not: a refusal travels by position.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskedFacts {
    /// Who asks.
    pub by: AskedBy,
    /// What is asked, in the asker's words where it says something of its
    /// own (a turn's question); empty where the action's name says it.
    #[serde(default)]
    pub words: String,
    /// The record the call acts on, by its name, where it names one.
    #[serde(default)]
    pub on: Option<String>,
    /// What the person reads before answering, in order.
    #[serde(default)]
    pub facts: Vec<Fact>,
    /// The records the called action writes besides its own, as it declares them
    /// ([`crate::ActionDescriptor::effects`]): each app by the name a person reads, and what the
    /// step does there in their words. Empty for an action that writes only its own resource,
    /// which says nothing at all of what it writes.
    #[serde(default)]
    pub effects: Vec<DeclaredEffect>,
    /// Whether the call takes away what Undo does not bring back.
    #[serde(default)]
    pub destructive: bool,
    /// A question's choices, where the person answers with one of them
    /// rather than yes or no.
    #[serde(default)]
    pub choices: Vec<String>,
    /// The action's name, as the person reads it on the answer that runs the call (`Add a
    /// device`), and the row's own name: the asking view names its answer with it, and a name
    /// the answer says alone. Empty where the verb or the action's id names the answer, which
    /// the row fills in from them.
    #[serde(default)]
    pub name: String,
    /// The action's verb alone (`set`), or the phrase it declares for always:
    /// "Always let {asker} {verb} {plural}".
    #[serde(default)]
    pub verb: String,
    /// The plural of the resource type the action is on (`alarms`), which
    /// "always" is offered for; `None` where it is not offered.
    #[serde(default)]
    pub plural: Option<String>,
    /// The conversation a turn's question belongs to, by its address.
    #[serde(default)]
    pub conversation: Option<String>,
    /// What the person types or records with their answer, in order: the approve carries one
    /// entry per take ([`Resolve::typed`]). A take is a value the call needs that is none of its
    /// arguments; changing an argument is a field of [`Self::form`].
    #[serde(default)]
    pub takes: Vec<Take>,
    /// The action whose own call by the person answers this, `<provider>/<resource>#<action>`,
    /// where what they type is kept by that action (a password the vault keeps): the asking
    /// view opens its form, filled from [`Self::facts`], and nothing they type passes through
    /// the record.
    #[serde(default)]
    pub answered_by: Option<String>,
    /// Why the answer before this one did not do (a password that did not open it), shown at
    /// the takes. Each attempt is a record of its own.
    #[serde(default)]
    pub retry: Option<String>,
    /// The files or folder the person picks with their answer, where the asker wants some.
    #[serde(default)]
    pub files: Option<FilesAsked>,
    /// Whether the person picks any number of [`Self::choices`] ([`Resolve::chosen`]) rather
    /// than one ([`Resolve::choice`]).
    #[serde(default)]
    pub many: bool,
    /// The resource type the action is on, by its id (`clocks.alarm`): what a grant given
    /// with the answer is scoped to. Empty where the call is on no resource type.
    #[serde(default)]
    pub kind: String,
    /// What the action is able to do, as its contract declares it: the kind of action a grant
    /// given with the answer allows. `None` where nothing declares it, and then no grant is
    /// offered.
    #[serde(default)]
    pub effect: Option<crate::ActionKind>,
    /// What the person may change in the call's arguments before they approve it, as the
    /// action's contract draws them ([`crate::Draft::render`]): each field they may change, by
    /// its path in the arguments, with its value as asked. Empty where nothing may change.
    /// A field here changes one of the call's arguments; a take ([`Self::takes`]) is a value
    /// the call needs that is none of its arguments.
    #[serde(default)]
    pub form: Vec<crate::DraftField>,
    /// What declining is called where it does something of its own (`Keep` the workspace, `Don't
    /// add` the program): the asking view words its way out with it. `None` where declining only
    /// says no.
    #[serde(default)]
    pub decline: Option<String>,
    /// A picture of what is asked about, as a `data:` URL the asking view shows beside who asks:
    /// a downloaded program's own artwork. `None` for none.
    #[serde(default)]
    pub picture: Option<String>,
}

/// The dispatch a call only the person's root signs is kept under, made on a device that keeps
/// none: its record waits in the workspace for one of their devices that keeps it, which asks
/// them once, takes it ([`KeptAsk::taken`]), runs it under the root and writes how it went into
/// the record ([`KeptAsk::outcome`]).
pub const AT_ROOT: &str = "at-root";

/// What answering a call kept for a device that keeps the person's root is refused with on a
/// device that keeps none.
pub const ANSWERED_AT_ROOT: &str = "This is answered on a device of yours that keeps your identity";

/// One thing the person types, or records, with their answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Take {
    pub label: String,
    /// Whether what is typed is a secret (a password, a passphrase): never written to the
    /// record, its history or a log, handed only to the asker on the device that asked, and
    /// never filled in beforehand. It may be answered empty.
    #[serde(default)]
    pub secret: bool,
    /// Whether a secret is shown while it is typed.
    #[serde(default)]
    pub shown: bool,
    /// What the field holds before the person types; never for a secret.
    #[serde(default)]
    pub initial: Option<String>,
    /// Whether the person presses a key chord rather than typing (a shortcut).
    #[serde(default)]
    pub chord: bool,
}

/// The files or folder an ask has the person pick, in the system's file picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesAsked {
    pub mode: FilesMode,
    /// Whether more than one may be picked.
    #[serde(default)]
    pub many: bool,
    /// The types offered to pick among, each by its label and file name patterns.
    #[serde(default)]
    pub types: Vec<FileType>,
    /// The name a file being saved is suggested under.
    #[serde(default)]
    pub name: Option<String>,
    /// The folder the picker opens in.
    #[serde(default)]
    pub folder: Option<String>,
}

/// Whether the person picks files to open, a place to save one, or a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesMode {
    Open,
    Save,
    Folder,
}

/// A type of file offered in the picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileType {
    pub label: String,
    pub patterns: Vec<String>,
}

impl AskedFacts {
    /// Whether this ask is answered only on the device that asked it: it takes a secret, or
    /// files, which only that device's own picker and its asker may see.
    #[must_use]
    pub fn answered_where_asked(&self) -> bool {
        self.files.is_some() || self.takes.iter().any(|take| take.secret)
    }

    /// Facts about a call by `by` that show nothing beyond its action.
    #[must_use]
    pub fn by(by: AskedBy) -> Self {
        Self {
            by,
            ..Self::default()
        }
    }

    /// With `fact` added after the others.
    #[must_use]
    pub fn with_fact(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.facts.push(Fact::new(label, value));
        self
    }

    /// What a run's failure for want of the person's answer states in its
    /// `details`: these facts, as JSON.
    #[must_use]
    pub fn to_details(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// The facts a run's failure states in its `details`; none where it
    /// states none.
    #[must_use]
    pub fn from_details(details: Option<&serde_json::Value>) -> Self {
        details
            .cloned()
            .and_then(|details| serde_json::from_value(details).ok())
            .unwrap_or_default()
    }

    /// The value of the fact labelled `label`.
    #[must_use]
    pub fn fact(&self, label: &str) -> Option<&str> {
        self.facts
            .iter()
            .find(|fact| fact.label == label)
            .map(|fact| fact.value.as_str())
    }
}

/// A `tilo.invocations` record, by the workspace it is in and its address there.
///
/// Which record it is is its workspace and address alone; [`Self::device`] says where it was
/// asked, and plays no part in naming it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordRef {
    pub workspace: String,
    pub record: String,
    /// The device that asked, by its id, for an ask answered only there
    /// ([`AskedFacts::answered_where_asked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

impl PartialEq for RecordRef {
    fn eq(&self, other: &Self) -> bool {
        self.workspace == other.workspace && self.record == other.record
    }
}

impl Eq for RecordRef {}

impl PartialOrd for RecordRef {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Ordered as it is named: by its workspace, then its address there.
impl Ord for RecordRef {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.workspace, &self.record).cmp(&(&other.workspace, &other.record))
    }
}

impl std::hash::Hash for RecordRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.workspace.hash(state);
        self.record.hash(state);
    }
}

impl RecordRef {
    /// How `invocation` stands while its person is asked about it in this record: under way,
    /// with nothing of it done, its phase saying so ([`ASKED_PHASE`]) and its message naming
    /// the record.
    #[must_use]
    pub fn waiting(&self, invocation: crate::InvocationId) -> crate::InvocationUpdate {
        self.waiting_in(invocation, ASKED_PHASE)
    }

    /// [`Self::waiting`] for a call handed on to a device that keeps the person's root
    /// ([`AT_ROOT`]): only their answer there moves it, so its caller is told at once.
    #[must_use]
    pub fn handed_on(&self, invocation: crate::InvocationId) -> crate::InvocationUpdate {
        self.waiting_in(invocation, AT_ROOT)
    }

    fn waiting_in(&self, invocation: crate::InvocationId, phase: &str) -> crate::InvocationUpdate {
        crate::InvocationUpdate::Progress {
            invocation,
            sequence: 1,
            phase: phase.to_owned(),
            completed: None,
            total: None,
            message: Some(format!("{}/{}", self.workspace, self.record)),
        }
    }

    /// The record `update` says its invocation waits in for its person ([`Self::waiting`]):
    /// `None` for an update that says anything else.
    #[must_use]
    pub fn waited_in(update: &crate::InvocationUpdate) -> Option<Self> {
        let crate::InvocationUpdate::Progress {
            phase,
            message: Some(message),
            ..
        } = update
        else {
            return None;
        };
        if phase != ASKED_PHASE && phase != AT_ROOT {
            return None;
        }
        let (workspace, record) = message.split_once('/')?;
        Some(Self {
            workspace: workspace.to_owned(),
            record: record.to_owned(),
            device: None,
        })
    }
}

/// What writes a call that waits for a person's yes as its own invocation
/// record in status asked: the workspace's store, which the host hands
/// whoever answers callers.
pub trait AskedRecords: Send + Sync {
    /// Write the call `request` that `caller` made, which needs the yes of
    /// `facts.by`'s person, as its `tilo.invocations` record in status asked
    /// in `workspace`, read by the caller and the person asked: its address.
    ///
    /// # Errors
    /// Why it could not be written, in words its caller reads.
    fn write_asked(
        &self,
        workspace: &str,
        caller: &super::Caller,
        request: &super::InvokeRequest,
        facts: &AskedFacts,
    ) -> Result<RecordRef, String>;

    /// Every asked record `person` (their root key) may answer, across the
    /// workspaces here, oldest first.
    fn asked_of(&self, person: &[u8; 32]) -> Vec<Asked>;

    /// Answered once an asked record here changes: what a live listing of
    /// [`Self::asked_of`] waits on before it reads again.
    fn changed(&self) -> super::Pending<()>;
}

/// A person's approve of an asked record, as the call kept in it reads it
/// when the dispatch admits it again ([`super::InvokeRequest::approval`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// The asked record.
    pub record: RecordRef,
    /// The choice they picked, by its place among [`AskedFacts::choices`],
    /// for a question that offers choices.
    pub choice: Option<usize>,
    /// The choices they picked, for a question that offers many ([`AskedFacts::many`]).
    #[serde(default)]
    pub chosen: Vec<usize>,
    /// What they typed, one entry per take ([`AskedFacts::takes`]). Kept in memory only and
    /// wiped when dropped: it never travels in a frame, so it reaches the asker only on the
    /// device that asked.
    #[serde(skip)]
    pub typed: Vec<Zeroizing<String>>,
    /// The files they picked, as URIs ([`AskedFacts::files`]).
    #[serde(default)]
    pub files: Vec<String>,
    /// The arguments as the person changed them before approving ([`Resolve::edits`]): the
    /// call carries exactly these, and is the same call as the one kept with them in place of
    /// its own ([`same_call`]). `None` where they changed nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Box<serde_json::Map<String, serde_json::Value>>>,
}

impl Approval {
    /// The approve of `record`, picking `choice` where it offers choices, and nothing more.
    #[must_use]
    pub fn new(record: RecordRef, choice: Option<usize>) -> Self {
        Self {
            record,
            choice,
            chosen: Vec::new(),
            typed: Vec::new(),
            files: Vec::new(),
            arguments: None,
        }
    }
}

/// The resource type a device of the person's asks to add another on: the one question a
/// device is answered "always" for, and then for [`DEVICE_ADD_SPAN_MS`] alone.
pub const DEVICES_KIND: &str = "tilo.device.devices";
/// How long a device the person lets add their devices may: a day.
pub const DEVICE_ADD_SPAN_MS: u64 = 24 * 60 * 60 * 1000;

/// An answer a person may give an asked record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Offer {
    #[default]
    Approve,
    Decline,
    /// Approve, and grant the asker the action on every resource of its type.
    ApproveAndGrant,
}

impl Offer {
    /// What a question showing `facts` offers, in the order they are shown: approve, approve
    /// and grant where there is a resource type to name and an agent or an app to grant it
    /// to, or a device of the person's asking to add another ([`DEVICES_KIND`]), and decline.
    #[must_use]
    pub fn of(facts: &AskedFacts) -> Vec<Self> {
        let mut offers = vec![Self::Approve];
        let devices = facts.kind == DEVICES_KIND;
        let grantable = match facts.by {
            AskedBy::Device(_) => devices,
            AskedBy::Program { .. } => false,
            AskedBy::Agent(_) | AskedBy::App { .. } => !devices,
        };
        if facts.plural.is_some() && facts.choices.is_empty() && grantable {
            offers.push(Self::ApproveAndGrant);
        }
        offers.push(Self::Decline);
        offers
    }
}

/// The arguments of [`RESOLVE`]: the person's answer, and for a question that offers choices
/// the one they picked, by its place among [`AskedFacts::choices`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resolve {
    pub resolution: Offer,
    #[serde(default)]
    pub choice: Option<usize>,
    /// The choices picked, for a question that offers many ([`AskedFacts::many`]).
    #[serde(default, deserialize_with = "none_is_empty")]
    pub chosen: Vec<usize>,
    /// What the person typed, one entry per take, in order ([`AskedFacts::takes`]). A secret
    /// one is never written anywhere: the record and its history keep the answer without it.
    #[serde(default, deserialize_with = "none_is_empty")]
    pub typed: Vec<String>,
    /// The files picked, as URIs ([`AskedFacts::files`]).
    #[serde(default, deserialize_with = "none_is_empty")]
    pub files: Vec<String>,
    /// What the person changed in the call before approving, each a field of
    /// [`AskedFacts::form`] set to what they wrote: the call runs with its arguments so changed,
    /// admitted again as a fresh call with them would be, so the action's own contract checks
    /// them. Only with an approve.
    #[serde(
        default,
        deserialize_with = "none_is_empty",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub edits: Vec<crate::DraftEdit>,
    /// The grant the answer gives ([`AskedGrants`]), or what the call goes on with
    /// ([`AskedDispatch::signed_with_yes`]), as the answering device signed it, each hex-encoded:
    /// sent once the host asked that device to sign it
    /// ([`super::ActionCallError::SignatureRequired`]). Under [`super::SIGNED_ARGUMENT`].
    #[serde(
        default,
        deserialize_with = "none_is_empty",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub signed: Vec<String>,
}

/// A list a caller left out as nothing (`null`, as a view passes an option it did not give)
/// read as an empty one.
fn none_is_empty<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

impl Resolve {
    /// This answer as the record and its history may keep it: what was typed for a secret
    /// take of `facts` left out.
    #[must_use]
    pub fn kept(&self, facts: &AskedFacts) -> Self {
        let typed = self
            .typed
            .iter()
            .enumerate()
            .filter(|(at, _)| facts.takes.get(*at).is_none_or(|take| !take.secret))
            .map(|(_, typed)| typed.clone())
            .collect();
        Self {
            typed,
            ..self.clone()
        }
    }
}

/// Go on where the person approved `request`; else refuse it until they do, showing them
/// `facts`: what a provider whose action needs their yes does, and all it does. The dispatch
/// that carried the call keeps it as its asked record, and an approve brings it back once,
/// the same call, carrying [`super::InvokeRequest::approval`].
///
/// # Errors
/// [`super::ActionCallError::ConfirmationRequired`] with `facts`, for a call nobody approved.
pub fn approved_or_asks(
    request: &super::InvokeRequest,
    facts: impl FnOnce() -> AskedFacts,
) -> Result<(), super::ActionCallError> {
    if request.approval().is_some() {
        Ok(())
    } else {
        Err(super::ActionCallError::asks(facts()))
    }
}

/// Whether `target` answers an asked record ([`RESOLVE`]).
#[must_use]
pub fn is_resolve(target: &RemoteActionTarget) -> bool {
    target.provider == super::WORKSPACE_INVOCATIONS_PROVIDER && target.address.action == RESOLVE
}

/// The person a call by `caller` asks when it waits for a yes: the person it acts for, else
/// the person calling. Never the person of the device that carried the connection.
#[must_use]
pub fn asked_person(caller: &super::Caller) -> Option<String> {
    caller
        .acting_for_person()
        .or_else(|| caller.acting().person_id())
        // A device a host placed acts for nobody, and the host that placed it acts for its
        // person: what it holds for that person is put to them.
        .map(str::to_owned)
        .or_else(|| {
            caller
                .placed_records()
                .map(|placed| hex::encode(placed.person()))
        })
        .filter(|person| !person.is_empty())
}

/// The person `caller` answers as: a person acting themselves, or a view acting for the
/// person it was opened for. An agent, a bot, an automation or an app answers for nobody,
/// whoever it acts for: the confirmation is always the system's.
#[must_use]
pub fn answering_person(caller: &super::Caller) -> Option<&str> {
    let acting = caller.acting();
    if acting.is_agent() || acting.is_bot() || acting.is_automation() || acting.app.is_some() {
        return None;
    }
    acting.person_id().filter(|person| !person.is_empty())
}

/// Whether `call` is the call `kept`: the same target and the same arguments, as they travel.
/// Where `call` carries a person's approve that changed the arguments ([`Approval::arguments`]),
/// it is the kept call with those in place of its own, and with the arguments its record kept
/// none of ([`KeptAsk::sealed`]), which the approve never shows, as `kept` carries them.
#[must_use]
pub fn same_call(kept: &super::InvokeRequest, call: &super::InvokeRequest) -> bool {
    let value = |target: &super::RemoteActionTarget, argument: &super::InvokeArgument| {
        serde_json::to_value((target, argument)).ok()
    };
    let edited = call
        .approval()
        .and_then(|approval| approval.arguments.as_deref().cloned())
        .map(|mut edited| {
            if let (super::InvokeArgument::Json(kept), super::InvokeArgument::Json(sent)) =
                (&kept.argument, &call.argument)
            {
                for name in sent.keys() {
                    if !edited.contains_key(name)
                        && let Some(value) = kept.get(name)
                    {
                        edited.insert(name.clone(), value.clone());
                    }
                }
            }
            super::InvokeArgument::Json(edited)
        });
    let kept = value(&kept.target, edited.as_ref().unwrap_or(&kept.argument));
    matches!((kept, value(&call.target, &call.argument)), (Some(a), Some(b)) if a == b)
}

/// What an ask card this device rendered showed its person, kept by its record ([`shown`]):
/// the workspace the asked call names (its `workspace` fact) and the name it was shown by, and
/// a hash of every fact it showed. What their yes has this device sign is what it showed: a
/// deletion names this workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardShown {
    pub workspace: Option<String>,
    pub workspace_name: Option<String>,
    pub arguments: [u8; 32],
}

impl CardShown {
    /// What the card `asked` shows.
    #[must_use]
    pub fn of(asked: &Asked) -> Self {
        let facts = &asked.facts.facts;
        Self {
            workspace: facts
                .iter()
                .find(|fact| fact.label == "workspace")
                .map(|fact| fact.value.clone()),
            workspace_name: asked.facts.on.clone(),
            arguments: super::argument_digest(serde_json::to_string(facts).ok().as_deref()),
        }
    }
}

/// How many cards a device keeps what it showed of: more than wait for anyone at once.
const SHOWN_KEPT: usize = 1024;

/// What this device showed of each ask card it rendered, by its record, with when it was asked.
static SHOWN: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (u64, CardShown)>>,
> = std::sync::LazyLock::new(Default::default);

/// Keep what the ask card `asked` shows its person on this device, as its rows are read to be
/// shown: a yes to it has this device sign only what it showed.
pub fn shown(asked: &Asked) {
    use tilo_lock::MutexRecover as _;
    let mut kept = SHOWN.lock_recover();
    if kept.len() >= SHOWN_KEPT
        && !kept.contains_key(&asked.record.record)
        && let Some(oldest) = kept
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(record, _)| record.clone())
    {
        kept.remove(&oldest);
    }
    kept.insert(
        asked.record.record.clone(),
        (asked.asked_at_ms, CardShown::of(asked)),
    );
}

/// What this device showed of the ask card of `record`, where it rendered one.
#[must_use]
pub fn shown_of(record: &str) -> Option<CardShown> {
    use tilo_lock::MutexRecover as _;
    SHOWN
        .lock_recover()
        .get(record)
        .map(|(_, shown)| shown.clone())
}

/// The dispatch that keeps a call waiting in its asked record, as the person's answer reaches
/// it: the only place a call carrying their approve is admitted again.
pub trait AskedDispatch: Send + Sync {
    /// What this dispatch needs, beside the call and its caller, to admit `invocation` again
    /// once it no longer remembers it (the host restarted): kept with its record.
    fn context(&self, invocation: super::InvocationId) -> serde_json::Value;

    /// The window a person's press asked `invocation` in, where it did, and the control the
    /// press answered: kept with its record, so the question stands beside it. `None` for a call
    /// no press asked (an agent's).
    fn pressed(&self, invocation: super::InvocationId) -> Option<Pressed> {
        let _ = invocation;
        None
    }

    /// Admit `request` again under its id for `caller`, who asked for it, carrying the person's
    /// approve ([`super::InvokeRequest::approval`]): only where it still waits in its asked
    /// record for the same call, or, where this dispatch no longer remembers it, as a new call
    /// under that id, with `context` ([`Self::context`]). It runs under `caller`'s grants as
    /// they stand now, and how it goes reaches `caller` as every invocation of theirs does.
    ///
    /// # Errors
    /// Why it was not admitted again.
    fn readmit(
        &self,
        caller: &super::Caller,
        request: super::InvokeRequest,
        context: &serde_json::Value,
    ) -> Result<(), super::ActionCallError>;

    /// End `invocation`, which `caller` asked for, declined by the person: `caller` is told so.
    /// One this dispatch no longer remembers ended already.
    ///
    /// # Errors
    /// Why it could not be ended.
    fn declined(
        &self,
        caller: &super::Caller,
        invocation: super::InvocationId,
    ) -> Result<(), super::ActionCallError>;

    /// Whether this dispatch runs nothing on its person's answer: the asker makes the call again
    /// itself (an app's own process), so the answer is the grant that call is decided by. Its
    /// person's approve then writes a grant for one use, and their decline a refusal, both where
    /// their app permissions show and change them.
    fn runs_nothing(&self) -> bool {
        false
    }

    /// What the device `answering` answers on signs with its person's yes to `request`, before
    /// the call goes on: something only a device of theirs may sign, which this dispatch's
    /// device does not sign for them (the deletion of a workspace whose host is another
    /// device). Their approve is refused with [`super::ActionCallError::SignatureRequired`]
    /// while `signed` ([`Resolve::signed`]) is empty; once that device signed it, the call goes
    /// on with the arguments answered here, which carry it as the action takes it
    /// ([`Approval::arguments`]). `None` for a call that needs nothing signed.
    fn signed_with_yes(
        &self,
        request: &super::InvokeRequest,
        answering: &super::Caller,
        signed: &[String],
    ) -> Option<Result<serde_json::Map<String, serde_json::Value>, super::ActionCallError>> {
        let _ = (request, answering, signed);
        None
    }

    /// End `invocation`, which `caller` asked for, withdrawn by whoever asked it before its
    /// person answered (tilo-remote-actions' `AskedStore::withdraw`): it ends cancelled, saying `message`.
    fn withdrawn(&self, caller: &super::Caller, invocation: super::InvocationId, message: &str) {
        let _ = (caller, invocation, message);
    }
}

/// The action of a record's read the person is asked about: an app's join of another app's
/// record, waiting as `<record>#read` in its asked record ([`AskedReads`]).
pub const READ: &str = "read";

/// Where a read the person is asked about waits for them: as its asked record, an invocation of
/// the record's [`READ`] that they answer as every asked call.
pub trait AskedReads: Send + Sync {
    /// Keep `caller`'s read of `address`, which the app `app` reads for them, as its asked record
    /// showing `facts`: allowed once the person approves it, refused when they decline it or
    /// it is withdrawn.
    fn ask_read(
        &self,
        caller: &super::Caller,
        app: &str,
        address: &super::ResourceAddress,
        facts: AskedFacts,
    ) -> super::Pending<super::Decided>;
}

/// The device's answer to a call that answers an asked record ([`RESOLVE`]), reached from a
/// connection that is not the person's own shell: an app's window, a page, a program's line.
///
/// There is one place that decides whether a caller may answer, the device's dispatch, and it
/// refuses every program with [`CONFIRMED_BY_THE_SYSTEM`]: only the person answers, where Tilo
/// asks them on their screen. A host that serves a resolve installs this on its app broker
/// (`tilo_app_host`'s `serve_asked_calls`), so an app's answer is refused there rather than kept
/// as a question nobody asked.
pub trait AskedCalls: Send + Sync {
    /// Answer `request`, the `<record>#resolve` that `caller` sent: its receipt, or why it was
    /// refused.
    fn resolve(
        &self,
        caller: &super::Caller,
        request: super::InvokeRequest,
    ) -> super::Pending<Result<super::InvocationReceipt, super::ActionCallError>>;
}

/// An asked record as the host keeps it in its own state: the call that waits, who asked it,
/// what its person is shown, and what its dispatch needs to admit it again, so the call waits
/// across the host's restarts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// A kept record grows: a build reads what a later one wrote, so unknown fields are let through.
#[serde(rename_all = "camelCase")]
pub struct KeptAsk {
    pub at: RecordRef,
    /// The person asked, their root key in hex.
    pub person: String,
    pub caller: super::KeptCaller,
    pub request: super::InvokeRequest,
    pub facts: AskedFacts,
    pub asked_at_ms: u64,
    /// The dispatch that keeps the call, by the name it gave the store.
    pub dispatch: String,
    /// What that dispatch needs to admit it again ([`AskedDispatch::context`]).
    pub context: serde_json::Value,
    /// The device that took the call to run it, its key in hex, once the person answered it
    /// there ([`AT_ROOT`]): written before it runs, so that device resumes it after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<String>,
    /// The device that keeps the person's root and asks them the call, its key in hex, once it
    /// took the record in: what tells the device that asked that the call reached the root,
    /// before the person answers it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
    /// How the call ended where it ran ([`AT_ROOT`]): what the device that asked shows, after
    /// which it forgets the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<crate::InvocationUpdate>,
    /// The call's arguments as its person changed them when they approved it
    /// ([`Resolve::edits`]), beside the call as it was asked ([`Self::request`]): what runs, and
    /// what a device that takes it again after a restart runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<serde_json::Map<String, serde_json::Value>>,
    /// The window a person's press asked it in ([`AskedDispatch::pressed`]), and the control it
    /// answered, so its question stands beside that control also after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<Pressed>,
    /// The arguments [`Self::request`] carried that the record keeps none of, those its action
    /// declares secret ([`super::secret_arguments`]), by name: their values are held in the memory
    /// of the device that asked alone, and a call kept from before it started again cannot run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sealed: Vec<String>,
    /// The device that wrote it into its workspace, by its key, and its signature over the call
    /// ([`Self::signed_bytes`]), both in hex: who asks, as a device that keeps the root reads it,
    /// whatever its facts say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_by: Option<(String, String)>,
}

impl KeptAsk {
    /// What the device that writes this record signs: where it is kept and the call it keeps.
    #[must_use]
    pub fn signed_bytes(&self) -> Vec<u8> {
        let (at, call) = (&self.at, (&self.request.target, &self.request.argument));
        let kept = serde_json::to_vec(&(&at.workspace, &at.record, call)).unwrap_or_default();
        [b"tilo kept ask v1\0".as_slice(), &kept].concat()
    }
}

/// Where a host keeps the asked records that wait, across its restarts: each kept once it is
/// written, and forgotten once it is answered, in that order. The host reads what it kept back
/// when it starts (tilo-remote-actions' `AskedStore::keep_through`).
pub trait AskedKeeping: Send + Sync {
    /// Keep `ask`'s `parts` beside the one kept under its record: the call as the device that
    /// asks writes it, once, and each mark a device puts beside it. A device writes only what it
    /// is saying, so two devices marking one call never rewrite each other's.
    fn keep(&self, ask: &KeptAsk, parts: KeptParts);

    /// Forget the record `at`: it waits no more.
    fn forget(&self, at: &RecordRef);
}

/// Which parts of a kept call [`AskedKeeping::keep`] writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptParts(u8);

impl KeptParts {
    /// The call itself, as the device that asks writes it: once, and never replaced.
    pub const ASKED: Self = Self(1 << KeptPart::Asked as u8);
    /// The device that took it in and asks the person there.
    pub const SEEN: Self = Self(1 << KeptPart::Seen as u8);
    /// The device that takes it to run it.
    pub const TAKEN: Self = Self(1 << KeptPart::Taken as u8);
    /// It ended there, with the arguments the person ran it with.
    pub const ENDED: Self = Self(
        (1 << KeptPart::Taken as u8)
            | (1 << KeptPart::Outcome as u8)
            | (1 << KeptPart::Edited as u8),
    );
    /// The person's arguments, written or cleared, with nothing else.
    pub const ANSWERED: Self = Self(1 << KeptPart::Edited as u8);

    /// Whether this write says `part`.
    #[must_use]
    pub fn has(self, part: KeptPart) -> bool {
        self.0 & (1 << part as u8) != 0
    }
}

/// One part of a kept call's record, as [`AskedKeeping::keep`] writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptPart {
    /// The call itself, as the device that asks writes it.
    Asked,
    /// The device that took it in and asks the person there.
    Seen,
    /// The device that takes it to run it.
    Taken,
    /// How it ended.
    Outcome,
    /// The arguments its person changed when they answered.
    Edited,
}

/// What writes the grant a person gives with an approve
/// ([`Offer::ApproveAndGrant`]): an ordinary grant of the workspace's policy, shown and taken
/// back as every grant is.
pub trait AskedGrants: Send + Sync {
    /// Write `grant` in `workspace`, as `giving` gives it.
    ///
    /// # Errors
    /// Why it was not written: refused where it reaches beyond what its person may grant, or
    /// [`super::ActionCallError::SignatureRequired`] until the answering device signed it.
    fn grant(
        &self,
        workspace: &str,
        giving: &Giving,
        grant: tilo_action_policy::Grant,
    ) -> super::Pending<Result<(), super::ActionCallError>>;
}

/// Who gives a grant with their answer: the person, on the device they answered on, which signs
/// it ([`Resolve::signed`]).
#[derive(Clone, Debug)]
pub struct Giving {
    /// The person, their root key in hex.
    pub person: String,
    /// The person as they answered, on their device.
    pub answering: super::Caller,
    /// The grant as that device signed it, once it has.
    pub signed: Vec<String>,
}

/// Where the call was pressed, when a person's press asked it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pressed {
    /// The device the press was on, by its id.
    pub device: String,
    pub app: String,
    /// The window's tab key, as the session publishes it (`device.Window.key`).
    pub instance: String,
    pub resource: String,
    /// Where in that window the press was, as the compositor that delivered it saw it. `None`
    /// for a press it gave no point for (a key).
    #[serde(default)]
    pub at: Option<PressPoint>,
    /// The control the press answered, where the window knew it: the question stands beside it,
    /// never over the control the person pressed. A question whose record carries it anchors
    /// there; one whose record does not falls back to [`Self::at`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<PressRect>,
}

/// A point in a window, in its logical pixels from its top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PressPoint {
    pub x: i32,
    pub y: i32,
}

/// Where a control stands in its window, in its logical pixels from the top-left corner: the
/// rect of the button, row or key the person pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PressRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// One question that waits for the person, as the reading of its workspace's invocations
/// carries it: an asked invocation record they may answer with `<record>#resolve`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    /// The record: what `resolve` is called on.
    pub record: RecordRef,
    /// The workspace the asked call acts in.
    pub workspace: String,
    /// That workspace by its name.
    pub workspace_name: String,
    /// The app whose action is asked.
    pub app: String,
    /// The action, `<app>#<action>`.
    pub action: String,
    /// Since when it waits, in milliseconds since the Unix epoch.
    pub asked_at_ms: u64,
    #[serde(default)]
    pub pressed: Option<Pressed>,
    pub offers: Vec<Offer>,
    #[serde(flatten)]
    pub facts: AskedFacts,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in a test this is the assertion")]

    use super::*;

    /// A row reads as a client binds it: camel case, its facts beside the
    /// record's own names.
    #[test]
    fn a_row_reads_as_a_client_binds_it() {
        let row = Asked {
            record: RecordRef {
                workspace: "acme".into(),
                record: "invocations/7".into(),
                device: None,
            },
            workspace: "acme".into(),
            workspace_name: "Acme".into(),
            app: "clocks".into(),
            action: "clocks#set-alarm".into(),
            asked_at_ms: 9,
            pressed: None,
            offers: Vec::new(),
            facts: AskedFacts {
                name: "Set alarm".into(),
                verb: "set".into(),
                plural: Some("alarms".into()),
                ..AskedFacts::by(AskedBy::Agent(Named {
                    id: "scout".into(),
                    name: "Scout".into(),
                }))
            }
            .with_fact("At", "07:00"),
        };
        let row = Asked {
            offers: Offer::of(&row.facts),
            ..row
        };
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "record": {"workspace": "acme", "record": "invocations/7"},
                "workspace": "acme",
                "workspaceName": "Acme",
                "app": "clocks",
                "action": "clocks#set-alarm",
                "name": "Set alarm",
                "askedAtMs": 9,
                "pressed": null,
                "offers": ["approve", "approve_and_grant", "decline"],
                "by": {"agent": {"id": "scout", "name": "Scout"}},
                "words": "",
                "on": null,
                "facts": [{"label": "At", "value": "07:00"}],
                "effects": [],
                "destructive": false,
                "choices": [],
                "verb": "set",
                "plural": "alarms",
                "conversation": null,
                "takes": [],
                "answeredBy": null,
                "retry": null,
                "files": null,
                "many": false,
                "kind": "",
                "effect": null,
                "form": [],
                "decline": null,
                "picture": null,
            })
        );
        assert_eq!(serde_json::from_value::<Asked>(json).unwrap(), row);
    }

    /// The facts travel by position as a refusal does: every part is written
    /// whether or not it holds anything.
    #[test]
    fn facts_travel_by_position() {
        let facts = AskedFacts::by(AskedBy::Device(Named {
            id: "d".into(),
            name: "Laptop".into(),
        }))
        .with_fact("To", "https://visa.example");
        let wire = postcard::to_allocvec(&facts).unwrap();
        assert_eq!(postcard::from_bytes::<AskedFacts>(&wire).unwrap(), facts);
    }

    /// Adding devices is let "always" only to a device of the person's: never to a program, nor
    /// to an agent.
    #[test]
    fn only_a_device_is_let_add_devices_always() {
        let always = |by| {
            let plural = Some("for 24 hours".into());
            let facts = AskedFacts {
                kind: DEVICES_KIND.into(),
                plural,
                ..AskedFacts::by(by)
            };
            Offer::of(&facts).contains(&Offer::ApproveAndGrant)
        };
        assert!(always(AskedBy::Device(Named::default())));
        assert!(!always(AskedBy::Program {
            name: "/usr/bin/tilo".into(),
            app_id: None
        }));
        assert!(!always(AskedBy::Agent(Named::default())));
    }
}

/// Where on the shell's screen the person pressed an action: the window's tab key and the
/// resource the action is on, as the shell names them. Only the window key and the resource
/// travel: the daemon fills the device with itself and the app with the action's own, so a shell
/// cannot claim another app's window or another device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellPress {
    /// The window's tab key, as the session publishes it (`device.Window.key`), or
    /// `runtime_collab::wire::shell::SHELL_SCREEN` for the shell's own surfaces.
    pub instance: String,
    /// The resource the action acts on.
    pub resource: String,
    /// Where in that window the person pressed, in the window's logical pixels, as the shell
    /// drew the control: what the question stands at. `None` where the shell knows no point.
    pub at: Option<PressPoint>,
    /// The control the press answered, where the shell knew it: the question stands beside it,
    /// never over it.
    pub control: Option<PressRect>,
}
