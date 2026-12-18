//! What an app's resource command and a put into a workspace's folder arrive with: the
//! certified route and caller, and the call a put is made for.

use std::sync::{Arc, Mutex};

use tilo_actions::remote::{ActionCallError, Caller, ResourceAddress, ResourceReads};

/// The store's answer to one resource command, once it has it.
pub type ResourceAnswer = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<collab_types::store::wire::Reply, String>> + Send>,
>;

/// The device's one store, as apps write and read their resources in it: an app holds no store
/// of its own. A window's channel and an app process's own connection both answer through it.
///
/// A store answers only a command that was decided first ([`Decided`]): no store decides whether
/// an app may read or change a record, so none can forget to, and a command nobody decided does
/// not build.
///
/// ```compile_fail,E0061
/// # use tilo_broker_core::services::{ResourceRequestContext, ResourceServices};
/// # use collab_types::store::wire::Command;
/// fn ask(store: &dyn ResourceServices, context: ResourceRequestContext, command: Command) {
///     drop(store.command(context, command));
/// }
/// ```
pub trait ResourceServices: Send + Sync {
    /// Answers the command `decided` allowed, for the app its context names, in its workspace: a
    /// write as the person the app acts for, a read of only what they may read.
    fn command(&self, decided: Decided) -> ResourceAnswer;
}

/// A resource command, and the route it was decided for, once it was allowed: what every store
/// command entry takes. Only [`ResourceRequestContext::decide`] makes one for an app's command,
/// and [`Decided::by_the_device_itself`] for the device's own; it is never copied, so one
/// decision answers the one command it allowed, on the route it allowed it for. A read allowed on
/// one route is no write, and no read on another.
///
/// Nothing else makes one:
///
/// ```compile_fail,E0451
/// # use tilo_broker_core::services::{Decided, ResourceRequestContext};
/// # use collab_types::store::wire::Command;
/// fn forge(context: ResourceRequestContext, command: Command) -> Decided {
///     Decided { context, command }
/// }
/// ```
///
/// ```compile_fail,E0599
/// # use tilo_broker_core::services::Decided;
/// fn twice(decided: Decided) -> (Decided, Decided) {
///     (decided.clone(), decided)
/// }
/// ```
///
/// The one way an app's command reaches a store:
///
/// ```
/// # use tilo_broker_core::services::{ResourceAnswer, ResourceRequestContext, ResourceServices};
/// # use collab_types::store::wire::Command;
/// async fn ask(
///     store: &dyn ResourceServices,
///     context: ResourceRequestContext,
///     command: Command,
/// ) -> Result<ResourceAnswer, tilo_actions::remote::ActionCallError> {
///     Ok(store.command(context.decide(command).await?))
/// }
/// ```
#[derive(Debug)]
#[must_use = "a decision answers nothing until a store is asked with it"]
pub struct Decided {
    context: ResourceRequestContext,
    command: collab_types::store::wire::Command,
}

/// What lets the device decide a command of its own, as its own person, rather than for an app
/// ([`Decided::by_the_device_itself`]). The daemon makes one from the device's signing key as it
/// starts and hands it to what acts as the device itself: the shell's own resource commands, the
/// device's own runtimes, and its check of what an app's record contains before it acts on the
/// app's request. It is never copied, and nothing an app reaches is given one.
///
/// Holding one means holding the device's signing key: [`Self::of_the_device_key`] is the only
/// way one is made, and nothing counts how many a process made.
///
/// A device's own command is never decided without it:
///
/// ```compile_fail,E0061
/// # use tilo_broker_core::services::{Decided, ResourceRequestContext};
/// # use collab_types::store::wire::Command;
/// fn wave_through(context: ResourceRequestContext, command: Command) -> Decided {
///     Decided::by_the_device_itself(context, command)
/// }
/// ```
#[derive(Debug)]
pub struct DeviceSelf {
    /// The device's signing key that made it: what holding one means.
    _key: ed25519_dalek::SigningKey,
}

impl DeviceSelf {
    /// The one the device whose signing key `key` is has: only the device's own key makes one.
    #[must_use]
    pub fn of_the_device_key(key: ed25519_dalek::SigningKey) -> Arc<Self> {
        Arc::new(Self { _key: key })
    }
}

impl Decided {
    /// The decision for a command the device makes of itself, as its own person, rather than
    /// for an app: the shell's and the device's own runtimes' reads and writes of the records
    /// they keep, and the device checking what an app's record contains before it acts on the app's
    /// request. No app reader decides those, since no app asked. Only what the daemon handed its
    /// [`DeviceSelf`] makes one.
    ///
    /// # Panics
    ///
    /// On any route but one made for the device itself
    /// ([`ResourceRequestContext::for_the_device_itself`]), an app's channel or process with no
    /// reader included, and on one a reader decides ([`ResourceRequestContext::deciding_with`]):
    /// an app's command is decided by [`ResourceRequestContext::decide`], never waved through as
    /// the device's.
    pub fn by_the_device_itself(
        _itself: &DeviceSelf,
        context: ResourceRequestContext,
        command: collab_types::store::wire::Command,
    ) -> Self {
        assert!(
            context.device_itself,
            "only a route made for the device itself is decided as the device's own: an app's \
             command is decided by its reader"
        );
        assert!(
            context.deciding.is_none(),
            "an app's command is decided by its reader, not as the device's own"
        );
        Self { context, command }
    }

    /// [`Self::by_the_device_itself`] for a store test below the decision: `context` as a route
    /// made for the device itself.
    #[cfg(any(test, feature = "test-support"))]
    pub fn by_the_test_device(
        mut context: ResourceRequestContext,
        command: collab_types::store::wire::Command,
    ) -> Self {
        context.device_itself = true;
        Self::by_the_device_itself(
            &DeviceSelf::of_the_device_key(ed25519_dalek::SigningKey::from_bytes(&[0; 32])),
            context,
            command,
        )
    }

    /// The route the command was decided for.
    #[must_use]
    pub const fn context(&self) -> &ResourceRequestContext {
        &self.context
    }

    /// The command that was allowed.
    #[must_use]
    pub const fn command(&self) -> &collab_types::store::wire::Command {
        &self.command
    }

    /// The route and the command, for the store that answers it.
    #[must_use]
    pub fn into_parts(self) -> (ResourceRequestContext, collab_types::store::wire::Command) {
        (self.context, self.command)
    }
}

/// The invocations a route's writes named in the changes they made land: what the broker stops
/// admitting changes for once the write that carried them was taken.
#[derive(Debug, Default)]
pub struct LandedInvocations(Mutex<Vec<String>>);

impl PartialEq for LandedInvocations {
    /// A route's writes are the same request whatever this has noted so far: it is where a
    /// write hands them on, not part of what the request is.
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for LandedInvocations {}

impl LandedInvocations {
    /// Note that the changes of `invocations` landed, as a write the route made took them.
    pub fn note(&self, invocations: &[String]) {
        let mut noted = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        noted.extend(invocations.iter().cloned());
    }

    /// The invocations noted since this was last taken, and none after.
    #[must_use]
    pub fn take(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

/// Who decides an app's read or change of a record: the device's one reader, and the caller as it
/// acts through the app on the route. Every route is decided with it before a store is asked,
/// wherever the command came from, so whether a read or a change is allowed never depends on the
/// transport.
#[derive(Clone)]
struct Deciding {
    reads: Arc<dyn ResourceReads>,
    caller: Caller,
}

/// A resource command's certified route and caller, supplied by the broker.
#[derive(Clone)]
pub struct ResourceRequestContext {
    app_id: String,
    workspace_id: String,
    caller: tilo_actions::remote::Caller,
    /// The invocations the workspace service delivered to this route's app that it is still carrying out,
    /// each with who invoked it: a write that serves one is that invoker's, an agent acting for
    /// the caller included.
    serving: Vec<(tilo_actions::InvocationId, tilo_actions::Acting)>,
    /// Where a write notes the invocations its changes named, once they landed
    /// ([`LandedInvocations`]). `None` for a route whose writes the broker does not follow.
    landed: Option<Arc<LandedInvocations>>,
    /// The caller the device opened this route's view for, when it opened one for a caller of
    /// its dispatch: a write the app makes outside an invocation it serves is theirs, limited
    /// to what they may do, and a read answers only what they may read.
    opened_for: Option<tilo_actions::remote::Caller>,
    /// The record the route's channel opened, whose changes `RecordChanges` reads and
    /// `RecordChange` makes.
    record: Option<String>,
    /// Why the caller may not found the route's record in a workspace this device hosts.
    founding_refusal: Option<String>,
    /// The kind of the record the route's channel opened, as the app joined it.
    kind: Option<String>,
    /// Whether the route serves the app's own process, its connection to the device: what it
    /// writes outside an invocation it serves is the app's own. The device's own callers (the
    /// shell, a runtime of the device's) write for the device's person.
    app_process: bool,
    /// The connection the command came on, which holds what it writes already.
    connection: Option<u64>,
    /// The reader that decides this route's reads and changes, and the caller as it acts there:
    /// `None` for a route no reader decides, which [`ResourceRequestContext::decide`] refuses.
    deciding: Option<Deciding>,
    /// The address the route's reads and changes are decided at, where the transport names one
    /// (a channel decides at the record it opened, an app's process at the record its command
    /// names). `None` to derive it from the route.
    decided_at: Option<tilo_actions::remote::ResourceAddress>,
    /// Whether the route is the device's own, made for it with the device's [`DeviceSelf`]
    /// ([`ResourceRequestContext::for_the_device_itself`]): the only route
    /// [`Decided::by_the_device_itself`] decides. No route an app opens is one.
    device_itself: bool,
    /// The kinds the route's app writes as its own, as its signed surface declares or imports
    /// them: what an app's process may write, whatever store answers it. `None` for an app whose
    /// surface this device does not know.
    writing_kinds: Option<Vec<String>>,
}

impl std::fmt::Debug for ResourceRequestContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceRequestContext")
            .field("app_id", &self.app_id)
            .field("workspace_id", &self.workspace_id)
            .field("caller", &self.caller)
            .field("record", &self.record)
            .field("kind", &self.kind)
            .field("app_process", &self.app_process)
            .field("connection", &self.connection)
            .field("deciding", &self.deciding.is_some())
            .field("decided_at", &self.decided_at)
            .field("device_itself", &self.device_itself)
            .field("writing_kinds", &self.writing_kinds.is_some())
            .finish_non_exhaustive()
    }
}

impl PartialEq for ResourceRequestContext {
    /// The reader a route is decided by is where the store is asked, not part of what the request
    /// is: two contexts are the same request whatever answers it.
    fn eq(&self, other: &Self) -> bool {
        self.app_id == other.app_id
            && self.workspace_id == other.workspace_id
            && self.caller == other.caller
            && self.serving == other.serving
            && self.opened_for == other.opened_for
            && self.record == other.record
            && self.founding_refusal == other.founding_refusal
            && self.kind == other.kind
            && self.app_process == other.app_process
            && self.connection == other.connection
            && self.device_itself == other.device_itself
    }
}

impl Eq for ResourceRequestContext {}

impl ResourceRequestContext {
    pub fn authenticated(
        app_id: impl Into<String>,
        workspace_id: impl Into<String>,
        caller: tilo_actions::remote::Caller,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            workspace_id: workspace_id.into(),
            caller,
            serving: Vec::new(),
            landed: None,
            opened_for: None,
            record: None,
            founding_refusal: None,
            kind: None,
            app_process: false,
            connection: None,
            deciding: None,
            decided_at: None,
            device_itself: false,
            writing_kinds: None,
        }
    }

    /// The context of the device's own route, as its own person: what the device reads and
    /// writes of itself ([`Decided::by_the_device_itself`]), never an app's channel or process.
    pub fn for_the_device_itself(
        _itself: &DeviceSelf,
        app_id: impl Into<String>,
        workspace_id: impl Into<String>,
        caller: tilo_actions::remote::Caller,
    ) -> Self {
        Self {
            device_itself: true,
            ..Self::authenticated(app_id, workspace_id, caller)
        }
    }

    /// The context of a route whose reads and changes are decided at `address`, as its transport
    /// names it ([`Self::decided_at`]).
    #[must_use]
    pub fn decided_at(mut self, address: tilo_actions::remote::ResourceAddress) -> Self {
        self.decided_at = Some(address);
        self
    }

    /// The context of a route whose reads and changes the device's one reader `reads` decides, for
    /// `caller` as it acts through the app ([`Self::deciding`]).
    #[must_use]
    pub fn deciding_with(mut self, reads: Arc<dyn ResourceReads>, caller: Caller) -> Self {
        self.deciding = Some(Deciding { reads, caller });
        self
    }

    /// Refuse `command` where the device's one reader does not let this route's caller make it:
    /// a change of the record, or a read of its changes. Every transport an app's command comes
    /// over decides it here before any store is asked, so whether it is allowed never depends on
    /// the transport or on which store answers it: a store answers only the [`Decided`] this
    /// returns. A route no reader decides ([`Self::deciding_with`] never set) is refused both:
    /// nobody said this app may.
    ///
    /// # Errors
    ///
    /// [`ActionCallError::Unavailable`] for a change no reader can decide now, and
    /// [`ActionCallError::Refused`] for one it refuses, saying why in the reader's words.
    pub async fn decide(
        self,
        command: collab_types::store::wire::Command,
    ) -> Result<Decided, ActionCallError> {
        self.allows(&command).await?;
        Ok(Decided {
            context: self,
            command,
        })
    }

    async fn allows(
        &self,
        command: &collab_types::store::wire::Command,
    ) -> Result<(), ActionCallError> {
        let reads_changes = matches!(
            command,
            collab_types::store::wire::Command::RecordChanges { .. }
        );
        if !command.writes() && !reads_changes {
            return Ok(());
        }
        // An app's process writes only the kinds its signed surface declares or imports, before
        // any store is asked: a kind it does neither for is a developer error, refused loudly
        // with the kind and the app named and logged with the actor that made it.
        if self.app_process
            && let Some(kinds) = self.writing_kinds.as_deref()
            && let Some(kind) = command
                .written_kinds()
                .into_iter()
                .find(|kind| !kinds.iter().any(|mine| mine == kind))
        {
            tracing::warn!(
                app = %self.app_id,
                %kind,
                actor = ?self.caller.acting(),
                "an app wrote a kind it neither declares nor imports; the write is refused"
            );
            return Err(ActionCallError::refused(format!(
                "`{kind}` is not a kind {} declares or imports, and an app writes only the \
                 records of the kinds it has",
                self.app_id
            )));
        }
        let address = self.decided_at.clone().unwrap_or_else(|| ResourceAddress {
            workspace: self.workspace_id.clone(),
            app: self.app_id.clone(),
            record: self.record.clone().unwrap_or_default(),
        });
        let deciding = self.deciding.as_ref();
        if command.writes() {
            let decided = match deciding {
                Some(deciding) => Some(deciding.reads.may_write(&deciding.caller, &address).await),
                None => None,
            };
            return match decided {
                Some(Ok(())) => Ok(()),
                // No reader answered the write decision: none serves at this device yet, or it
                // cannot decide a change. The record cannot be changed from here now.
                None | Some(Err(ActionCallError::Unavailable { .. })) => {
                    Err(ActionCallError::Unavailable {
                        reason: "this record can't be changed right now".into(),
                    })
                }
                Some(Err(refusal)) => Err(ActionCallError::refused(format!(
                    "{} may not change this record: {refusal}",
                    address.app
                ))),
            };
        }
        // A read the reader would ask the person about reads, as opening the app asked already.
        let why = match deciding {
            Some(deciding) => match deciding.reads.may_read(&deciding.caller, &address).await {
                Ok(()) | Err(ActionCallError::ConfirmationRequired(_)) => return Ok(()),
                Err(refusal) => refusal.to_string(),
            },
            None => "this device serves no reader of records".to_owned(),
        };
        Err(ActionCallError::refused(format!(
            "{} may not read its record `{}`: {why}",
            address.app, address.record
        )))
    }

    /// The kinds the route's app writes as its own, as its signed surface declares or imports
    /// them ([`Self::writing_kinds`]).
    #[must_use]
    pub fn writing_kinds(mut self, kinds: impl IntoIterator<Item = String>) -> Self {
        self.writing_kinds = Some(kinds.into_iter().collect());
        self
    }

    #[must_use]
    pub const fn on_connection(mut self, connection: u64) -> Self {
        self.connection = Some(connection);
        self
    }

    #[must_use]
    pub const fn connection(&self) -> Option<u64> {
        self.connection
    }

    /// The context of a route that serves the app's own process, its connection to the device.
    #[must_use]
    pub const fn of_app_process(mut self) -> Self {
        self.app_process = true;
        self
    }

    /// Whether the route serves the app's own process ([`Self::of_app_process`]).
    #[must_use]
    pub const fn serves_app_process(&self) -> bool {
        self.app_process
    }

    /// The context of a route whose channel opened a record of `kind`.
    #[must_use]
    pub fn of_kind(mut self, kind: Option<String>) -> Self {
        self.kind = kind;
        self
    }

    /// The kind of the record the route's channel opened, when the app named it.
    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }

    /// The context of a route whose caller may not found its record where this device hosts
    /// the workspace, and why.
    #[must_use]
    pub fn refusing_founding(mut self, refusal: Option<String>) -> Self {
        self.founding_refusal = refusal;
        self
    }

    /// Why the caller may not found the route's record where this device hosts the workspace.
    #[must_use]
    pub fn founding_refusal(&self) -> Option<&str> {
        self.founding_refusal.as_deref()
    }

    /// The context of a route whose channel opened the record `record`.
    #[must_use]
    pub fn on_record(mut self, record: impl Into<String>) -> Self {
        self.record = Some(record.into());
        self
    }

    /// The record the route's channel opened, when it opened one.
    #[must_use]
    pub fn record(&self) -> Option<&str> {
        self.record.as_deref()
    }

    /// The context of a view the device opened for `opened_for`, when it opened it for a caller
    /// of its dispatch rather than for the person at a window of its own.
    #[must_use]
    pub fn opened_for(mut self, opened_for: Option<tilo_actions::remote::Caller>) -> Self {
        self.opened_for = opened_for;
        self
    }

    /// The caller this route's view was opened for, when it was opened for one.
    #[must_use]
    pub const fn viewer(&self) -> Option<&tilo_actions::remote::Caller> {
        self.opened_for.as_ref()
    }

    /// The caller this route reads as: the one its view was opened for, else the caller it
    /// serves. Never the person whose device serves it, unless that is who called.
    #[must_use]
    pub fn reader(&self) -> &tilo_actions::remote::Caller {
        self.opened_for.as_ref().unwrap_or(&self.caller)
    }

    /// The context, with the invocations `serving` the workspace service delivered to its app and is
    /// waiting on, each with who invoked it.
    #[must_use]
    pub fn serving<A: Into<tilo_actions::Acting>>(
        mut self,
        serving: impl IntoIterator<Item = (tilo_actions::InvocationId, A)>,
    ) -> Self {
        self.serving = serving
            .into_iter()
            .map(|(invocation, acting)| (invocation, acting.into()))
            .collect();
        self
    }

    /// Who invoked `invocation`, and how they acted, when it is one the workspace service
    /// delivered to this route's app and the app is still carrying out.
    #[must_use]
    pub fn invoker_of(&self, invocation: &str) -> Option<&tilo_actions::Acting> {
        self.serving
            .iter()
            .find(|(id, _)| id.0.to_string() == invocation)
            .map(|(_, acting)| acting)
    }

    /// The context whose writes note the invocations their changes landed for, where the broker
    /// follows them.
    #[must_use]
    pub fn landed_with(mut self, landed: Arc<LandedInvocations>) -> Self {
        self.landed = Some(landed);
        self
    }

    /// Note that the changes of `invocations` a write this route made have landed: the broker
    /// may stop admitting changes that name them.
    pub fn note_landed(&self, invocations: &[String]) {
        if let Some(landed) = &self.landed {
            landed.note(invocations);
        }
    }

    #[must_use]
    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    #[must_use]
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    #[must_use]
    pub fn caller(&self) -> &tilo_actions::remote::Caller {
        &self.caller
    }
}

/// One entry of a workspace's folder, as its host lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesEntry {
    /// The entry's path in the workspace, never empty.
    pub path: String,
    /// Whether it is a folder rather than a file.
    pub folder: bool,
    /// The tree's own name for the entry: the node a share of it is given at.
    pub id: String,
}

/// The call a put into a workspace's folder is made for: the context the tree's change is made
/// in (who asked, in which run and work), and the request they sent. The change keeps the request
/// as its caller signed it, so every replica checks who asked; a person's call nobody signed is
/// signed by the device carrying it out for its own person, and an agent's never is
/// ([`KEYLESS_AGENT`]).
pub struct FilesPutCall<'a> {
    pub context: tilo_actions::ActionContext,
    pub request: &'a tilo_actions::remote::InvokeRequest,
}

/// The items of a workspace's tree a change writes and reads, each by its node in the tree and
/// then each folder's above it, nearest first ([`FilesConfirm`]).
#[derive(Clone, Copy, Debug)]
pub struct FilesItems<'a> {
    /// What it writes. `None` names no items: the change may write any of them, as taking back
    /// an earlier change may.
    pub writes: Option<&'a [Vec<String>]>,
    /// What it reads: what it moves, renames, puts in the trash or brings back, copies or packs
    /// (with all a folder holds), or unpacks.
    pub reads: &'a [Vec<String>],
    /// What it takes along with an item it writes: everything inside a folder it puts in the
    /// trash or deletes. All of it goes, or none: a change taking along one item a rule keeps the
    /// caller from is refused whole, so nothing the caller is kept from is moved or destroyed.
    pub taken: &'a [Vec<String>],
}

/// Asked of a change of a workspace's tree once it is ready and before the tree is touched:
/// whether the caller may still make it, given the items it writes and reads ([`FilesItems`]).
/// Answered with the nodes of what it reads that the caller may not read: the change reads
/// those as missing. A refusal is in words the caller reads.
pub type FilesConfirm<'a> = dyn Fn(FilesItems<'_>) -> Result<Vec<String>, String> + Sync + 'a;

/// What an agent asking to put files under no key of its own is told: every device that takes
/// the files checks who asked against the call's signature, so an agent's put is the call it
/// signed with the key its person's root certified for it.
pub const KEYLESS_AGENT: &str = "This agent can't put files into the workspace's folder: it asks \
     under no key of its own. Each device that takes the files checks who asked, so an agent \
     puts them with the key its person approved for it. Connect the agent again so its person's \
     device gives it one.";

#[cfg(test)]
mod tests {
    use super::{Decided, DeviceSelf, ResourceRequestContext};
    use collab_types::store::wire::Command;
    use tilo_actions::remote::Caller;

    /// An app's channel that no reader decides is no route of the device's own: even with the
    /// device's [`DeviceSelf`] in hand, its command is not waved through as the device's.
    #[test]
    #[should_panic(
        expected = "only a route made for the device itself is decided as the device's own"
    )]
    fn an_app_channel_no_reader_decides_is_not_the_devices_own() {
        let caller = Caller::authenticated([1; 32], [2; 32])
            .in_workspace("workspace")
            .through_app("so.tilo.notes");
        let channel = ResourceRequestContext::authenticated("so.tilo.notes", "workspace", caller)
            .on_record("note")
            .of_kind(Some("notes.note".to_owned()));
        let _ = Decided::by_the_device_itself(
            &DeviceSelf::of_the_device_key(ed25519_dalek::SigningKey::from_bytes(&[0; 32])),
            channel,
            Command::RecordChanges {
                record: None,
                after: Vec::new(),
                from: 0,
            },
        );
    }

    /// The device's own route, made with its [`DeviceSelf`], is decided as the device's.
    #[test]
    fn the_devices_own_route_is_decided_as_its_own() {
        let itself = DeviceSelf::of_the_device_key(ed25519_dalek::SigningKey::from_bytes(&[0; 32]));
        let caller = Caller::authenticated([1; 32], [2; 32]).in_workspace("workspace");
        let own = ResourceRequestContext::for_the_device_itself(
            &itself,
            "so.tilo.notes",
            "workspace",
            caller,
        );
        let decided = Decided::by_the_device_itself(&itself, own.clone(), Command::Records);
        assert_eq!(decided.context(), &own);
    }
}
