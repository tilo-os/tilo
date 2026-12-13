//! Signing an invocation as its caller, and checking one as a host.
//!
//! [`SignedInvocation`] is the caller's statement of who asks for which action
//! on which resource of which workspace, with which arguments. A device signs
//! each invocation it sends a host with its own key ([`sign_invocation`]);
//! the host runs it as the verified signer ([`verify_invocation`]) and never
//! signs one in a caller's place. A change the host makes for it keeps it, and
//! a peer reading the change checks it there ([`verify_recorded`]). What the envelope proves, and what it does
//! not, is in docs/security/README.md ("Signed invocations").

// A page signs through its own key, a JavaScript object bound to its one thread, so the futures
// that await a signature never move to another thread.
#![cfg_attr(
    target_family = "wasm",
    allow(
        clippy::future_not_send,
        reason = "a page's signer is a JavaScript object and its signing futures run on the page's one thread"
    )
)]

use collab_types::signer::DeviceSigner;
use tilo_actions::remote::InvokeRequest;
use tilo_actions::remote::signed_invocation::{
    INVOCATION_SIGNATURE_TOLERANCE_NS, InvocationStatement, MAX_SIGNER_CERT_BYTES,
    PRESS_RUN_LIMIT_NS, StatementMismatch, signed_through,
};
use tilo_user_identity::{DeviceCert, DeviceCertError, RevocationList, verify_device_cert_at};

pub use tilo_actions::remote::SignedInvocation;

/// The name a workspace's published declarations give an action id, where they give one: how a
/// call signed by an action's name and a change that claims its id are found to be one action.
pub type PublishedName<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Why an invocation was not signed, or its signature not accepted.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvocationError {
    /// The request carries no signature, where one is required.
    #[error("the invocation is not signed by its caller")]
    Unsigned,
    /// The carried certificate does not decode, or is too large.
    #[error("the signed invocation's certificate does not decode")]
    Encoding,
    /// The certificate certifies another key than the one that signed.
    #[error("the signed invocation's certificate is another key's")]
    SignerMismatch,
    /// The signature does not verify under the signer's key.
    #[error("the invocation's signature does not verify")]
    Signature,
    /// The signature covers another request than the one sent with it.
    #[error("{0}")]
    Mismatch(#[from] StatementMismatch),
    /// The issue time is outside the freshness window.
    #[error("the signed invocation is outside its freshness window")]
    Stale,
    /// The signer's certificate does not verify, or is expired or not yet
    /// valid.
    #[error("the signer's certificate is not valid: {0}")]
    Certificate(DeviceCertError),
    /// The signer's person revoked its key.
    #[error("the signer's key is revoked")]
    Revoked,
    /// The signer is a grant that does not reach the workspace.
    #[error("the signer's grant does not reach this workspace")]
    OutOfScope,
    /// The same invocation id was signed for another request.
    #[error("the invocation id was already used for another request")]
    Replayed,
    /// The device's signer failed.
    #[error("the device signer failed: {0}")]
    Signer(String),
    /// A change keeps an invocation another person signed than the one it
    /// names as its invoker.
    #[error("the invocation a change keeps is signed by someone it does not name")]
    NotInvoker,
    /// An agent acts, but the key that signed is not a key its person certified for an agent:
    /// a device's own key, or a key that acts as the person.
    #[error("an agent acts here without its own certified key")]
    NotAgentSigned,
}

impl InvocationError {
    /// Stable code a host refuses with.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsigned => "invocation_unsigned",
            Self::Encoding
            | Self::SignerMismatch
            | Self::Signature
            | Self::Mismatch(_)
            | Self::Certificate(_) => "invocation_signature_invalid",
            Self::Stale => "invocation_stale",
            Self::Revoked => "invocation_signer_revoked",
            Self::OutOfScope => "invocation_out_of_scope",
            Self::Replayed => "invocation_replayed",
            Self::Signer(_) => "invocation_signer_failed",
            Self::NotInvoker => "invocation_not_invoker",
            Self::NotAgentSigned => "invocation_not_agent_signed",
        }
    }
}

/// `request` in `workspace`, signed at `now_ns` by the key `cert` certifies,
/// which `signer` holds. Awaits the signer: a browser's key signs through a
/// promise.
///
/// # Errors
///
/// [`InvocationError::SignerMismatch`] when `signer` holds another key than
/// `cert`'s, [`InvocationError::Encoding`] for a certificate that does not
/// encode within its bound, [`InvocationError::Signer`] when the signer fails.
pub async fn sign_invocation(
    workspace: &str,
    request: &InvokeRequest,
    cert: &DeviceCert,
    signer: &dyn DeviceSigner,
    now_ns: u64,
) -> Result<SignedInvocation, InvocationError> {
    let (statement, encoded_cert) = statement_for(workspace, request, cert, signer, now_ns)?;
    let signature = signer
        .sign(statement.signing_message_through(signed_through(request)))
        .await
        .map_err(|error| InvocationError::Signer(error.0))?;
    Ok(SignedInvocation::new(statement, signature, encoded_cert))
}

/// [`sign_invocation`] in this turn, for a signer that answers at once (a key
/// kept in memory). A signer that answers only later fails with
/// [`InvocationError::Signer`].
///
/// # Errors
///
/// As [`sign_invocation`].
pub fn sign_invocation_now(
    workspace: &str,
    request: &InvokeRequest,
    cert: &DeviceCert,
    signer: &dyn DeviceSigner,
    now_ns: u64,
) -> Result<SignedInvocation, InvocationError> {
    let (statement, encoded_cert) = statement_for(workspace, request, cert, signer, now_ns)?;
    let signature = collab_types::signer::sign_now(
        signer,
        statement.signing_message_through(signed_through(request)),
    )
    .map_err(|error| InvocationError::Signer(error.0))?;
    Ok(SignedInvocation::new(statement, signature, encoded_cert))
}

/// Sign `request`'s argument's parts besides the request itself, as `signer` signed the request
/// ([`sign_invocation`]): the same statement over the root of the argument's parts under a fresh
/// salt ([`InvocationStatement::over_parts`]), carried in the request's context
/// ([`tilo_actions::remote::SignedCall::signed_over_parts`]). A host that reads it keeps, in each
/// change the call writes, only the parts of the argument that change holds, and the proof that
/// they are the ones signed; one that does not keeps the call as the request's own signature
/// signs it. Replaces any such signature the request carried before.
///
/// # Errors
///
/// [`InvocationError::Unsigned`] for a request not signed yet, and as [`sign_invocation`].
pub async fn sign_parts(
    request: &mut InvokeRequest,
    signer: &dyn DeviceSigner,
) -> Result<(), InvocationError> {
    let (statement, salt) = parts_statement(request)?;
    let signature = signer
        .sign(statement.signing_message_through(signed_through(request)))
        .await
        .map_err(|error| InvocationError::Signer(error.0))?;
    carry_parts(request, statement, signature, &salt);
    Ok(())
}

/// [`sign_parts`] in this turn, for a signer that answers at once.
///
/// # Errors
///
/// As [`sign_parts`].
pub fn sign_parts_now(
    request: &mut InvokeRequest,
    signer: &dyn DeviceSigner,
) -> Result<(), InvocationError> {
    let (statement, salt) = parts_statement(request)?;
    let signature = collab_types::signer::sign_now(
        signer,
        statement.signing_message_through(signed_through(request)),
    )
    .map_err(|error| InvocationError::Signer(error.0))?;
    carry_parts(request, statement, signature, &salt);
    Ok(())
}

fn parts_statement(
    request: &InvokeRequest,
) -> Result<
    (
        InvocationStatement,
        tilo_actions::remote::argument_parts::Salt,
    ),
    InvocationError,
> {
    let whole = request.signed.as_deref().ok_or(InvocationError::Unsigned)?;
    let salt = tilo_actions::remote::argument_parts::fresh_salt();
    Ok((
        whole
            .statement()
            .clone()
            .over_parts(&request.argument, &salt),
        salt,
    ))
}

fn carry_parts(
    request: &mut InvokeRequest,
    statement: InvocationStatement,
    signature: [u8; 64],
    salt: &tilo_actions::remote::argument_parts::Salt,
) {
    let cert = request
        .signed
        .as_deref()
        .map(|whole| whole.signer_cert().to_vec())
        .unwrap_or_default();
    let over_parts = tilo_actions::remote::SignedCall::signed_over_parts(
        SignedInvocation::new(statement, signature, cert),
        salt,
    );
    request.context.get_or_insert_with(Default::default).signed = Some(Box::new(over_parts));
}

/// The signature over `request`'s argument's parts it carries ([`sign_parts`]), checked: a
/// request that carries one for itself whose signature does not verify is refused, as the
/// changes it would write would be by every holder. One for another request (a request signed
/// again after it was carried) is no one's, and the host keeps the call as the request's own
/// signature signs it.
fn check_parts(request: &InvokeRequest, whole: &SignedInvocation) -> Result<(), InvocationError> {
    match request
        .context
        .as_ref()
        .and_then(|context| context.signed.as_deref())
    {
        Some(over_parts) if over_parts.carries_parts_of(whole, &request.argument) => {
            check_signature(&over_parts.signed, signed_through(request))
        }
        _ => Ok(()),
    }
}

fn statement_for(
    workspace: &str,
    request: &InvokeRequest,
    cert: &DeviceCert,
    signer: &dyn DeviceSigner,
    now_ns: u64,
) -> Result<(InvocationStatement, Vec<u8>), InvocationError> {
    let key = signer.device_public_key();
    if key != cert.device_public_key {
        return Err(InvocationError::SignerMismatch);
    }
    let encoded = postcard::to_allocvec(cert).map_err(|_| InvocationError::Encoding)?;
    if encoded.len() > MAX_SIGNER_CERT_BYTES {
        return Err(InvocationError::Encoding);
    }
    Ok((
        InvocationStatement::of(workspace, request, now_ns, key),
        encoded,
    ))
}

/// Check that `request` in `workspace` is signed by its caller, and return
/// the caller's verified certificate. Checks, in order: the signature under
/// the signing key, that it covers this very request (workspace, invocation,
/// target, arguments, the invocation it continues), its freshness at
/// `now_ns`, the certificate (its chain to the person's root, an issuer's
/// included, and its validity at `now_ns`), its revocation in `revocations`,
/// and that a grant reaches the workspace. Whether the signer is a member
/// with the grants the action needs is the host's admission and policy, which
/// it decides for the certificate this returns.
///
/// # Errors
///
/// The [`InvocationError`] naming the first check that fails.
pub fn verify_invocation(
    workspace: &str,
    request: &InvokeRequest,
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let signed = request.signed.as_ref().ok_or(InvocationError::Unsigned)?;
    check_signature(signed, signed_through(request))?;
    signed.statement().covers(workspace, request)?;
    check_parts(request, signed)?;
    if !signed.statement().fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    signer_of(signed, workspace, revocations, (now_ns, None))
}

/// Check `request`, one of a host's own operations, as [`verify_invocation`] does, and return
/// its signer's certificate. It is signed for no workspace, an invitation into one excepted,
/// which is signed for that one: an agent's grant must reach the workspace the operation acts on,
/// when it names one, and proves its key for making or listing workspaces, which name none. A
/// device confined to one workspace (a workspace's VM, or one placed for its records) asks the
/// host for nothing.
///
/// # Errors
///
/// As [`verify_invocation`], the workspace's reach and a confined device's included.
pub fn verify_host_invocation(
    request: &InvokeRequest,
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let signed = request.signed.as_ref().ok_or(InvocationError::Unsigned)?;
    check_signature(signed, signed_through(request))?;
    let signed_for = crate::workspaces::invitation_scope(request).unwrap_or_default();
    signed.statement().covers(signed_for, request)?;
    if !signed.statement().fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    let cert = match crate::workspaces::host_operation_workspace(request) {
        Some(workspace) => signer_of(signed, workspace, revocations, (now_ns, None))?,
        None => proven_signer(signed, revocations, (now_ns, None))?,
    };
    if cert.capabilities.workspace_name().is_some() {
        return Err(InvocationError::OutOfScope);
    }
    Ok(cert)
}

/// Check the invocation `request` serves ([`SignedInvocation::serves`]): a call an app makes while
/// it runs that invocation for its caller, which carries it as its proof. Checks the signature,
/// that the invocation is this workspace's, the certificate and its revocation now, and that a
/// grant reaches the workspace, and returns the original caller's verified certificate. Its issue
/// time is not checked against the freshness window: the invocation runs as long as its app takes,
/// and whether it still runs is read from its record by whoever decides the call.
///
/// # Errors
///
/// The [`InvocationError`] naming the first check that fails.
pub fn verify_served(
    workspace: &str,
    request: &InvokeRequest,
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let signed = request.signed.as_ref().ok_or(InvocationError::Unsigned)?;
    if !signed.serves(request) {
        return Err(InvocationError::Mismatch(StatementMismatch::OnBehalfOf));
    }
    // The invocation it serves was signed by its own caller, through the app this call names or
    // by the person themselves: the call an app makes names the app it runs in.
    check_signature_named(signed, signed_through(request))?;
    if signed.statement().workspace != workspace {
        return Err(InvocationError::Mismatch(StatementMismatch::Workspace));
    }
    signer_of(signed, workspace, revocations, (now_ns, None))
}

/// Check the invocation a change made for it keeps (`context`'s
/// [`tilo_actions::ActionContext::signed`]), as a peer reading the change in
/// `workspace` does, and return the certificate of the caller who asked.
/// `Ok(None)` for a change that keeps none: the host made it of its own
/// accord, or for someone who asked under no key of theirs.
///
/// Checks the signature, that it is this workspace's and the change's own
/// invocation ([`tilo_actions::ActionContext::source_invocation`]), the
/// argument kept beside it against the signed hash, the certificate's chain
/// and validity when it signed, its revocation in `revocations`, a grant's
/// reach, and that the person who signed is the one the change names as its
/// invoker. Freshness is the host's to check when it runs the invocation: a
/// change is read long after.
///
/// A revocation counts from its own time against the earlier of when the
/// invocation was signed and `at_ns`, when the change was written: every device
/// that reads the change, now or years later, reaches the same verdict on it, and
/// a device revoked afterwards does not take back what it asked for before.
///
/// A press is checked against `written_ns`, the time the change's signed envelope
/// says it was written ([`within_press_run`]).
///
/// # Errors
///
/// The first check that fails, as [`InvocationError`]:
/// [`InvocationError::NotInvoker`] when the person who signed is none the
/// change names; [`InvocationError::Stale`] for a press the change was written
/// outside of.
pub fn verify_recorded(
    context: &tilo_actions::ActionContext,
    (workspace, app, keeper): (&str, &str, Option<RecordHost<'_>>),
    revocations: &RevocationList,
    (at_ns, written_ns): (u64, u64),
    published_name: Option<PublishedName<'_>>,
) -> Result<Option<DeviceCert>, InvocationError> {
    let invoker = context.invoker.as_ref().map(|invoker| &invoker.acting);
    let Some(call) = context.signed.as_deref() else {
        // An agent with a key of its own asks under that key: a change naming one that keeps
        // no invocation it signed has nothing to show it asked.
        return match invoker.and_then(own_key_agent) {
            Some(_) => Err(InvocationError::NotAgentSigned),
            None => Ok(None),
        };
    };
    let signed = &call.signed;
    check_signature_named(
        signed,
        invoker
            .and_then(tilo_member_types::Acting::app)
            .map(AsRef::as_ref),
    )?;
    let statement = signed.statement();
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    within_press_run(signed, written_ns)?;
    if context.source_invocation != Some(statement.invocation) {
        return Err(StatementMismatch::Invocation.into());
    }
    if call.argument_signed() == Some(false) {
        return Err(StatementMismatch::Arguments.into());
    }
    // The parts of the argument an entry keeps are the signed argument's, under the call kept
    // without it: a part changed, a proof changed or another document's part is refused.
    if let Some(parts) = &context.parts
        && (call.argument.is_some() || call.salt.is_some() || !parts.proves(&statement.arguments))
    {
        return Err(StatementMismatch::Arguments.into());
    }
    // The change stays inside what the call named: its resource, or the type of it a caller that
    // knows only the app names, and the action it names when the change says which verb it ran.
    // Or it is a step the called action declares it takes in another record, written by the
    // device that keeps that record. A host that ran another resource's action for the call, or
    // another action on it, is refused here.
    // A press on the shell's window changes its signer's own view of the layout: the record
    // that view is kept in is inside the press, for its person alone, checked below.
    let own_view = pressed_own_view(call, context, app);
    let declared = own_view.is_none() && outside_call(context, statement, app, published_name);
    if declared && !declared_step(context, &statement.target, keeper.map(|keeper| keeper.app)) {
        return Err(StatementMismatch::Target.into());
    }
    let cert = signer_of(
        signed,
        workspace,
        revocations,
        (
            statement.issued_at_ns,
            Some(statement.issued_at_ns.min(at_ns)),
        ),
    )?;
    if own_view.is_some_and(|person| person != hex::encode(cert.user_public_key)) {
        return Err(InvocationError::NotInvoker);
    }
    // The device that keeps the record carried the call out itself, for an agent acting for a
    // person (a turn it runs, or a call it admitted again on its person's yes), and signed it
    // as the device that did: the step is one the called action declares, and the change names
    // the agent and its person. It never names the person as having made it themselves. A put
    // of files is never such a step: an agent puts files under its own key, as the call it
    // signed.
    if declared
        && keeper.is_some_and(|keeper| *keeper.device == cert.device_public_key)
        && invoker.is_some_and(|acting| acting.is_agent() && acting.acted_for_person().is_some())
    {
        return Ok(Some(cert));
    }
    // The signer is a person the change names: the invoker, the person it works for, or one
    // further down its chain who bounds that work (the person an agent belongs to when it
    // answers someone else, the starter's person of a sub-agent). Each of them bounds what the
    // change may do, so naming the signer among them gives it nothing more.
    let person = hex::encode(cert.user_public_key);
    let names_signer = context
        .invoker
        .as_ref()
        .is_some_and(|invoker| invoker.acting.people().contains(&person.as_str()));
    if !names_signer {
        return Err(InvocationError::NotInvoker);
    }
    agent_signed(invoker, &cert)?;
    Ok(Some(cert))
}

/// The person whose own view of the layout the change `context` records in a record of `app` is,
/// when `call` is an act on the shell's window ([`collab_types::shell_press_view`]). A change
/// keeps its call without the act's argument, so a holder reads only that it was the shell's
/// act; the device that wrote it checked it was a press ([`pressed_view_writer`]). `None` for
/// any other change or call.
fn pressed_own_view<'a>(
    call: &tilo_actions::remote::SignedCall,
    context: &'a tilo_actions::ActionContext,
    app: &str,
) -> Option<&'a str> {
    let resource = context.resource.as_ref()?;
    collab_types::shell_press_view(
        &call.signed.statement().target,
        (app, &resource.kind, &resource.id),
    )
}

/// Whether `call` is an act that signs the one call a control runs: a press.
fn signs_a_press(call: &tilo_actions::remote::SignedCall) -> bool {
    call.argument_signed() == Some(true)
        && matches!(
            &call.argument,
            Some(tilo_actions::remote::InvokeArgument::Json(act))
                if act.get("call").is_some_and(serde_json::Value::is_string)
        )
}

/// The person who writes `app`'s record `record` of `kind` in `workspace` with `call`, a press
/// they signed on the shell's window, at `now_ns`, for a change that carries out `carried` (the
/// call it makes, as [`tilo_actions::remote::press_call`] hashes it): the record is their own
/// view of the layout ([`collab_types::shell_press_view`]), the press signed that very call, it
/// is fresh, and the key that signed is one they certified, valid then. The device that writes
/// the change for them names them its maker; whether that key is revoked, and whether the
/// workspace admits them, every holder decides with the change ([`verify_recorded`]). That the
/// press is spent once is the writing device's to keep.
///
/// # Errors
/// The call is not such a press, signed another call than `carried`, is stale, names another
/// workspace, or another person signed it.
pub fn pressed_view_writer(
    call: &tilo_actions::remote::SignedCall,
    workspace: &str,
    (app, kind, record): (&str, &str, &str),
    carried: &str,
    now_ns: u64,
) -> Result<String, InvocationError> {
    check_signature(&call.signed, None)?;
    let statement = call.signed.statement();
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    if !signs_a_press(call) {
        return Err(StatementMismatch::Arguments.into());
    }
    let pressed_for = match &call.argument {
        Some(tilo_actions::remote::InvokeArgument::Json(act)) => {
            act.get("call").and_then(serde_json::Value::as_str)
        }
        _ => None,
    };
    if pressed_for != Some(carried) {
        return Err(StatementMismatch::Arguments.into());
    }
    if !statement.fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    let person = collab_types::shell_press_view(&statement.target, (app, kind, record))
        .ok_or(StatementMismatch::Target)?;
    let cert = proven_signer(&call.signed, &RevocationList::new(), (now_ns, None))?;
    if hex::encode(cert.user_public_key) != person {
        return Err(InvocationError::NotInvoker);
    }
    Ok(person.to_owned())
}

/// The device that keeps a record for the workspace (its host), as a
/// change it signed is read: the app of the record, and the device's key. A step a called action
/// declares it takes in that record counts only from it ([`verify_recorded`]).
#[derive(Clone, Copy, Debug)]
pub struct RecordHost<'a> {
    /// The app of the record the change is in.
    pub app: &'a str,
    /// The device that signed the change.
    pub device: &'a [u8; 32],
}

/// Whether `address`, the resource a call names, names the app `app`: the app itself
/// (`tl:<app>`), where a tilolang app offers the actions that take no record and those on its
/// roots (`publish_package`), or a resource the app publishes in it (`tl:<app>:<id>`, the app's
/// own address for what it holds). A call there names the app, as a call naming it by its id
/// does.
fn names_app(address: &str, app: &str) -> bool {
    address
        .strip_prefix("tl:")
        .and_then(|rest| rest.strip_prefix(app))
        .is_some_and(|rest| {
            rest.is_empty() || rest.strip_prefix(':').is_some_and(|id| !id.is_empty())
        })
}

/// Whether the call `target` names a change in a record of `app`: a press in one of the app's
/// windows (`pressed`), which names the app by its id and covers what is written within its run;
/// a call made to the app, naming it by its id, that only steps through its history
/// (`history_only`); an address `app` publishes (`tl:<app>`, `tl:<app>:<id>`); or the record
/// itself or its kind (`names_record`), the latter only in a call made to `app` in `workspace`,
/// the workspace the call was signed for. Kinds such as the host's personal
/// state are every app's, so a kind alone would carry one app's call into another's records. A
/// signed and an opened change are both read through this one rule ([`carried_effect`],
/// [`outside_call`]); what it leaves out counts only as a step the called action declares.
fn call_names(
    target: &tilo_actions::remote::RemoteActionTarget,
    workspace: &str,
    app: &str,
    pressed: bool,
    history_only: bool,
    names_record: impl FnOnce(&str) -> bool,
) -> bool {
    let named = target.address.resource.as_str();
    let called = !app.is_empty() && called_app(target, workspace) == Some(app);
    (named == app && (pressed || (history_only && called)))
        || names_app(named, app)
        || (called && names_record(named))
}

/// The app a call signed for `workspace` is made to: the one its provider names, by the app's
/// id or by the token that reaches the app in that workspace
/// ([`tilo_actions::remote::application_provider`]). A token for another workspace is no app's
/// here, and any other provider (a connection's number) names no app.
fn called_app<'a>(
    target: &'a tilo_actions::remote::RemoteActionTarget,
    workspace: &str,
) -> Option<&'a str> {
    match tilo_actions::remote::application_provider(&target.provider) {
        Some((token_workspace, app)) => (token_workspace == workspace).then_some(app),
        None => Some(target.provider.as_str()),
    }
}

/// Whether the change `context` records, in a record of `app`, is outside the call `statement`
/// names: another resource than the call's, or another verb than the one it asked. A step through
/// the record's history (an undo, a checkpoint) is inside a call made to the app that names it. Such a
/// change counts only as a step the called action declares ([`verify_recorded`]).
fn outside_call(
    context: &tilo_actions::ActionContext,
    statement: &tilo_actions::remote::signed_invocation::InvocationStatement,
    app: &str,
    published_name: Option<PublishedName<'_>>,
) -> bool {
    let target = &statement.target;
    if puts_files(context, target, app) || undoes_files(context, target, app) {
        return false;
    }
    let named = &target.address.resource;
    // A change of any of the app's records is inside a press in one of its windows, which names
    // the app by its id ([`sign_act_now`]), or a call at an address the app publishes; one naming
    // the record's kind or id covers it only in a call made to the app ([`call_names`]). A device
    // that keeps no key of the record reads the press the same way ([`carried_effect`]). The
    // press covers it only while the change is written within its run ([`within_press_run`]);
    // another call made to the app naming it by its id covers only its history.
    let pressed = target.address.action == tilo_actions::remote::signed_invocation::PRESS_ACT
        && named == &target.provider;
    let history_only =
        context.resource.is_none() && matches!(&context.what, Some(tilo_actions::Did::History(_)));
    let in_resource = call_names(
        target,
        &statement.workspace,
        app,
        pressed,
        history_only,
        |named| {
            context
                .resource
                .as_ref()
                .is_some_and(|resource| resource.kind == named || resource.id == named)
        },
    ) || (context.resource.is_none() && context.what.is_none());
    let names_verb = match &context.what {
        Some(tilo_actions::Did::Verb(verb)) => {
            same_action(&verb.action.action, &target.address.action, published_name)
        }
        _ => true,
    };
    !(in_resource && names_verb)
}

/// Whether the change `context` records, in a record of `app`, is the change of files the call
/// `target` asked for: Files' action on the workspace's folder (its `open` given content, a
/// folder made, a move), carried out as the tree's verbs [`collab_types::files_open_step`] names,
/// each verb of the change one of them. An open the change keeps the argument of must name
/// content: a plain open of the app changes no file.
fn puts_files(
    context: &tilo_actions::ActionContext,
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
) -> bool {
    let (Some(resource), Some(what)) = (&context.resource, &context.what) else {
        return false;
    };
    let step = |did: &tilo_actions::Did| match did {
        tilo_actions::Did::Verb(verb) => {
            verb.action.kind == resource.kind
                && collab_types::files_open_step(target, (app, &resource.kind, &verb.action.action))
        }
        _ => false,
    };
    let steps = match what {
        tilo_actions::Did::Group(group) => {
            !group.distinct.is_empty() && group.distinct.iter().all(step)
        }
        did => step(did),
    };
    steps
        && (target.address.action != tilo_actions::remote::APPLICATION_OPEN_ACTION
            || context
                .signed
                .as_deref()
                .and_then(|call| call.argument.as_ref())
                .is_none_or(collab_types::files_open_puts))
}

/// Whether the change `context` records, in a record of `app`, is the step through the tree's
/// history the call `target` asked for: Files' `undo` of a call on the workspace's folder
/// ([`collab_types::files_history_step`]).
fn undoes_files(
    context: &tilo_actions::ActionContext,
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
) -> bool {
    matches!(&context.what, Some(tilo_actions::Did::History(_)))
        && collab_types::files_history_step(target, app)
}

/// Whether the verb `claimed`, as a change names it, is the action `signed` the caller asked
/// for: the same text, or the id the app publishes under that name (a tilolang app offers its
/// actions by the names its code declares while a change claims the declaration's id).
fn same_action(claimed: &str, signed: &str, published_name: Option<PublishedName<'_>>) -> bool {
    claimed == signed
        || published_name
            .and_then(|published| published(claimed))
            .is_some_and(|name| name == signed)
}

/// Whether the change `context` records, in a record of `app`, is a step the call it keeps
/// declares, rather than the call's own action on its own resource: what the device that keeps
/// the record took for the call ([`verify_recorded`] checks that it may). Such a step is decided
/// as the call's effect: its caller's, under the call that was allowed, never again as an edit
/// the agent makes.
#[must_use]
pub fn declared_effect(
    context: &tilo_actions::ActionContext,
    app: &str,
    published_name: Option<PublishedName<'_>>,
) -> bool {
    context
        .signed
        .as_deref()
        .is_some_and(|call| outside_call(context, call.signed.statement(), app, published_name))
}

/// Whether the change `context` records takes changes of its record back.
fn undoes(context: &tilo_actions::ActionContext) -> bool {
    matches!(
        &context.what,
        Some(tilo_actions::Did::History(step)) if step.op == tilo_actions::HistoryOp::Undo
    )
}

/// Whether `context` records a step the action `target` names declares it takes
/// ([`tilo_actions::ActionContract::effects`], read from the action's declaration, never from
/// the call), in a record of the app `keeper`: the app of the record the change is in, when the
/// device that signed the change keeps that record for the workspace. `None` for any other
/// device, which takes no step for a call but the call's own. The record's app is the one
/// matched: the app a step's history entry names is the app that wrote it, not where it is.
fn declared_step(
    context: &tilo_actions::ActionContext,
    target: &tilo_actions::remote::RemoteActionTarget,
    keeper: Option<&str>,
) -> bool {
    // An undo names no kind of its own: the call declares taking back changes of the app's
    // records, whichever kinds they wrote.
    if let Some(app) = keeper
        && undoes(context)
    {
        return declares_undo(target, app);
    }
    let (Some(app), Some(tilo_actions::Did::Verb(verb)), Some(resource)) =
        (keeper, &context.what, &context.resource)
    else {
        return false;
    };
    verb.action.kind == resource.kind && declares(target, app, &resource.kind, &verb.action.action)
}

/// Whether the action `target` names declares taking back changes of `app`'s records
/// ([`tilo_actions::ActionEffect::undo`]).
fn declares_undo(target: &tilo_actions::remote::RemoteActionTarget, app: &str) -> bool {
    tilo_workspace_records::effects::declared_effects(target)
        .iter()
        .any(|effect| effect.undoes_in(app))
}

/// Whether the action `target` names declares the step `verb` on records of `kind` in `app`.
#[must_use]
pub fn declares(
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
    kind: &str,
    verb: &str,
) -> bool {
    tilo_workspace_records::effects::declared_effects(target)
        .iter()
        .any(|effect| effect.app == app && effect.kind == kind && effect.verb == verb)
}

/// Whether the action `target` names declares a step in records of `kind` in `app`, whichever
/// verb.
#[must_use]
pub fn declares_kind(
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
    kind: &str,
) -> bool {
    !kind.is_empty()
        && tilo_workspace_records::effects::declared_effects(target)
            .iter()
            .any(|effect| effect.app == app && effect.kind == kind)
}

/// Check the call a sealed op's claim carries, as a receiver that keeps the
/// op without opening it does, and return the certificate of the caller who
/// asked. The call is the caller's own signed statement, so this reads no
/// arguments: only their hash is in it.
///
/// The call must be this workspace's; it must name the record the claim is of,
/// the app's published resource, or the resource kind the claim names, or be a
/// press in the app's window, or name the app for a step of its history; every action
/// the claim names must be the one the caller asked for; its certificate must
/// verify and not be revoked; and the person who signed must be the member the
/// claim names, under the same rules a change's kept invocation is checked by
/// ([`verify_recorded`]). Freshness is not checked: a key-less device keeps and
/// forwards a sealed op long after it was written. A press is checked against
/// `written_ns`, the time the op's signed envelope says it was written
/// ([`within_press_run`]).
///
/// # Errors
///
/// The first check that fails, as [`InvocationError`].
pub fn verify_carried(
    signed: &SignedInvocation,
    (workspace, keeper, written_ns): (&str, Option<&[u8; 32]>, u64),
    record: &collab_types::receipt::WrittenDocument<'_>,
    claim: &collab_types::claim::ChangeClaim,
    revocations: &RevocationList,
    published_name: Option<PublishedName<'_>>,
) -> Result<DeviceCert, InvocationError> {
    check_signature_named(
        signed,
        claim
            .invoker
            .as_deref()
            .and_then(tilo_member_types::Acting::app)
            .map(AsRef::as_ref),
    )?;
    let statement = signed.statement();
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    within_press_run(signed, written_ns)?;
    // The call names the record the change is of — or the app, or, in a call
    // made to the app, the kind of it — and every action the
    // claim names is the one the caller asked for: a change claiming two verbs
    // was made for one call that named neither or only one. Or, where the
    // device that signed the change keeps the record (`kept`), every verb the
    // claim names is a step the called action declares it takes there.
    let outside = carried_effect(signed, record, claim, published_name);
    let verbs = claim.verbs();
    let declared = keeper.is_some()
        && if verbs.is_empty() {
            // A store's change claims only the kinds of the records it writes: what a receiver
            // without the key reads of a declared step is that the call declares one in each of
            // them, or an undo of the app's records. Every device that opens it checks the verb
            // its stamp names ([`verify_recorded`]), and reads the record without it otherwise.
            claim_edits_records(claim)
                && (declares_undo(&statement.target, record.app)
                    || declares_kinds(&statement.target, record.app, claim))
        } else {
            verbs
                .iter()
                .all(|action| declares(&statement.target, record.app, &action.kind, &action.action))
        };
    if outside && !declared {
        return Err(StatementMismatch::Target.into());
    }
    let cert = signer_of(
        signed,
        workspace,
        revocations,
        (statement.issued_at_ns, None),
    )?;
    if collab_types::shell_press_view_document(&statement.target, (record.app, record.document))
        && !collab_types::read_by_alone(record.document, &hex::encode(cert.user_public_key))
    {
        return Err(InvocationError::NotInvoker);
    }
    let invoker = claim.invoker.as_deref();
    // The keeper carried out a call for an agent acting for a person, and signed it as the
    // device that did: as [`verify_recorded`] reads it.
    if outside
        && keeper.is_some_and(|device| *device == cert.device_public_key)
        && invoker.is_some_and(|acting| acting.is_agent() && acting.acted_for_person().is_some())
    {
        return Ok(cert);
    }
    let person = hex::encode(cert.user_public_key);
    let names_signer = invoker.is_some_and(|acting| acting.people().contains(&person.as_str()));
    if !names_signer {
        return Err(InvocationError::NotInvoker);
    }
    agent_signed(invoker, &cert)?;
    Ok(cert)
}

/// Whether the sealed change `claim` describes, of `record`, is outside the call `signed`: not
/// the record, app or kind it names, or another verb than the one it asked. As
/// [`declared_effect`] says of an open change, such a change counts only as a step the called
/// action declares.
#[must_use]
pub fn carried_effect(
    signed: &SignedInvocation,
    record: &collab_types::receipt::WrittenDocument<'_>,
    claim: &collab_types::claim::ChangeClaim,
    published_name: Option<PublishedName<'_>>,
) -> bool {
    let target = &signed.statement().target;
    // An act on the shell's window changes its signer's own view of the layout
    // ([`verify_carried`] holds it to that person).
    if collab_types::shell_press_view_document(target, (record.app, record.document)) {
        return false;
    }
    // The call names a resource the app publishes in the record, or, made to the app, the
    // record the change is of or the kind of it; or it is a press in one of the app's windows,
    // which names the app by its id ([`sign_act_now`]) and covers only what is written within
    // its run ([`within_press_run`]). Another call made to the app naming it by its id covers
    // only the app's history, as an opened change is read ([`outside_call`], [`call_names`]).
    let history_only = {
        let members = claim.action.record_members();
        !members.is_empty()
            && members
                .iter()
                .all(|member| matches!(member, collab_types::claim::ClaimedAction::History(_)))
    };
    let pressed = signed.pressed_in() == Some(record.app);
    let in_record = call_names(
        target,
        &signed.statement().workspace,
        record.app,
        pressed,
        history_only,
        |named| named == record.document || claim_names_kind(claim, named),
    );
    let verbs = claim.verbs();
    let names_verb = verbs
        .iter()
        .all(|action| same_action(&action.action, &target.address.action, published_name));
    // The put of files a Files `open` given content is carried out as: every device that opens
    // the change checks its argument ([`verify_recorded`]).
    if puts_files_claimed(target, record.app, &verbs) {
        return false;
    }
    // A store's change names its verb beside the records it edits whole, so the step it takes is
    // read from that verb and their kinds: Files' call carried out through the tree's verbs.
    if store_files_step(target, record.app, claim) {
        return false;
    }
    // Files' `undo` on the workspace's folder is carried out through the tree's history.
    let members = claim.action.record_members();
    if !members.is_empty()
        && members
            .iter()
            .all(|member| matches!(member, collab_types::claim::ClaimedAction::History(_)))
        && collab_types::files_history_step(target, record.app)
    {
        return false;
    }
    !(in_record && names_verb)
}

/// Whether the verbs a sealed change claims, in a record of `app`, are the change of files the
/// call `target` asked for ([`collab_types::files_open_step`]): every device that opens the change
/// checks the rest ([`verify_recorded`]).
fn puts_files_claimed(
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
    verbs: &[&tilo_actions::ActionKey],
) -> bool {
    !verbs.is_empty()
        && verbs.iter().all(|action| {
            collab_types::files_open_step(target, (app, &action.kind, &action.action))
        })
}

/// Whether `claim`, a store's change of `app`'s records, is the change of files the call `target`
/// asked for: the verb it names beside the records it edits whole is one the call takes on the
/// tree ([`collab_types::files_open_step`]), and every record it edits is the tree. A store's
/// change names its verb where its claims keep it, not among the records, which its kinds name.
fn store_files_step(
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
    claim: &collab_types::claim::ChangeClaim,
) -> bool {
    let Some(verb) = claim.action.store_verb() else {
        return false;
    };
    let members = claim.action.record_members();
    !members.is_empty()
        && members.iter().all(|member| match member {
            collab_types::claim::ClaimedAction::Edit { kind, path } if path.is_empty() => {
                collab_types::files_open_step(target, (app, kind, verb))
            }
            _ => false,
        })
}

/// Whether every action `claim` names is an edit of a record's fields, as a store's change is
/// claimed.
fn claim_edits_records(claim: &collab_types::claim::ChangeClaim) -> bool {
    claim
        .action
        .record_members()
        .into_iter()
        .all(|member| matches!(member, collab_types::claim::ClaimedAction::Edit { .. }))
}

/// Whether the action `target` names declares a step in records of `app` of every kind the
/// store's change `claim` edits.
fn declares_kinds(
    target: &tilo_actions::remote::RemoteActionTarget,
    app: &str,
    claim: &collab_types::claim::ChangeClaim,
) -> bool {
    let effects = tilo_workspace_records::effects::declared_effects(target);
    let members = claim.action.record_members();
    !members.is_empty()
        && members.into_iter().all(|member| match member {
            collab_types::claim::ClaimedAction::Edit { kind, .. } => effects
                .iter()
                .any(|effect| effect.app == app && !kind.is_empty() && effect.kind == *kind),
            _ => false,
        })
}

/// Whether the claim names `kind` as the resource kind of one of its actions.
fn claim_names_kind(claim: &collab_types::claim::ChangeClaim, kind: &str) -> bool {
    claim
        .action
        .record_members()
        .into_iter()
        .any(|member| match member {
            collab_types::claim::ClaimedAction::Verb { action, .. } => action.kind == kind,
            collab_types::claim::ClaimedAction::Edit { kind: named, .. } => named == kind,
            _ => false,
        })
}

/// The history entry a resource store's change keeps in its stamp, read as [`verify_recorded`]
/// checks it: one rule for a call a change keeps, whichever form the change was written in. `None`
/// for a stamp that keeps no call: the host made the change of its own accord.
///
/// A stamp that says no more than its verb (a page's act) names no resource of its own, so it is
/// inside its call only when the call names the `app` the change is in: by its id, or by an
/// address the app publishes (`tl:<app>`, `tl:<app>:<id>`).
///
/// # Errors
///
/// [`StatementMismatch::Target`] for such a stamp whose call names another app.
pub fn stamped_context(
    stamp: &collab_types::Stamp,
    app: &str,
) -> Result<Option<tilo_actions::ActionContext>, InvocationError> {
    let Some(call) = stamp.signed.as_deref() else {
        return Ok(None);
    };
    let named = &call.signed.statement().target.address.resource;
    if stamp.context.is_none() && named != app && !names_app(named, app) {
        return Err(StatementMismatch::Target.into());
    }
    Ok(Some(stamp.action_context()))
}

/// Check the call a page's reader signed for what they did on a page of `app` (its id, as the
/// record a change it makes is in names it) in `workspace`, as the device serving the page does
/// before the act runs, and return their certificate and the call the act is for: the
/// signature, that it names this workspace and this app, that its arguments are the act `asked`
/// (`{id, target, action}`, as the page sent it), its freshness at `now_ns`, and the
/// certificate's chain, validity and revocation. Every holder of the change checks it again
/// ([`stamped_context`]).
///
/// A press on a control that runs an app's action also signs the call the page said it runs
/// (`call`, as [`tilo_actions::remote::press_call`] hashes it): the one call the device lets
/// that press make as the member. An act that signs none is for no call of its own.
///
/// # Errors
///
/// The first check that fails, as [`InvocationError`].
pub fn verify_page_call(
    call: &tilo_actions::remote::SignedCall,
    workspace: &str,
    app: &str,
    asked: (u32, Option<&str>, &crate::page::PageAction),
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<(DeviceCert, Option<String>), InvocationError> {
    #[derive(serde::Deserialize)]
    struct Act {
        id: u32,
        target: Option<String>,
        action: crate::page::PageAction,
        #[serde(default)]
        call: Option<String>,
    }
    let signed = &call.signed;
    check_signature(signed, None)?;
    let statement = signed.statement();
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    if statement.target.address.resource != app {
        return Err(StatementMismatch::Target.into());
    }
    let (id, target, action) = asked;
    let act = match &call.argument {
        Some(tilo_actions::remote::InvokeArgument::Json(object)) => {
            serde_json::from_value::<Act>(serde_json::Value::Object(object.clone()))
                .ok()
                .filter(|signed| {
                    signed.id == id
                        && signed.target.as_deref() == target
                        && &signed.action == action
                })
        }
        _ => None,
    };
    let Some(act) = act.filter(|_| call.argument_signed() == Some(true)) else {
        return Err(StatementMismatch::Arguments.into());
    };
    if !statement.fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    Ok((
        signer_of(signed, workspace, revocations, (now_ns, None))?,
        act.call,
    ))
}

/// Check that a change written at `written_ns` lies within the press `signed` that it keeps,
/// when `signed` is a press ([`SignedInvocation::pressed_in`]). The change must be written no
/// later than [`PRESS_RUN_LIMIT_NS`] after the press was signed, and no earlier than the clocks'
/// tolerance allows ([`INVOCATION_SIGNATURE_TOLERANCE_NS`]). Both times are signed, so every
/// device that reads the change, now or years later, reaches the same verdict. A call that is
/// not a press passes.
///
/// # Errors
/// [`InvocationError::Stale`] for a change written after the press's run limit, or for a press
/// dated later than the change it covers.
pub fn within_press_run(signed: &SignedInvocation, written_ns: u64) -> Result<(), InvocationError> {
    if signed.pressed_in().is_none() {
        return Ok(());
    }
    let issued = signed.statement().issued_at_ns;
    let future = issued > written_ns.saturating_add(INVOCATION_SIGNATURE_TOLERANCE_NS);
    if future || written_ns.saturating_sub(issued) > PRESS_RUN_LIMIT_NS {
        return Err(InvocationError::Stale);
    }
    Ok(())
}

/// Sign, as the device `cert` names, the call its person makes with one press in a window of
/// `app` in `workspace`: the form a page's reader signs an act in ([`verify_page_call`]), whose
/// argument `act` names what was pressed. The window hands it to the app's instance with the
/// press, and every write the press makes keeps it ([`verify_act_call`]).
///
/// # Errors
/// As [`sign_invocation_now`].
pub fn sign_act_now(
    (workspace, app): (&str, &str),
    act: serde_json::Map<String, serde_json::Value>,
    cert: &DeviceCert,
    signer: &dyn DeviceSigner,
    now_ns: u64,
) -> Result<tilo_actions::remote::SignedCall, InvocationError> {
    let mut request = InvokeRequest {
        asks: false,
        target: tilo_actions::remote::RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new(
                app,
                tilo_actions::remote::signed_invocation::PRESS_ACT,
            ),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(act),
        invocation: tilo_actions::InvocationId::new(),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    request.signed = Some(Box::new(sign_invocation_now(
        workspace, &request, cert, signer, now_ns,
    )?));
    tilo_actions::remote::SignedCall::of(&request).ok_or(InvocationError::Unsigned)
}

/// Check the press `request` continues, as the one deciding it does before it admits the call as
/// the person's own through the app `app` it is made in: the call the person's device signed for
/// their press in that app's window ([`sign_act_now`]), which the call carries as its proof
/// ([`tilo_actions::remote::SignedInvocation::pressed_in`]). Checks that the call continues that
/// press, that the press was made in `app` in `workspace`, its signature, its freshness at
/// `now_ns`, and the signer's certificate, its chain and its revocation now: the key `device` of
/// the person `person` it names as the caller. A press spent once already is the decider's to
/// refuse; this checks the press alone.
///
/// # Errors
/// The first check that fails, as [`InvocationError`].
pub fn verify_press(
    workspace: &str,
    request: &InvokeRequest,
    (app, person, device): (&str, &[u8; 32], &[u8; 32]),
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let press = request.signed.as_deref().ok_or(InvocationError::Unsigned)?;
    if !press.serves(request) {
        return Err(StatementMismatch::OnBehalfOf.into());
    }
    if press.pressed_in() != Some(app) {
        return Err(StatementMismatch::Target.into());
    }
    check_signature(press, None)?;
    let statement = press.statement();
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    if !statement.fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    let cert = signer_of(press, workspace, revocations, (now_ns, None))?;
    if &cert.user_public_key != person || &cert.device_public_key != device {
        return Err(InvocationError::NotInvoker);
    }
    Ok(cert)
}

/// Check the call a write keeps for the act it serves, as the workspace's service does before it
/// names the caller who signed it as the write's maker: its signature, made by the key `signer`
/// (a page reader's device, or the device of the person whose window it is); that it names
/// `workspace`, `app` and `invocation`, the act the write serves; and its freshness at `now_ns`.
/// A page's act ([`verify_page_call`]) and a press in a window ([`sign_act_now`]) are both checked
/// so. The certificate is every holder's to check again with the change ([`verify_recorded`]).
///
/// # Errors
/// The first check that fails, as [`InvocationError`].
pub fn verify_act_call(
    call: &tilo_actions::remote::SignedCall,
    (workspace, app, invocation): (&str, &str, &str),
    signer: &[u8; 32],
    now_ns: u64,
) -> Result<(), InvocationError> {
    let statement = call.signed.statement();
    if statement.signer != *signer {
        return Err(InvocationError::SignerMismatch);
    }
    check_signature(&call.signed, None)?;
    if statement.workspace != workspace {
        return Err(StatementMismatch::Workspace.into());
    }
    if statement.target.address.resource != app {
        return Err(StatementMismatch::Target.into());
    }
    if statement.invocation.0.to_string() != invocation {
        return Err(StatementMismatch::Invocation.into());
    }
    if !statement.fresh_at(now_ns) {
        return Err(InvocationError::Stale);
    }
    Ok(())
}

/// Check `request` in `workspace` as [`verify_invocation`] does, for the agent `agent` acting
/// with its own key for the person `person`: the key that signed is one that person certified
/// for that agent, reaching this workspace, and the very key `agent_key` the caller was
/// admitted as.
///
/// # Errors
///
/// As [`verify_invocation`]; [`InvocationError::NotAgentSigned`] when a device's own key or a
/// key that acts as the person signed, [`InvocationError::NotInvoker`] when another person's
/// key signed, or a key certified for another agent or for no agent in particular.
pub fn verify_agent_invocation(
    workspace: &str,
    request: &InvokeRequest,
    (person, agent, agent_key): (&[u8; 32], &str, &[u8; 32]),
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let cert = verify_invocation(workspace, request, revocations, now_ns)?;
    signed_by_agent(cert, (person, agent, agent_key))
}

/// Check the invocation `request` serves ([`verify_served`]) for the agent `agent` acting with its
/// own key for the person `person`, as [`verify_agent_invocation`] checks a call the agent signs
/// itself: what an app asks while it runs that agent's invocation, which the app's host carries as
/// the call's proof. Whether the invocation still runs, and whether it called the app that asks,
/// is for whoever decides the call.
///
/// # Errors
///
/// As [`verify_served`] and [`verify_agent_invocation`].
pub fn verify_served_agent(
    workspace: &str,
    request: &InvokeRequest,
    (person, agent, agent_key): (&[u8; 32], &str, &[u8; 32]),
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, InvocationError> {
    let cert = verify_served(workspace, request, revocations, now_ns)?;
    signed_by_agent(cert, (person, agent, agent_key))
}

/// `cert`, when it is the key `agent_key` that `person` certified for the agent `agent`.
fn signed_by_agent(
    cert: DeviceCert,
    (person, agent, agent_key): (&[u8; 32], &str, &[u8; 32]),
) -> Result<DeviceCert, InvocationError> {
    if !signs_as_agent(&cert, agent) {
        return Err(InvocationError::NotAgentSigned);
    }
    if &cert.user_public_key != person
        || &cert.device_public_key != agent_key
        || !certified_for(&cert, agent)
    {
        return Err(InvocationError::NotInvoker);
    }
    Ok(cert)
}

/// Whether the agent's key `cert` was certified for the agent `agent` alone: a key's agent is
/// the key its id names, an agent device acts by the delegation naming it beside its
/// certificate, and any other agent's grant names it ([`tilo_user_identity::AgentScope::is_agent`]).
/// A grant naming only a workspace, or every one, is no single agent's.
fn certified_for(cert: &DeviceCert, agent: &str) -> bool {
    match tilo_member_types::key_of_agent(agent) {
        Some(key) => key == cert.device_public_key,
        None => cert.capabilities.agent.as_ref().map_or_else(
            || cert.capabilities == tilo_user_identity::DeviceCapabilities::nothing(),
            |scope| scope.is_agent(agent),
        ),
    }
}

/// Whether `cert` is a key its person certified for an agent: an agent's grant, or an agent
/// device's certificate, which carries no capability and acts by the delegation beside it.
/// Never a device's own key, nor a key the person made for their own programs: that one signs
/// only as the agent it is itself ([`signs_as_agent`]).
fn agent_grant(cert: &DeviceCert) -> bool {
    let capabilities = &cert.capabilities;
    (capabilities.agent.is_some() && !capabilities.server_key)
        || *capabilities == tilo_user_identity::DeviceCapabilities::nothing()
}

/// Whether `cert` signs as the agent `agent`: a key its person certified for an agent
/// ([`agent_grant`]), or a key the person made for their own programs acting as the agent the
/// key itself is ([`tilo_member_types::key_agent_id`]), which is how every host admits such a
/// key. That key signs for no other agent, and a device's own key signs for none.
fn signs_as_agent(cert: &DeviceCert, agent: &str) -> bool {
    agent_grant(cert)
        || (cert.capabilities.agent.is_some()
            && tilo_member_types::key_of_agent(agent) == Some(cert.device_public_key))
}

/// The agent `acting` names as the one who acted with its own key: an agent no device of its
/// person handed its session to. `None` for a person, and for an agent a person's own device
/// signs for ([`tilo_member_types::Acting::handed`]).
fn own_key_agent(acting: &tilo_member_types::Acting) -> Option<&str> {
    acting.agent_id().filter(|_| !acting.handed)
}

/// That the invoker a change names and the key that signed its invocation agree: an agent
/// acting with its own key is signed by a key of the person it acts for certified for that
/// agent ([`certified_for`]), and an agent's grant signs only for an agent, never as its
/// person: for itself, or for a sub-agent it started, which it hands its work as a person's
/// device hands an agent its session.
fn agent_signed(
    invoker: Option<&tilo_member_types::Acting>,
    cert: &DeviceCert,
) -> Result<(), InvocationError> {
    let agent = invoker.and_then(own_key_agent);
    match (agent, agent_grant(cert)) {
        (Some(agent), _) if !signs_as_agent(cert, agent) => Err(InvocationError::NotAgentSigned),
        (None, true) if !invoker.is_some_and(|acting| acting.handed && acting.is_agent()) => {
            Err(InvocationError::NotInvoker)
        }
        (Some(agent), true) if !certified_for(cert, agent) => Err(InvocationError::NotInvoker),
        _ => Ok(()),
    }
}

/// Whether `signed` is signed as a change naming `acting` needs its call signed
/// ([`verify_recorded`]): by a device of a person `acting` names, and for an agent with a key of
/// its own, by that key. A host keeps such a call as it is; any other it carries out for an agent
/// it signs itself, as the device that carried it out.
#[must_use]
pub fn signs_for(acting: &tilo_member_types::Acting, signed: &SignedInvocation) -> bool {
    let Ok(cert) = decode_cert(signed.signer_cert()) else {
        return false;
    };
    let person = hex::encode(cert.user_public_key);
    acting.people().contains(&person.as_str()) && agent_signed(Some(acting), &cert).is_ok()
}

/// The app `request`'s caller acts through, as the signature it carries binds it: the app its
/// context names, where its signature was made through that app
/// ([`InvocationStatement::signing_message_through`]). `None` for a call the person made
/// themselves, and for one whose signature binds no app. What a host decides a verified call as:
/// the person through this app, by its own workspace's grants, never by the sender's.
#[must_use]
pub fn signed_app(request: &InvokeRequest) -> Option<&str> {
    let app = signed_through(request)?;
    let signed = request.signed.as_deref()?;
    check_signature(signed, Some(app)).is_ok().then_some(app)
}

/// That `signed`'s signature verifies under the key it names, as made through `app`, or by the
/// person themselves where `app` is `None`.
fn check_signature(signed: &SignedInvocation, app: Option<&str>) -> Result<(), InvocationError> {
    let statement = signed.statement();
    let key = ed25519_dalek::VerifyingKey::from_bytes(&statement.signer)
        .map_err(|_| InvocationError::Signature)?;
    key.verify_strict(
        &statement.signing_message_through(app),
        &ed25519_dalek::Signature::from_bytes(signed.signature()),
    )
    .map_err(|_| InvocationError::Signature)
}

/// That `signed` verifies as made through `named`, the app who a call or a change names as acting
/// through, or as the person's own: a host may name the app a call ran in beside a call the person
/// made, but never leave out, or change, the app a call was signed through.
fn check_signature_named(
    signed: &SignedInvocation,
    named: Option<&str>,
) -> Result<(), InvocationError> {
    match named {
        Some(app) => check_signature(signed, Some(app)).or_else(|_| check_signature(signed, None)),
        None => check_signature(signed, None),
    }
}

/// The certificate `signed` carries, checked: it certifies the signing key,
/// chains to its person's root and is valid at `at_ns`, is not revoked in
/// `revocations` (counted from `revoked_from`, when given, else whenever it
/// was), and a grant reaches `workspace`.
fn signer_of(
    signed: &SignedInvocation,
    workspace: &str,
    revocations: &RevocationList,
    (at_ns, revoked_from): (u64, Option<u64>),
) -> Result<DeviceCert, InvocationError> {
    let cert = proven_signer(signed, revocations, (at_ns, revoked_from))?;
    // An agent's grant reaches what its scope names; a device confined to one workspace (a
    // workspace's VM, or one placed for its records) reaches that one alone.
    if !cert.capabilities.reaches_workspace(workspace)
        || cert
            .capabilities
            .agent
            .as_ref()
            .is_some_and(|scope| !scope.reaches(workspace))
    {
        return Err(InvocationError::OutOfScope);
    }
    Ok(cert)
}

/// The certificate of the key that signed `signed`: the one it carries for the signing key,
/// valid at `at_ns` and not revoked in `revocations` (from `revoked_from`, where given). What
/// workspace a grant reaches is not checked here.
fn proven_signer(
    signed: &SignedInvocation,
    revocations: &RevocationList,
    (at_ns, revoked_from): (u64, Option<u64>),
) -> Result<DeviceCert, InvocationError> {
    let cert = decode_cert(signed.signer_cert())?;
    if cert.device_public_key != signed.statement().signer {
        return Err(InvocationError::SignerMismatch);
    }
    verify_device_cert_at(&cert, at_ns).map_err(InvocationError::Certificate)?;
    let revoked = match revoked_from {
        Some(from) => revocations.refuses_at(&cert, from),
        None => revocations.refuses(&cert),
    };
    if revoked {
        return Err(InvocationError::Revoked);
    }
    Ok(cert)
}

fn decode_cert(bytes: &[u8]) -> Result<DeviceCert, InvocationError> {
    if bytes.len() > MAX_SIGNER_CERT_BYTES {
        return Err(InvocationError::Encoding);
    }
    match postcard::take_from_bytes::<DeviceCert>(bytes) {
        Ok((cert, [])) => Ok(cert),
        _ => Err(InvocationError::Encoding),
    }
}

/// The invocation ids a host admitted within the freshness window, so one id
/// names one request: the same id signed again for the same request by the
/// same key is a retry, which the host's invocation log answers with what the
/// first did, and the same id for anything else is a conflict.
#[derive(Debug, Default)]
pub struct InvocationReplay {
    seen: std::collections::HashMap<tilo_actions::InvocationId, Seen>,
}

#[derive(Debug)]
struct Seen {
    /// The request as signed, without its issue time.
    request: [u8; 32],
    /// When the last statement for it was issued.
    issued_at_ns: u64,
}

/// At most this many invocations are remembered; past it, the oldest go
/// first. The freshness window bounds what a forgotten one could replay.
const MAX_REMEMBERED: usize = 65_536;

impl InvocationReplay {
    /// Admit the verified `signed` at `now_ns`.
    ///
    /// # Errors
    ///
    /// [`InvocationError::Replayed`] when its id was admitted within the
    /// window for another request or another signer.
    pub fn admit(&mut self, signed: &SignedInvocation, now_ns: u64) -> Result<(), InvocationError> {
        let statement = signed.statement();
        let floor = now_ns.saturating_sub(INVOCATION_SIGNATURE_TOLERANCE_NS);
        if self.seen.len() >= MAX_REMEMBERED {
            self.seen.retain(|_, seen| seen.issued_at_ns >= floor);
            if self.seen.len() >= MAX_REMEMBERED
                && let Some(oldest) = self
                    .seen
                    .iter()
                    .min_by_key(|(_, seen)| seen.issued_at_ns)
                    .map(|(id, _)| *id)
            {
                self.seen.remove(&oldest);
            }
        }
        let request = request_digest(statement);
        match self.seen.get_mut(&statement.invocation) {
            Some(seen) if seen.issued_at_ns >= floor && seen.request != request => {
                Err(InvocationError::Replayed)
            }
            Some(seen) => {
                seen.request = request;
                seen.issued_at_ns = seen.issued_at_ns.max(statement.issued_at_ns);
                Ok(())
            }
            None => {
                self.seen.insert(
                    statement.invocation,
                    Seen {
                        request,
                        issued_at_ns: statement.issued_at_ns,
                    },
                );
                Ok(())
            }
        }
    }
}

impl InvocationReplay {
    /// Admit the verified `signed` at `now_ns` once, where even a retry of it is refused: a call
    /// a device outside the workspace carries for its signer, which that device could otherwise
    /// send again to read what the record holds by then.
    ///
    /// # Errors
    ///
    /// [`InvocationError::Replayed`] when its id was admitted within the window at all.
    pub fn admit_once(
        &mut self,
        signed: &SignedInvocation,
        now_ns: u64,
    ) -> Result<(), InvocationError> {
        let floor = now_ns.saturating_sub(INVOCATION_SIGNATURE_TOLERANCE_NS);
        if self
            .seen
            .get(&signed.statement().invocation)
            .is_some_and(|seen| seen.issued_at_ns >= floor)
        {
            return Err(InvocationError::Replayed);
        }
        self.admit(signed, now_ns)
    }
}

/// What a statement asks, whenever it was issued.
fn request_digest(statement: &InvocationStatement) -> [u8; 32] {
    let timeless = InvocationStatement {
        issued_at_ns: 0,
        ..statement.clone()
    };
    *blake3::hash(&timeless.signing_message()).as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::{InvokeArgument, RemoteActionTarget};
    use tilo_member_types::Acting;
    use tilo_user_identity::{
        AgentScope, DeviceCapabilities, RevocationEntry, RevocationReason, UserIdentity,
        prepare_minted_grant, sign_device_cert, sign_revocation_entry,
    };

    const WORKSPACE: &str = "6f1d2c3b-4a59-4e7f-8a1b-2c3d4e5f6a7b";
    const NOW: u64 = 10_000_000_000_000;

    /// A kind every app keeps records of names a change only in the app the call is made to,
    /// whether the call reaches it by its id or by its token in the workspace, and so does the
    /// app's id for a step through its history; the app's own address names it from any caller.
    #[test]
    fn a_shared_kind_names_a_change_only_in_the_called_app() {
        let kind = "tilolang.personal";
        let writer = "so.tilo.word-processor";
        let pdf = "so.tilo.pdf-viewer";
        let token =
            tilo_actions::remote::application_action_target(WORKSPACE, writer, kind, "x").provider;
        let names = |provider: &str, resource: &str, pressed: bool, history_only: bool| {
            let target = RemoteActionTarget {
                provider: provider.into(),
                address: ActionAddress::new(resource, "view-state"),
            };
            call_names(&target, WORKSPACE, writer, pressed, history_only, |named| {
                named == kind
            })
        };
        // The kind, in the app called by its id or its token, and in no other.
        assert!(names(writer, kind, false, false));
        assert!(names(&token, kind, false, false));
        assert!(!names(pdf, kind, false, false));
        assert!(!names("2", kind, false, false));
        // The app's own address, from any caller.
        assert!(names(pdf, &format!("tl:{writer}"), false, false));
        // The app's id: a press in its window, or a step through its history in a call made to it.
        assert!(names(writer, writer, true, false));
        assert!(names(writer, writer, false, true));
        assert!(names(&token, writer, false, true));
        assert!(!names(pdf, writer, false, true));
        assert!(!names("2", writer, false, true));
        assert!(!names(pdf, writer, false, false));
        // A token naming the app in another workspace is no call made to it here.
        let elsewhere = tilo_actions::remote::application_action_target(
            "0b0b0b0b-0b0b-4b0b-8b0b-0b0b0b0b0b0b",
            writer,
            kind,
            "x",
        )
        .provider;
        assert!(!names(&elsewhere, kind, false, false));
        assert!(!names(&elsewhere, writer, false, true));
    }

    fn cert_of(root: &SigningKey, key: &SigningKey, expires_at_ns: Option<u64>) -> DeviceCert {
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "laptop".into(),
            capabilities: DeviceCapabilities::primary(),
            issued_at_ns: 1,
            expires_at_ns,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, root).unwrap();
        cert
    }

    /// `key` certified by `root` as an agent's grant reaching `scope`, as a person's device
    /// certifies the key it gives an agent.
    fn agent_grant_of(root: &SigningKey, key: &SigningKey, scope: AgentScope) -> DeviceCert {
        let mut cert = cert_of(root, key, Some(NOW + 1_000_000_000));
        cert.capabilities = DeviceCapabilities::agent_grant(scope);
        sign_device_cert(&mut cert, root).unwrap();
        cert
    }

    fn request() -> InvokeRequest {
        InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: "so.tilo.notes".into(),
                address: ActionAddress::new("note:1", "rename"),
            },
            argument: InvokeArgument::Text("Plan".into()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    fn signed(
        request: &InvokeRequest,
        cert: &DeviceCert,
        key: &SigningKey,
        at: u64,
    ) -> InvokeRequest {
        let mut request = request.clone();
        request.signed = Some(Box::new(
            sign_invocation_now(WORKSPACE, &request, cert, key, at).unwrap(),
        ));
        request
    }

    tilo_test_env::scenario! {
        fn a_host_takes_an_invocation_only_as_its_signer_signed_it;

        phase a_signed_invocation_verifies_as_its_signer;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let asked = signed(&request(), &cert, &key, NOW);
            let verified = verify_invocation(WORKSPACE, &asked, &RevocationList::new(), NOW).unwrap();
            assert_eq!(verified, cert);
        }

        phase a_changed_workspace_target_or_argument_is_refused;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let asked = signed(&request(), &cert, &key, NOW);
            let none = RevocationList::new();
            assert_eq!(
                verify_invocation("another", &asked, &none, NOW),
                Err(InvocationError::Mismatch(StatementMismatch::Workspace))
            );
            let mut retargeted = asked.clone();
            retargeted.target.address.action = "delete".into();
            assert_eq!(
                verify_invocation(WORKSPACE, &retargeted, &none, NOW),
                Err(InvocationError::Mismatch(StatementMismatch::Target))
            );
            let mut reargued = asked;
            reargued.argument = InvokeArgument::Text("Other".into());
            assert_eq!(
                verify_invocation(WORKSPACE, &reargued, &none, NOW),
                Err(InvocationError::Mismatch(StatementMismatch::Arguments))
            );
            // A statement rewritten to match is no longer the one signed.
            let mut forged = reargued;
            let original = forged.signed.take().unwrap();
            let rewritten = InvocationStatement::of(WORKSPACE, &forged, NOW, original.statement().signer);
            forged.signed = Some(Box::new(SignedInvocation::new(
                rewritten,
                *original.signature(),
                original.signer_cert().to_vec(),
            )));
            assert_eq!(
                verify_invocation(WORKSPACE, &forged, &none, NOW),
                Err(InvocationError::Signature)
            );
            assert_eq!(
                verify_invocation(WORKSPACE, &request(), &none, NOW),
                Err(InvocationError::Unsigned)
            );
        }

        phase a_call_signed_through_an_app_verifies_as_that_app_alone;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let none = RevocationList::new();
            let person = hex::encode(root.verifying_key().to_bytes());
            let through = |app: Option<&str>| {
                let mut asked = request();
                let acting = Acting::person(person.clone());
                let acting = match app {
                    Some(app) => acting.in_app(app),
                    None => acting,
                };
                asked.context = Some(tilo_actions::ActionContext {
                    invoker: Some(tilo_actions::ActionInvoker::admitted(&acting)),
                    ..Default::default()
                });
                asked
            };
            let asked = signed(&through(Some("so.tilo.notes")), &cert, &key, NOW);
            assert_eq!(verify_invocation(WORKSPACE, &asked, &none, NOW), Ok(cert.clone()));
            assert_eq!(signed_app(&asked), Some("so.tilo.notes"));
            // Named as another app, or as the person alone, it is not the call that was signed.
            for renamed in [Some("so.tilo.files"), None] {
                let mut claimed = through(renamed);
                claimed.invocation = asked.invocation;
                claimed.signed.clone_from(&asked.signed);
                assert_eq!(
                    verify_invocation(WORKSPACE, &claimed, &none, NOW),
                    Err(InvocationError::Signature),
                    "{renamed:?}"
                );
                assert_eq!(signed_app(&claimed), None, "{renamed:?}");
            }
            // The person's own call binds no app, and no app named after it is one it bound.
            let own = signed(&through(None), &cert, &key, NOW);
            assert_eq!(verify_invocation(WORKSPACE, &own, &none, NOW), Ok(cert));
            assert_eq!(signed_app(&own), None);
            let mut renamed = through(Some("so.tilo.notes"));
            renamed.invocation = own.invocation;
            renamed.signed.clone_from(&own.signed);
            assert_eq!(
                verify_invocation(WORKSPACE, &renamed, &none, NOW),
                Err(InvocationError::Signature)
            );
        }

        phase a_stale_expired_or_revoked_signer_is_refused;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let none = RevocationList::new();
            let cert = cert_of(&root, &key, None);
            let old = signed(&request(), &cert, &key, NOW - INVOCATION_SIGNATURE_TOLERANCE_NS - 1);
            assert_eq!(verify_invocation(WORKSPACE, &old, &none, NOW), Err(InvocationError::Stale));
            let expiring = cert_of(&root, &key, Some(NOW - 1));
            let expired = signed(&request(), &expiring, &key, NOW);
            assert_eq!(
                verify_invocation(WORKSPACE, &expired, &none, NOW),
                Err(InvocationError::Certificate(DeviceCertError::Expired))
            );
            let mut entry = RevocationEntry {
                user_public_key: root.verifying_key().to_bytes(),
                revoked_device_public_key: cert.device_public_key,
                revoked_at_ns: 500,
                reason: RevocationReason::Compromised,
                signature: [0; 64],
            };
            sign_revocation_entry(&mut entry, &root).unwrap();
            let mut revoked = RevocationList::new();
            revoked.insert(entry).unwrap();
            let asked = signed(&request(), &cert, &key, NOW);
            assert_eq!(
                verify_invocation(WORKSPACE, &asked, &revoked, NOW),
                Err(InvocationError::Revoked)
            );
            // Another key cannot sign under this certificate.
            let other = SigningKey::from_bytes(&[8; 32]);
            assert_eq!(
                sign_invocation_now(WORKSPACE, &request(), &cert, &other, NOW),
                Err(InvocationError::SignerMismatch)
            );
        }

        phase a_minted_key_carries_its_issuer_and_reaches_only_its_workspace;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let account = SigningKey::from_bytes(&[9; 32]);
            let mut issuer = cert_of(&root, &account, Some(NOW + 1_000_000_000));
            issuer.capabilities = DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces);
            sign_device_cert(&mut issuer, &root).unwrap();
            let minted_key = SigningKey::from_bytes(&[10; 32]);
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let mut minted = prepare_minted_grant(
                &issuer,
                minted_key.verifying_key().to_bytes(),
                workspace,
                "script",
                2,
                NOW + 1_000_000_000,
            );
            sign_device_cert(&mut minted, &account).unwrap();
            let asked = signed(&request(), &minted, &minted_key, NOW);
            let none = RevocationList::new();
            let verified = verify_invocation(WORKSPACE, &asked, &none, NOW).unwrap();
            assert_eq!(verified.issuer.as_deref(), Some(&issuer));
            let mut elsewhere = request();
            let other = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
            elsewhere.signed = Some(Box::new(
                sign_invocation_now(other, &elsewhere, &minted, &minted_key, NOW).unwrap(),
            ));
            assert_eq!(
                verify_invocation(other, &elsewhere, &none, NOW),
                Err(InvocationError::OutOfScope)
            );
        }

        phase a_workspaces_vm_signs_for_its_workspace_alone;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[12; 32]);
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let mut vm = cert_of(&root, &key, None);
            vm.capabilities = DeviceCapabilities::workspace_device(workspace);
            sign_device_cert(&mut vm, &root).unwrap();
            let none = RevocationList::new();
            let asked = signed(&request(), &vm, &key, NOW);
            assert_eq!(verify_invocation(WORKSPACE, &asked, &none, NOW), Ok(vm.clone()));
            for elsewhere in ["0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d", ""] {
                let mut there = request();
                there.signed = Some(Box::new(
                    sign_invocation_now(elsewhere, &there, &vm, &key, NOW).unwrap(),
                ));
                assert_eq!(
                    verify_invocation(elsewhere, &there, &none, NOW),
                    Err(InvocationError::OutOfScope),
                    "a VM signs for no workspace but its own: {elsewhere:?}"
                );
                if elsewhere.is_empty() {
                    assert_eq!(
                        verify_host_invocation(&there, &none, NOW),
                        Err(InvocationError::OutOfScope),
                        "a VM asks its host for nothing"
                    );
                }
            }
        }

        phase an_agent_asks_only_under_the_key_its_person_certified_for_it;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let person = root.verifying_key().to_bytes();
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let key = |seed| SigningKey::from_bytes(&[seed; 32]);
            let grant = |key: &SigningKey, scope| agent_grant_of(&root, key, scope);
            let mut own = cert_of(&root, &key(13), None);
            own.capabilities = DeviceCapabilities::own_key_grant(AgentScope::Workspace(workspace));
            sign_device_cert(&mut own, &root).unwrap();
            let mut entry = RevocationEntry {
                user_public_key: person,
                revoked_device_public_key: key(11).verifying_key().to_bytes(),
                revoked_at_ns: NOW - 1,
                reason: RevocationReason::Compromised,
                signature: [0; 64],
            };
            sign_revocation_entry(&mut entry, &root).unwrap();
            let mut revoked = RevocationList::new();
            revoked.insert(entry).unwrap();
            let none = RevocationList::new();
            let agent = key(11).verifying_key().to_bytes();
            let scribe = |workspace| AgentScope::agent_in(workspace, "scribe");
            let ours = grant(&key(11), scribe(workspace));
            for (cert, by, revocations, expected) in [
                (ours.clone(), key(11), &none, Ok(ours.clone())),
                // A key the person made to act as themselves never acts as their agent.
                (own, key(13), &none, Err(InvocationError::NotAgentSigned)),
                // Another of their agents' keys is not this agent's, nor is a key certified for
                // another agent, or for no agent in particular, though the very key signs.
                (grant(&key(14), scribe(workspace)), key(14), &none, Err(InvocationError::NotInvoker)),
                (grant(&key(11), AgentScope::agent_in(workspace, "critic")), key(11), &none, Err(InvocationError::NotInvoker)),
                (grant(&key(11), AgentScope::Workspace(workspace)), key(11), &none, Err(InvocationError::NotInvoker)),
                (grant(&key(11), scribe([7; 16])), key(11), &none, Err(InvocationError::OutOfScope)),
                (ours, key(11), &revoked, Err(InvocationError::Revoked)),
            ] {
                let asked = signed(&request(), &cert, &by, NOW);
                assert_eq!(
                    verify_agent_invocation(WORKSPACE, &asked, (&person, "scribe", &agent), revocations, NOW),
                    expected
                );
            }
            // A key the person made for their programs acts as the agent it is itself, and as
            // no other.
            let mut server_key = cert_of(&root, &key(15), None);
            server_key.capabilities = DeviceCapabilities::server_key_grant();
            sign_device_cert(&mut server_key, &root).unwrap();
            let keyed = key(15).verifying_key().to_bytes();
            let asked = signed(&request(), &server_key, &key(15), NOW);
            let as_agent = |agent: &str| {
                verify_agent_invocation(WORKSPACE, &asked, (&person, agent, &keyed), &none, NOW)
            };
            assert_eq!(as_agent(&tilo_member_types::key_agent_id(&keyed)), Ok(server_key.clone()));
            assert_eq!(as_agent("scribe"), Err(InvocationError::NotAgentSigned));
            assert_eq!(
                as_agent(&tilo_member_types::key_agent_id(&[9; 32])),
                Err(InvocationError::NotAgentSigned)
            );
        }

        phase an_apps_call_for_an_agents_invocation_proves_that_agent_alone;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let person = root.verifying_key().to_bytes();
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let key = SigningKey::from_bytes(&[11; 32]);
            let agent = key.verifying_key().to_bytes();
            let ours = agent_grant_of(&root, &key, AgentScope::agent_in(workspace, "scribe"));
            let parent = signed(&request(), &ours, &key, NOW);
            let child_of = |parent: &InvokeRequest| {
                let mut child = request();
                child.on_behalf_of = Some(parent.invocation);
                child.signed.clone_from(&parent.signed);
                child
            };
            let mut entry = RevocationEntry {
                user_public_key: person,
                revoked_device_public_key: agent,
                revoked_at_ns: NOW - 1,
                reason: RevocationReason::Compromised,
                signature: [0; 64],
            };
            sign_revocation_entry(&mut entry, &root).unwrap();
            let mut revoked = RevocationList::new();
            revoked.insert(entry).unwrap();
            let none = RevocationList::new();
            let served = |asked: &InvokeRequest, agent_id: &str, revocations: &RevocationList| {
                verify_served_agent(WORKSPACE, asked, (&person, agent_id, &agent), revocations, NOW)
            };
            assert_eq!(served(&child_of(&parent), "scribe", &none), Ok(ours));
            assert_eq!(
                served(&child_of(&parent), "critic", &none),
                Err(InvocationError::NotInvoker),
                "it proves no other agent"
            );
            assert_eq!(
                served(&child_of(&parent), "scribe", &revoked),
                Err(InvocationError::Revoked),
                "a key taken back proves nothing"
            );
            let mut elsewhere = child_of(&parent);
            elsewhere.on_behalf_of = Some(tilo_actions::InvocationId::new());
            assert_eq!(
                served(&elsewhere, "scribe", &none),
                Err(InvocationError::Mismatch(StatementMismatch::OnBehalfOf)),
                "a call naming another invocation is not proven by this one"
            );
            assert_eq!(
                served(&parent, "scribe", &none),
                Err(InvocationError::Mismatch(StatementMismatch::OnBehalfOf)),
                "the invocation is no call it serves"
            );
        }

        phase a_change_names_an_agent_only_when_its_own_key_asked;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let person = hex::encode(root.verifying_key().to_bytes());
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let agent_key = SigningKey::from_bytes(&[11; 32]);
            let agent = agent_grant_of(&root, &agent_key, AgentScope::agent_in(workspace, "scout"));
            let laptop = SigningKey::from_bytes(&[12; 32]);
            let device = cert_of(&root, &laptop, None);
            let by_agent = signed(&request(), &agent, &agent_key, NOW);
            let by_device = signed(&request(), &device, &laptop, NOW);
            let for_person = |acting: Acting| acting.acting_for(Acting::person(person.clone()));
            let kept = |asked: &InvokeRequest, invoker: &Acting, signed: bool| {
                verify_recorded(
                    &tilo_actions::ActionContext {
                        source_invocation: Some(asked.invocation),
                        signed: signed.then(|| tilo_actions::remote::SignedCall::of(asked).map(Box::new)).flatten(),
                        invoker: Some(tilo_actions::ActionInvoker::admitted(invoker)),
                        ..tilo_actions::ActionContext::default()
                    },
                    (WORKSPACE, "so.tilo.notes", None),
                    &RevocationList::new(),
                    (NOW, NOW),
                    None,
                )
            };
            let scout = for_person(Acting::agent("scout", person.clone()));
            assert_eq!(kept(&by_agent, &scout, true), Ok(Some(agent.clone())));
            // The agent's key never stands for its person, nor for a key's agent it is not.
            let keyed = for_person(Acting::agent(tilo_member_types::key_agent_id(&[9; 32]), person.clone()));
            let critic = for_person(Acting::agent("critic", person.clone()));
            for invoker in [Acting::person(person.clone()), keyed, critic] {
                assert_eq!(kept(&by_agent, &invoker, true), Err(InvocationError::NotInvoker));
            }
            // An agent only its person's device signed for, or that kept no signed call, is refused.
            assert_eq!(kept(&by_device, &scout, true), Err(InvocationError::NotAgentSigned));
            assert_eq!(kept(&by_agent, &scout, false), Err(InvocationError::NotAgentSigned));
            // An agent the person's own device handed its session to is that device's to sign.
            let handed = Acting::handed_agent("scout", person.as_str());
            assert_eq!(kept(&by_device, &handed, true), Ok(Some(device)));
            // A sub-agent the agent started works under the agent's key.
            let helper = Acting::handed_agent("helper", person.as_str());
            assert_eq!(kept(&by_agent, &helper, true), Ok(Some(agent)));
            // A key the person made for their programs is kept as the agent it is itself, and its
            // signature names no other agent, nor the agent the key's id names unsigned.
            let program = SigningKey::from_bytes(&[13; 32]);
            let mut server_key = cert_of(&root, &program, None);
            server_key.capabilities = DeviceCapabilities::server_key_grant();
            sign_device_cert(&mut server_key, &root).unwrap();
            let by_key = signed(&request(), &server_key, &program, NOW);
            let itself = for_person(Acting::agent(tilo_member_types::key_agent_id(
                &program.verifying_key().to_bytes(),
            ), "ada"));
            assert_eq!(kept(&by_key, &itself, true), Ok(Some(server_key)));
            assert_eq!(kept(&by_key, &scout, true), Err(InvocationError::NotAgentSigned));
            assert_eq!(kept(&by_key, &itself, false), Err(InvocationError::NotAgentSigned));
        }

        phase a_change_outside_the_calls_target_is_refused;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let asked = signed(&request(), &cert, &key, NOW);
            let acting = Acting::person(hex::encode(cert.user_public_key));
            let change = |id: &str, kind: &str, action: &str| {
                let mut context = tilo_actions::ActionContext {
                    source_invocation: Some(asked.invocation),
                    signed: tilo_actions::remote::SignedCall::of(&asked).map(Box::new),
                    invoker: Some(tilo_actions::ActionInvoker::admitted(&acting)),
                    resource: Some(tilo_actions::ActionResource {
                        id: id.into(),
                        kind: kind.into(),
                        label: String::new(),
                    }),
                    ..tilo_actions::ActionContext::default()
                };
                context.what = Some(tilo_actions::Did::Verb(tilo_actions::VerbCall {
                    action: tilo_actions::ActionKey {
                        app: "so.tilo.notes".into(),
                        kind: "note".into(),
                        action: action.into(),
                    },
                    args: std::collections::BTreeMap::new(),
                }));
                context
            };
            let none = RevocationList::new();
            // The call's own resource and action are inside it; another of either is not.
            assert_eq!(
                verify_recorded(&change("note:1", "note", "rename"), (WORKSPACE, "so.tilo.notes", None), &none, (NOW, NOW), None),
                Ok(Some(cert))
            );
            for outside in [
                change("note:2", "note", "rename"),
                change("note:1", "note", "delete"),
            ] {
                assert_eq!(
                    verify_recorded(&outside, (WORKSPACE, "so.tilo.notes", None), &none, (NOW, NOW), None),
                    Err(InvocationError::Mismatch(StatementMismatch::Target))
                );
            }
        }

        phase a_call_at_a_tilolang_apps_own_resource_covers_the_apps_records;
        // A tilolang app publishes its own resource (`tl:<app>`), where it offers the actions
        // that take no record and those on its roots (`publish_package`): a call named there is
        // the app's, and a change of any of the app's records is inside it. A call naming the
        // app by its id covers them only as a press.
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let at = |resource: &str| {
                let mut asking = request();
                asking.target.address = ActionAddress::new(resource, "new_note");
                signed(&asking, &cert, &key, NOW)
            };
            let claim = collab_types::claim::ChangeClaim {
                change: [0; 32],
                action: collab_types::claim::ClaimedAction::Verb {
                    action: tilo_actions::ActionKey::new(
                        "so.tilo.notes",
                        "tl.so.tilo.notes.Notebook",
                        "new_note",
                    ),
                    item: None,
                },
                units: Vec::new(),
                invoker: None,
                call: None,
            };
            let record = collab_types::receipt::WrittenDocument {
                workspace: WORKSPACE,
                app: "so.tilo.notes",
                document: "root-Notebook",
            };
            let outside = |asking: &InvokeRequest| {
                carried_effect(
                    asking.signed.as_deref().expect("signed above"),
                    &record,
                    &claim,
                    None,
                )
            };
            assert!(
                !outside(&at("tl:so.tilo.notes")),
                "the app's own resource names the app"
            );
            assert!(
                outside(&at("tl:so.tilo.other")),
                "another app's resource is outside it"
            );
            // A call naming the app by its id is a press's form: one that is no press covers
            // none of the app's records, and a press covers the fields its run edits.
            assert!(outside(&at("so.tilo.notes")), "a call by the app's id that is no press");
            let typed = collab_types::claim::ChangeClaim {
                action: collab_types::claim::ClaimedAction::Edit {
                    kind: "tl.so.tilo.notes.Notebook".into(),
                    path: Vec::new(),
                },
                ..claim.clone()
            };
            let press = sign_act_now(
                (WORKSPACE, "so.tilo.notes"),
                serde_json::json!({"key": "title", "event": "press"}).as_object().unwrap().clone(),
                &cert,
                &key,
                NOW,
            )
            .unwrap();
            assert!(
                !carried_effect(&press.signed, &record, &typed, None),
                "a press in the app's window covers its records"
            );
            let unpressed = at("so.tilo.notes");
            assert!(
                carried_effect(unpressed.signed.as_deref().unwrap(), &record, &typed, None),
                "a call by the app's id that is no press covers no field it edits"
            );
            // A step through the record's history stays inside any call naming the app.
            let undone = collab_types::claim::ChangeClaim {
                action: collab_types::claim::ClaimedAction::History(tilo_actions::HistoryOp::Undo),
                ..claim.clone()
            };
            assert!(
                !carried_effect(unpressed.signed.as_deref().unwrap(), &record, &undone, None),
                "a history step under a call by the app's id"
            );
        }

        phase a_step_the_called_action_declares_counts_only_from_its_records_owner;
        // Ada keeps an item in the workspace's vault: her call names the vault's `add`, and the
        // host that keeps the vault's record writes the step `add` declares there. The same step
        // from a device that does not keep the record, and a step `add` does not declare, are
        // refused.
        {
            use tilo_action_services::vault::vault_target;
            use tilo_app_id::passwords::VAULT_KIND;
            let (root, _) = UserIdentity::generate("Ada", 1);
            let key = SigningKey::from_bytes(&[31; 32]);
            let cert = cert_of(&root, &key, None);
            let mut adding = request();
            adding.target = vault_target("add");
            let asked = signed(&adding, &cert, &key, NOW);
            let acting = Acting::person(hex::encode(cert.user_public_key));
            let passwords = VAULT_KIND;
            let step = |verb: &str| {
                let mut context = tilo_actions::ActionContext {
                    source_invocation: Some(asked.invocation),
                    signed: tilo_actions::remote::SignedCall::of(&asked).map(Box::new),
                    invoker: Some(tilo_actions::ActionInvoker::admitted(&acting)),
                    resource: Some(tilo_actions::ActionResource {
                        id: "vault-record".into(),
                        kind: passwords.into(),
                        label: String::new(),
                    }),
                    ..tilo_actions::ActionContext::default()
                };
                context.what = Some(tilo_actions::Did::Verb(tilo_actions::VerbCall {
                    action: tilo_actions::ActionKey {
                        app: String::new(),
                        kind: passwords.into(),
                        action: verb.into(),
                    },
                    args: std::collections::BTreeMap::new(),
                }));
                context
            };
            let none = RevocationList::new();
            let host = [7; 32];
            let keeper = |app| RecordHost { app, device: &host };
            let kept_by = |keeper| verify_recorded(&step("keep-sealed"), (WORKSPACE, "so.tilo.passwords", keeper), &none, (NOW, NOW), None);
            assert_eq!(kept_by(Some(keeper("so.tilo.passwords"))), Ok(Some(cert)));
            let refused = Err(InvocationError::Mismatch(StatementMismatch::Target));
            assert_eq!(kept_by(None), refused);
            assert_eq!(kept_by(Some(keeper("so.tilo.notes"))), refused);
            assert_eq!(
                verify_recorded(&step("remove-sealed"), (WORKSPACE, "so.tilo.passwords", Some(keeper("so.tilo.passwords"))), &none, (NOW, NOW), None),
                refused
            );
        }

        phase a_records_host_signs_only_the_steps_it_takes_for_an_agents_call;
        // The host carries out a turn of Ada's agent and signs the call itself, as the device
        // that carried it out: the step the use declares counts from that host, naming the agent
        // for Ada. The same call from another device, a step it does not declare, and one that
        // names Ada as having made it herself are refused.
        {
            use tilo_action_services::vault::vault_target;
            use tilo_app_id::passwords::VAULT_KIND;
            let (host_root, _) = UserIdentity::generate("Host", 1);
            let host_key = SigningKey::from_bytes(&[41; 32]);
            let host = cert_of(&host_root, &host_key, None);
            let mut filling = request();
            filling.target = vault_target("fill-page");
            let asked = signed(&filling, &host, &host_key, NOW);
            let ada = hex::encode([3; 32]);
            let agent = Acting::agent("assistant", ada.clone()).acting_for(Acting::person(ada.clone()));
            let passwords = VAULT_KIND;
            let step = |verb: &str, acting: &Acting| tilo_actions::ActionContext {
                source_invocation: Some(asked.invocation),
                signed: tilo_actions::remote::SignedCall::of(&asked).map(Box::new),
                invoker: Some(tilo_actions::ActionInvoker::admitted(acting)),
                resource: Some(tilo_actions::ActionResource {
                    id: "vault-record".into(),
                    kind: passwords.into(),
                    label: String::new(),
                }),
                what: Some(tilo_actions::Did::Verb(tilo_actions::VerbCall {
                    action: tilo_actions::ActionKey {
                        app: String::new(),
                        kind: passwords.into(),
                        action: verb.into(),
                    },
                    args: std::collections::BTreeMap::new(),
                })),
                ..tilo_actions::ActionContext::default()
            };
            let none = RevocationList::new();
            let keeper = |device| {
                Some(RecordHost {
                    app: "so.tilo.passwords",
                    device,
                })
            };
            let used = step("keep-uses", &agent);
            assert!(declared_effect(&used, "so.tilo.passwords", None));
            assert_eq!(
                verify_recorded(&used, (WORKSPACE, "so.tilo.passwords", keeper(&host.device_public_key)), &none, (NOW, NOW), None),
                Ok(Some(host.clone()))
            );
            assert!(
                verify_recorded(&used, (WORKSPACE, "so.tilo.passwords", keeper(&[9; 32])), &none, (NOW, NOW), None).is_err(),
                "another device than the keeper signed it"
            );
            assert_eq!(
                verify_recorded(
                    &step("keep-sealed", &agent),
                    (WORKSPACE, "so.tilo.passwords", keeper(&host.device_public_key)),
                    &none,
                    (NOW, NOW),
                    None
                ),
                Err(InvocationError::Mismatch(StatementMismatch::Target)),
                "a fill writes down its use and keeps no item"
            );
            assert_eq!(
                verify_recorded(
                    &step("keep-uses", &Acting::person(ada)),
                    (WORKSPACE, "so.tilo.passwords", keeper(&host.device_public_key)),
                    &none,
                    (NOW, NOW),
                    None
                ),
                Err(InvocationError::NotInvoker),
                "the host never names the person as having made it"
            );
        }

        phase an_undo_counts_as_a_step_only_where_its_call_declares_it;
        // Alice's moderation agent asks, under its own key, to take changes back in the chat:
        // the undo the host writes in the chat's record names that call and checks. The same undo
        // in another app's record, or written by a device that does not keep the record, is
        // outside what the call declares; a call that declares no undo admits none.
        {
            use tilo_actions::remote::{MODERATED_APP, MODERATION_HISTORY, MODERATION_PROVIDER, MODERATION_UNDO};
            let (root, _) = UserIdentity::generate("Alice", 1);
            let person = hex::encode(root.verifying_key().to_bytes());
            let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
            let agent_key = SigningKey::from_bytes(&[11; 32]);
            let agent = agent_grant_of(&root, &agent_key, AgentScope::agent_in(workspace, "scout"));
            let mut moderating = request();
            moderating.target = RemoteActionTarget {
                provider: MODERATION_PROVIDER.into(),
                address: ActionAddress::new(MODERATION_HISTORY, MODERATION_UNDO),
            };
            assert_eq!(
                tilo_workspace_records::effects::declared_effects(&moderating.target),
                vec![tilo_actions::ActionEffect::undo(MODERATED_APP)]
            );
            // An app's own undo takes back that app's records, wherever the invocation wrote.
            let mut taking_back = request();
            taking_back.target = RemoteActionTarget {
                provider: "2".into(),
                address: ActionAddress::new("tl:so.tilo.chat", "undo"),
            };
            assert_eq!(
                tilo_workspace_records::effects::declared_effects(&taking_back.target),
                vec![tilo_actions::ActionEffect::undo("so.tilo.chat")]
            );
            let mut another = request();
            another.target = RemoteActionTarget {
                provider: "2".into(),
                address: ActionAddress::new("so.tilo.chat", "send"),
            };
            assert!(
                tilo_workspace_records::effects::declared_effects(&another.target).is_empty(),
                "a call that declares no undo admits none"
            );
            let undo = |asked: &InvokeRequest| tilo_actions::ActionContext {
                source_invocation: Some(asked.invocation),
                signed: tilo_actions::remote::SignedCall::of(asked).map(Box::new),
                invoker: Some(tilo_actions::ActionInvoker::admitted(
                    &Acting::agent("scout", person.clone()).acting_for(Acting::person(person.clone())),
                )),
                what: Some(tilo_actions::Did::History(tilo_actions::HistoryStep {
                    op: tilo_actions::HistoryOp::Undo,
                    steps: 1,
                    of: None,
                    undoes: Some("the person's post".into()),
                    verb: "send".into(),
                })),
                ..tilo_actions::ActionContext::default()
            };
            let none = RevocationList::new();
            let host = [7; 32];
            let kept_in = |context: &tilo_actions::ActionContext, app, keeper: Option<&str>| {
                verify_recorded(
                    context,
                    (WORKSPACE, app, keeper.map(|app| RecordHost { app, device: &host })),
                    &none,
                    (NOW, NOW),
                    None,
                )
            };
            let asked = signed(&moderating, &agent, &agent_key, NOW);
            let taken = undo(&asked);
            assert!(declared_effect(&taken, MODERATED_APP, None));
            assert_eq!(kept_in(&taken, MODERATED_APP, Some(MODERATED_APP)), Ok(Some(agent.clone())));
            let outside = Err(InvocationError::Mismatch(StatementMismatch::Target));
            assert_eq!(kept_in(&taken, "so.tilo.notes", Some("so.tilo.notes")), outside);
            assert_eq!(kept_in(&taken, MODERATED_APP, None), outside);
            // A call that declares no undo admits none, from the host or anyone.
            let renaming = signed(&request(), &agent, &agent_key, NOW);
            assert_eq!(kept_in(&undo(&renaming), MODERATED_APP, Some(MODERATED_APP)), outside);
            // A page's call names its app: an undo at that page is the call's own, declared or not.
            let mut paging = request();
            paging.target = RemoteActionTarget {
                provider: "so.tilo.notes".into(),
                address: ActionAddress::new("so.tilo.notes", "undo"),
            };
            let paged = signed(&paging, &agent, &agent_key, NOW);
            assert!(!declared_effect(&undo(&paged), "so.tilo.notes", None));
            assert_eq!(kept_in(&undo(&paged), "so.tilo.notes", None), Ok(Some(agent)));
            assert_eq!(kept_in(&undo(&paged), MODERATED_APP, None), outside);
        }

        phase a_device_writes_only_for_its_own_person_and_the_agents_it_runs;
        // Ada's agent answers Bo, and Ada's device signs: the call checks, as
        // Bo and Ada are both named, but the member it names is Bo's and her
        // device may not write for him. Only Bo's own call carries it.
        {
            use tilo_action_policy::{Answer, Context, MemberAccess, Role, TreePath, WorkspacePolicy};
            use tilo_action_types::ActionKind;
            let (ada_root, _) = UserIdentity::generate("Ada", 1);
            let (bo_root, _) = UserIdentity::generate("Bo", 1);
            let (eve_root, _) = UserIdentity::generate("Eve", 1);
            let ada = hex::encode(ada_root.verifying_key().to_bytes());
            let bo = hex::encode(bo_root.verifying_key().to_bytes());
            let laptop = SigningKey::from_bytes(&[21; 32]);
            let ada_device = cert_of(&ada_root, &laptop, None);
            let eve_device = cert_of(&eve_root, &SigningKey::from_bytes(&[22; 32]), None);
            let answering_bo = Acting::handed_agent("scout", bo.as_str()).agent_of(ada.as_str());
            let kept = |asked: &InvokeRequest| {
                verify_recorded(
                    &tilo_actions::ActionContext {
                        source_invocation: Some(asked.invocation),
                        signed: tilo_actions::remote::SignedCall::of(asked).map(Box::new),
                        invoker: Some(tilo_actions::ActionInvoker::admitted(&answering_bo)),
                        ..tilo_actions::ActionContext::default()
                    },
                    (WORKSPACE, "so.tilo.notes", None),
                    &RevocationList::new(),
                    (NOW, NOW),
                    None,
                )
            };
            let by_ada = signed(&request(), &ada_device, &laptop, NOW);
            assert_eq!(kept(&by_ada), Ok(Some(ada_device)));
            // A person the chain does not name signs nothing in it.
            let by_eve = signed(&request(), &eve_device, &SigningKey::from_bytes(&[22; 32]), NOW);
            assert_eq!(kept(&by_eve), Err(InvocationError::NotInvoker));

            let mut policy = WorkspacePolicy::new(WORKSPACE, ada.as_str());
            policy.members.insert(bo, Role::Editor.into());
            let policy = policy.with_current_roles();
            let notes = TreePath::workspace(WORKSPACE).app("notes").action("append");
            let cx = Context::at(NOW);
            let signer = MemberAccess::person(policy, ada.as_str());
            assert!(
                signer.invoked_by(&answering_bo).is_none(),
                "Ada's device writes for no member Bo named"
            );
            let for_ada = Acting::handed_agent("scout", ada.as_str());
            let change = signer
                .invoked_by(&for_ada)
                .expect("Ada's device runs the agent she hands its session");
            assert_eq!(change.answer(&notes, ActionKind::Undoable, &cx), Answer::Allow);
        }

        phase one_invocation_id_names_one_request;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let first = signed(&request(), &cert, &key, NOW);
            let mut replay = InvocationReplay::default();
            replay.admit(first.signed.as_ref().unwrap(), NOW).unwrap();
            // Signed again for the same request: a retry.
            let retry = signed(&first, &cert, &key, NOW + 1);
            replay.admit(retry.signed.as_ref().unwrap(), NOW + 1).unwrap();
            // The same id for another action.
            let mut other = first;
            other.target.address.action = "delete".into();
            let other = signed(&other, &cert, &key, NOW + 2);
            assert_eq!(
                replay.admit(other.signed.as_ref().unwrap(), NOW + 2),
                Err(InvocationError::Replayed)
            );
        }

        phase a_page_call_checks_only_for_the_act_it_names;
        {
            use crate::page::PageAction;
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let act = serde_json::json!({"id": 7, "target": "notes.block-text:b1", "action": {"value": "Milk"}});
            let mut asked = request();
            asked.target = RemoteActionTarget {
                provider: "so.tilo.notes".into(),
                address: ActionAddress::new("so.tilo.notes", "act"),
            };
            asked.argument = InvokeArgument::Json(act.as_object().unwrap().clone());
            let call = tilo_actions::remote::SignedCall::of(&signed(&asked, &cert, &key, NOW)).unwrap();
            let none = RevocationList::new();
            let milk = PageAction::Value("Milk".into());
            let check = |call: &tilo_actions::remote::SignedCall, app: &str, act: (u32, Option<&str>, &PageAction)| {
                verify_page_call(call, WORKSPACE, app, act, &none, NOW)
            };
            assert_eq!(check(&call, "so.tilo.notes", (7, Some("notes.block-text:b1"), &milk)), Ok((cert.clone(), None)));
            // Another element, other text, or another app's page: not what was signed.
            let mismatch = Err(InvocationError::Mismatch(StatementMismatch::Arguments));
            assert_eq!(check(&call, "so.tilo.notes", (8, Some("notes.block-text:b1"), &milk)), mismatch);
            let eggs = PageAction::Value("Eggs".into());
            assert_eq!(check(&call, "so.tilo.notes", (7, Some("notes.block-text:b1"), &eggs)), mismatch);
            assert_eq!(
                check(&call, "mail", (7, Some("notes.block-text:b1"), &milk)),
                Err(InvocationError::Mismatch(StatementMismatch::Target))
            );
            // The argument swapped under the signature.
            let mut swapped = call;
            swapped.argument = Some(InvokeArgument::Json(
                serde_json::json!({"id": 7, "target": "notes.block-text:b1", "action": {"value": "Eggs"}})
                    .as_object()
                    .unwrap()
                    .clone(),
            ));
            assert_eq!(check(&swapped, "so.tilo.notes", (7, Some("notes.block-text:b1"), &eggs)), mismatch);
            // A press signs the call the page said the control runs, which the check answers.
            let pressed = serde_json::json!({"id": 9, "target": null, "action": "activate", "call": "c0ffee"});
            asked.argument = InvokeArgument::Json(pressed.as_object().unwrap().clone());
            let call = tilo_actions::remote::SignedCall::of(&signed(&asked, &cert, &key, NOW)).unwrap();
            assert_eq!(
                check(&call, "so.tilo.notes", (9, None, &PageAction::Activate)),
                Ok((cert, Some("c0ffee".to_owned())))
            );
            // Another call put under the signature: not what was signed.
            let mut moved = call;
            moved.argument = Some(InvokeArgument::Json(
                serde_json::json!({"id": 9, "target": null, "action": "activate", "call": "beef"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ));
            assert_eq!(check(&moved, "so.tilo.notes", (9, None, &PageAction::Activate)), mismatch);
        }

        phase a_press_call_lends_only_its_signers_act_in_its_app;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let press = serde_json::json!({"key": "send", "event": "press"});
            let call = sign_act_now(
                (WORKSPACE, "so.tilo.chat"),
                press.as_object().unwrap().clone(),
                &cert,
                &key,
                NOW,
            )
            .unwrap();
            let invocation = call.signed.statement().invocation.0.to_string();
            let signer = key.verifying_key().to_bytes();
            let check = |call: &tilo_actions::remote::SignedCall, (app, invocation): (&str, &str), signer: &[u8; 32], at: u64| {
                verify_act_call(call, (WORKSPACE, app, invocation), signer, at)
            };
            assert_eq!(check(&call, ("so.tilo.chat", &invocation), &signer, NOW), Ok(()));
            // Another person's key, another app, another act, or long after: it lends nothing.
            let other = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
            assert_eq!(
                check(&call, ("so.tilo.chat", &invocation), &other, NOW),
                Err(InvocationError::SignerMismatch)
            );
            assert_eq!(
                check(&call, ("mail", &invocation), &signer, NOW),
                Err(InvocationError::Mismatch(StatementMismatch::Target))
            );
            let later = tilo_actions::InvocationId::new().0.to_string();
            assert_eq!(
                check(&call, ("so.tilo.chat", &later), &signer, NOW),
                Err(InvocationError::Mismatch(StatementMismatch::Invocation))
            );
            assert_eq!(
                check(&call, ("so.tilo.chat", &invocation), &signer, NOW + INVOCATION_SIGNATURE_TOLERANCE_NS + 1),
                Err(InvocationError::Stale)
            );
            // A call that names the person's key without their signature is no one's.
            let forged = tilo_actions::remote::SignedCall {
                signed: SignedInvocation::new(call.signed.statement().clone(), [0; 64], call.signed.signer_cert().to_vec()),
                ..call.clone()
            };
            assert_eq!(
                check(&forged, ("so.tilo.chat", &invocation), &signer, NOW),
                Err(InvocationError::Signature)
            );
        }

        phase a_press_covers_only_what_is_written_within_its_run;
        {
            let (root, _) = UserIdentity::generate("Alice", 1);
            let person = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let press_at = |at: u64| {
                sign_act_now(
                    (WORKSPACE, "so.tilo.chat"),
                    serde_json::json!({"key": "send", "event": "press"}).as_object().unwrap().clone(),
                    &cert,
                    &key,
                    at,
                )
                .unwrap()
            };
            // A write in the app's records under the press: a store's change names no verb.
            let written = |call: &tilo_actions::remote::SignedCall, at: u64| {
                verify_recorded(
                    &tilo_actions::ActionContext {
                        source_invocation: Some(call.signed.statement().invocation),
                        signed: Some(Box::new(call.clone())),
                        invoker: Some(tilo_actions::ActionInvoker::admitted(&Acting::person(person.clone()))),
                        ..tilo_actions::ActionContext::default()
                    },
                    (WORKSPACE, "so.tilo.chat", None),
                    &RevocationList::new(),
                    (at, at),
                    None,
                )
            };
            const MINUTE: u64 = 60 * 1_000_000_000;
            const HOUR: u64 = 60 * MINUTE;
            let press = press_at(NOW);
            assert_eq!(PRESS_RUN_LIMIT_NS, 30 * MINUTE);
            assert_eq!(written(&press, NOW), Ok(Some(cert.clone())));
            assert_eq!(written(&press, NOW + 30 * MINUTE), Ok(Some(cert.clone())));
            assert_eq!(written(&press, NOW + 30 * MINUTE + 1), Err(InvocationError::Stale));
            // A press kept to write with fifty hours later is no press.
            assert_eq!(written(&press, NOW + 50 * HOUR), Err(InvocationError::Stale));
            // A press dated after the write, beyond the clocks' tolerance, is no press.
            let ahead = press_at(NOW + INVOCATION_SIGNATURE_TOLERANCE_NS);
            assert_eq!(written(&ahead, NOW), Ok(Some(cert.clone())));
            let future = press_at(NOW + INVOCATION_SIGNATURE_TOLERANCE_NS + 1);
            assert_eq!(written(&future, NOW), Err(InvocationError::Stale));
            // A sealed op is checked on the same signed times, by a holder that keeps no key.
            let record = collab_types::receipt::WrittenDocument {
                workspace: WORKSPACE,
                app: "so.tilo.chat",
                document: "root-Channel",
            };
            let claim = collab_types::claim::ChangeClaim {
                change: [0; 32],
                action: collab_types::claim::ClaimedAction::Edit {
                    kind: "tl.so.tilo.chat.Channel".into(),
                    path: Vec::new(),
                },
                units: Vec::new(),
                invoker: None,
                call: None,
            };
            let sealed = |at: u64| {
                verify_carried(&press.signed, (WORKSPACE, None, at), &record, &claim, &RevocationList::new(), None)
            };
            assert_ne!(sealed(NOW + 30 * MINUTE), Err(InvocationError::Stale));
            assert_eq!(sealed(NOW + 30 * MINUTE + 1), Err(InvocationError::Stale));
            assert_eq!(within_press_run(&press.signed, NOW + 50 * HOUR), Err(InvocationError::Stale));
            assert_eq!(within_press_run(&future.signed, NOW), Err(InvocationError::Stale));
            // A write of a press's run its writer no longer took as the person's (past the
            // press's freshness, as a job's end long after) is the app's own, and still keeps the
            // press: no holder takes it as anyone's. Within the run limit the app is no person
            // the press names; past it the press is stale.
            let own = |at: u64| {
                verify_recorded(
                    &tilo_actions::ActionContext {
                        source_invocation: Some(press.signed.statement().invocation),
                        signed: Some(Box::new(press.clone())),
                        invoker: Some(tilo_actions::ActionInvoker::admitted(
                            &Acting::by_app("so.tilo.chat").in_app("so.tilo.chat"),
                        )),
                        ..tilo_actions::ActionContext::default()
                    },
                    (WORKSPACE, "so.tilo.chat", None),
                    &RevocationList::new(),
                    (at, at),
                    None,
                )
            };
            assert_eq!(own(NOW + 10 * MINUTE), Err(InvocationError::NotInvoker));
            assert_eq!(own(NOW + 40 * MINUTE), Err(InvocationError::Stale));
            // A call that is no press keeps the earlier rule: a change is read long after.
            let called = signed(&request(), &cert, &key, NOW);
            assert_eq!(
                within_press_run(&called.signed.unwrap(), NOW + 50 * HOUR),
                Ok(())
            );
        }

        phase a_press_covers_the_writes_it_makes_in_its_apps_records;
        // Ada presses in Scratchpad's window and types into its note: the store's write of the
        // note keeps the call her device signed for the press, which names the app by its id.
        // The device that keeps the note and one that opens it later read it as hers, as a
        // device that keeps no key of the note does; a press in another app covers none of it.
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key, None);
            let act = serde_json::json!({"id": 4, "target": null, "action": "edit"});
            let press = |app| {
                sign_act_now((WORKSPACE, app), act.as_object().unwrap().clone(), &cert, &key, NOW)
                    .unwrap()
            };
            let ada = Acting::person(hex::encode(cert.user_public_key));
            let typed = |call: tilo_actions::remote::SignedCall| tilo_actions::ActionContext {
                source_invocation: Some(call.signed.statement().invocation),
                signed: Some(Box::new(call)),
                invoker: Some(tilo_actions::ActionInvoker::admitted(&ada)),
                resource: Some(tilo_actions::ActionResource {
                    id: "root-2kjbntol".into(),
                    kind: "tl.so.tilo.scratchpad.Note".into(),
                    label: String::new(),
                }),
                ..tilo_actions::ActionContext::default()
            };
            let none = RevocationList::new();
            let host = [7; 32];
            let keeper = Some(RecordHost { app: "so.tilo.scratchpad", device: &host });
            let in_note = typed(press("so.tilo.scratchpad"));
            for keeper in [keeper, None] {
                assert_eq!(
                    verify_recorded(&in_note, (WORKSPACE, "so.tilo.scratchpad", keeper), &none, (NOW, NOW), None),
                    Ok(Some(cert.clone())),
                    "a press in Scratchpad covers the note it types into"
                );
            }
            assert!(!declared_effect(&in_note, "so.tilo.scratchpad", None), "the press's own write");
            // Past the press's run limit, what it covers reads as no press.
            let late = NOW + PRESS_RUN_LIMIT_NS + 1;
            assert_eq!(
                verify_recorded(&in_note, (WORKSPACE, "so.tilo.scratchpad", keeper), &none, (late, late), None),
                Err(InvocationError::Stale)
            );
            assert_eq!(
                verify_recorded(&typed(press("so.tilo.chat")), (WORKSPACE, "so.tilo.scratchpad", keeper), &none, (NOW, NOW), None),
                Err(InvocationError::Mismatch(StatementMismatch::Target))
            );
            // A call that names the app by its id and is no press covers none of its records,
            // fresh as it is.
            let mut called = request();
            called.target = RemoteActionTarget {
                provider: "so.tilo.scratchpad".into(),
                address: ActionAddress::new("so.tilo.scratchpad", "open"),
            };
            let called = signed(&called, &cert, &key, NOW);
            let unpressed = typed(tilo_actions::remote::SignedCall::of(&called).unwrap());
            for keeper in [keeper, None] {
                assert_eq!(
                    verify_recorded(&unpressed, (WORKSPACE, "so.tilo.scratchpad", keeper), &none, (NOW, NOW), None),
                    Err(InvocationError::Mismatch(StatementMismatch::Target)),
                    "a call that is no press covers no note"
                );
            }
        }
    }

    /// The request of a caller who signed its argument's parts beside it ([`sign_parts_now`]),
    /// and its signer's certificate: everything fixed, so the messages its changes keep read the
    /// same in every build.
    fn parted() -> (InvokeRequest, DeviceCert) {
        let root = SigningKey::from_bytes(&[3; 32]);
        let key = SigningKey::from_bytes(&[7; 32]);
        let cert = cert_of(&root, &key, None);
        let mut asking = request();
        asking.invocation = "0b6b7bd1-8f8f-4f3b-9b37-3c5f0d6c1a01".parse().unwrap();
        asking.argument = InvokeArgument::Json(
            serde_json::json!({"title": "Shared plan", "note": "Ada's private note"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let mut asked = signed(&asking, &cert, &key, NOW);
        // As [`sign_parts_now`] signs it, under a fixed salt.
        let statement = asked
            .signed
            .as_deref()
            .unwrap()
            .statement()
            .clone()
            .over_parts(&asked.argument, &[5; 32]);
        let signature = collab_types::signer::sign_now(&key, statement.signing_message()).unwrap();
        carry_parts(&mut asked, statement, signature, &[5; 32]);
        (asked, cert)
    }

    /// What a change made for `asked` keeps of it, once written holding `title`: a store's stamp
    /// whose history entry names the call's resource and verb.
    fn parted_stamp(asked: &InvokeRequest, cert: &DeviceCert) -> tilo_actions::stamp::Stamp {
        let acting = Acting::person(hex::encode(cert.user_public_key));
        let context = tilo_actions::ActionContext {
            source_invocation: Some(asked.invocation),
            invoker: Some(tilo_actions::ActionInvoker::admitted(&acting)),
            resource: Some(tilo_actions::ActionResource {
                id: "note:1".into(),
                kind: "note".into(),
                label: String::new(),
            }),
            what: Some(tilo_actions::Did::Verb(tilo_actions::VerbCall {
                action: tilo_actions::ActionKey {
                    app: "so.tilo.notes".into(),
                    kind: "note".into(),
                    action: "rename".into(),
                },
                args: std::collections::BTreeMap::new(),
            })),
            ..tilo_actions::ActionContext::default()
        };
        tilo_actions::stamp::Stamp {
            verb: "rename".into(),
            invoker: tilo_actions::stamp::Stamp::by(&acting.by),
            invocation: asked.invocation.to_string(),
            signed: tilo_actions::remote::SignedCall::of(asked).map(Box::new),
            args: vec![
                serde_json::json!("Shared plan"),
                serde_json::json!("Ada's private note"),
            ],
            context: Some(Box::new(context)),
            ..tilo_actions::stamp::Stamp::default()
        }
    }

    /// A call that writes a document its whole workspace reads and one only Ada reads: each
    /// change's history entry keeps the call without its argument, and of it the parts that
    /// document holds once written, so the shared document's entry holds the title and no byte
    /// of the private note, and each checks as the caller's call. A part changed, a proof
    /// changed, or the other document's parts under this one's call are refused.
    #[test]
    fn an_entry_keeps_the_arguments_parts_its_document_holds() {
        use automerge::transaction::Transactable as _;
        let (asked, cert) = parted();
        let none = RevocationList::new();
        let context = parted_stamp(&asked, &cert).action_context();
        assert!(
            context
                .signed
                .as_deref()
                .is_some_and(tilo_actions::remote::SignedCall::in_flight)
        );
        let written = |text: &str| {
            let mut doc = automerge::AutoCommit::new();
            doc.put(automerge::ROOT, "text", text).unwrap();
            let entry = context.entry_in(&doc).unwrap();
            (
                entry.clone(),
                tilo_actions::ActionContext::from_change_message(&entry).unwrap(),
            )
        };
        let (shared, read) = written("Shared plan");
        let (private, other) = written("Ada's private note");
        let holds = |entry: &str, text: &str| {
            let read = tilo_actions::ActionContext::from_change_message(entry).unwrap();
            serde_json::to_string(&read.parts).unwrap().contains(text)
        };
        assert!(holds(&shared, "Shared plan") && !holds(&shared, "private"));
        assert!(!shared.contains("private"), "{shared}");
        assert!(holds(&private, "Ada's private note") && !holds(&private, "Shared plan"));
        let parts = |entry: &tilo_actions::ActionContext| {
            let parts = entry.parts.clone().unwrap();
            parts
                .parts
                .into_iter()
                .map(|part| part.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(parts(&read), ["/title"]);
        assert_eq!(parts(&other), ["/note"]);
        let check = |entry: &tilo_actions::ActionContext| {
            verify_recorded(
                entry,
                (WORKSPACE, "so.tilo.notes", None),
                &none,
                (NOW, NOW),
                None,
            )
        };
        assert_eq!(check(&read), Ok(Some(cert.clone())));
        assert_eq!(check(&other), Ok(Some(cert)));

        let refused = Err(InvocationError::from(StatementMismatch::Arguments));
        let tampered = |edit: &dyn Fn(&mut tilo_actions::remote::argument_parts::KeptParts)| {
            let mut entry = read.clone();
            edit(entry.parts.as_mut().unwrap());
            let message = entry.entry_in(&automerge::AutoCommit::new()).unwrap();
            check(&tilo_actions::ActionContext::from_change_message(&message).unwrap())
        };
        assert_eq!(
            tampered(&|parts| parts.parts[0].value = serde_json::json!("Other plan")),
            refused
        );
        assert_eq!(
            tampered(&|parts| parts.proof[0] = hex::encode([1u8; 32])),
            refused
        );
        assert_eq!(
            tampered(&|parts| parts.parts.clone_from(&other.parts.clone().unwrap().parts)),
            refused
        );
    }

    /// A caller signs its argument's parts beside its request: the host takes the request as its
    /// signer signed it, and a change that keeps only the parts it holds checks as that caller's
    /// call, with nothing else of the argument in it. A carried signature that does not verify
    /// is refused at the host; parts changed, or another change's parts, at every holder.
    #[test]
    fn a_call_signed_over_its_arguments_parts_checks_from_a_change_keeping_some() {
        use tilo_actions::remote::argument_parts::Held;
        use tilo_actions::stamp::{CallUnresolved, KeptCalls, Stamp};
        let (asked, cert) = parted();
        let none = RevocationList::new();
        let now = (NOW, NOW);
        assert_eq!(
            verify_invocation(WORKSPACE, &asked, &none, NOW),
            Ok(cert.clone())
        );
        let call = tilo_actions::remote::SignedCall::of(&asked).unwrap();
        assert!(call.in_flight());
        assert_eq!(call.argument_signed(), Some(true));

        // A change that holds the title keeps it, and none of the note.
        let mut held = Held::nothing();
        held.add_text("Shared plan");
        let message = parted_stamp(&asked, &cert).for_change(&held).message();
        assert!(message.contains("Shared plan"), "{message}");
        assert!(!message.contains("private"), "{message}");
        let mut read = Stamp::of_message(&message).unwrap();
        assert_eq!(read.resolve(&KeptCalls::default()), Ok(()));
        let kept = read.parts.clone().unwrap();
        assert_eq!(kept.parts.len(), 1);
        assert_eq!(
            read.args,
            [serde_json::json!("Shared plan"), serde_json::Value::Null]
        );
        assert_eq!(
            verify_recorded(
                &read.action_context(),
                (WORKSPACE, "so.tilo.notes", None),
                &none,
                now,
                None
            ),
            Ok(Some(cert.clone()))
        );
        // A writer that says nothing of what its change holds keeps none of the argument, and
        // an entry keeps the call without it: both still check.
        let bare = parted_stamp(&asked, &cert).message();
        assert!(
            !bare.contains("Shared plan") && !bare.contains("private"),
            "{bare}"
        );
        let entry = parted_stamp(&asked, &cert)
            .action_context()
            .entry_in(&automerge::AutoCommit::new())
            .unwrap();
        let entry = tilo_actions::ActionContext::from_change_message(&entry).unwrap();
        assert!(
            entry
                .signed
                .as_deref()
                .is_some_and(|call| call.argument.is_none() && call.salt.is_none())
        );
        assert_eq!(
            verify_recorded(&entry, (WORKSPACE, "so.tilo.notes", None), &none, now, None),
            Ok(Some(cert.clone()))
        );

        // Parts changed, or the note's part with the title's proof, do not prove.
        let mut noted = Held::nothing();
        noted.add_text("Ada's private note");
        let other = Stamp::of_message(&parted_stamp(&asked, &cert).for_change(&noted).message())
            .unwrap()
            .parts
            .unwrap();
        let tampered = |edit: &dyn Fn(&mut tilo_actions::remote::argument_parts::KeptParts)| {
            let mut stamp = Stamp::of_message(&message).unwrap();
            edit(stamp.parts.as_mut().unwrap());
            Stamp::of_message(&stamp.message())
                .unwrap()
                .resolve(&KeptCalls::default())
        };
        let unproven = Err(CallUnresolved::Unproven);
        assert_eq!(
            tampered(&|parts| parts.parts[0].value = serde_json::json!("Other plan")),
            unproven
        );
        assert_eq!(
            tampered(&|parts| parts.proof[0] = hex::encode([1u8; 32])),
            unproven
        );
        assert_eq!(
            tampered(&|parts| parts.parts.clone_from(&other.parts)),
            unproven
        );
        assert_eq!(tampered(&|_| {}), Ok(()));

        // A carried signature another key made is refused at the host.
        let mut forged = asked;
        let over_parts = forged.context.as_mut().unwrap().signed.as_mut().unwrap();
        over_parts.signed = SignedInvocation::new(
            over_parts.signed.statement().clone(),
            collab_types::signer::sign_now(
                &SigningKey::from_bytes(&[8; 32]),
                over_parts.signed.statement().signing_message(),
            )
            .unwrap(),
            over_parts.signed.signer_cert().to_vec(),
        );
        assert_eq!(
            verify_invocation(WORKSPACE, &forged, &none, NOW),
            Err(InvocationError::Signature)
        );
    }

    /// A call at an address the app publishes names the app: the app itself (`tl:<app>`) or a
    /// resource it publishes in it (`tl:<app>:<id>`). Another app's address, one whose id merely
    /// starts with the app's, and an empty id do not.
    #[test]
    fn an_apps_published_address_names_the_app() {
        for address in ["tl:so.tilo.chat", "tl:so.tilo.chat:root-lmdoxbnn"] {
            assert!(
                names_app(address, "so.tilo.chat"),
                "{address} names so.tilo.chat"
            );
        }
        for address in [
            "tl:so.tilo.chatter",
            "tl:so.tilo.chatter:root-lmdoxbnn",
            "tl:so.tilo.other:root-lmdoxbnn",
            "tl:so.tilo.chat:",
            "so.tilo.chat",
        ] {
            assert!(
                !names_app(address, "so.tilo.chat"),
                "{address} names another app, no app, or no resource of it"
            );
        }
    }
}
