//! Enrolling this device's boot key for disk unlock
//! ([`SET_UP_UNLOCK`](tilo_device_identity::login::SET_UP_UNLOCK)).
//!
//! `tilo-auth sibling enrol` hands the daemon the boot key's request and the sibling half. The
//! person's root certifies the boot key through the device's one dispatch, as the person's
//! `certifyKey` ([`CERTIFY_KEY`]): where this device keeps their root it runs here, and otherwise
//! it waits as its asked record for a device of theirs that keeps it, where the person sees which
//! computer asks and for which key, and answers. Their yes answers the certificate and their
//! secret-sync public key; the daemon seals the half to that key here, so the half never leaves
//! this device in the clear, and publishes the enrolment in this device's own entry of their
//! devices, which every device of theirs carries and answers a boot from.
//!
//! Their no ends the enrolment declined, the disk as locked as it was ([`UNLOCK_DECLINED`]). A
//! device without the root whose certificate no device of theirs that keeps it takes up in time
//! is told so, and nothing waits on ([`NO_ROOT_DEVICE`]): nobody could answer.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tilo_actions::remote::asked::{AskedBy, AskedFacts, DECLINED, Fact, Named};
use tilo_actions::remote::{
    Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_device_identity::login::{
    CERTIFY_KEY, NO_ROOT_DEVICE, PROVIDER, RESOURCE, UNLOCK_DECLINED,
};
use tilo_invocations::Invocations;
use tilo_unlock_protocol::published::{AutoApproval, UnlockEnrolment, UnlockFabricState};
use tilo_unlock_protocol::{
    APPROVAL_TIMEOUT_NS, EnrolRequest, EnrolResponse, HALF_LEN, Half, SiblingContact,
    seal_sibling_half,
};
use tilo_user_identity::{DeviceCert, verify_device_cert};
use tilo_workspace_service::workspaces::person_workspace::devices;

use super::asked::DeviceAsked;
use super::key_use::Refusal;
use super::ticket::Tickets;
use super::workspaces::ServiceWorkspaces;

/// How long a device of the person's that keeps their root has to take up the certificate
/// before the enrolment says none can be reached.
///
/// Over a relay while a newly enrolled machine is still catching up on the person's workspace,
/// the `asked` write and the root device's `seen` acknowledgement can take well past 30s.
#[cfg(not(test))]
const REACHED_WITHIN: Duration = Duration::from_secs(300);
#[cfg(test)]
const REACHED_WITHIN: Duration = Duration::from_secs(30);

/// How long one host is given to connect and keep this machine's recovery key before trying
/// the next candidate or failing with an actionable error.
const KEEP_RECOVERY_KEY_ATTEMPT: Duration = Duration::from_secs(60);

/// The fact a device publishes about disk unlock under, in its own entry of the person's devices.
pub(crate) const UNLOCK_FACT: &str = "unlock";

/// What sets up a boot's unlock here: the device's certificate, its dispatch of its person's device
/// actions, and the workspaces it publishes the enrolment in. Installed once the person's services
/// run.
pub(crate) struct BootUnlock {
    pub(crate) device: DeviceCert,
    /// The login this device entered its person's host with, when it joined one: where it hands
    /// its disk recovery key.
    pub(crate) login: Option<tilo_device_identity::login::Device>,
    pub(crate) tickets: Arc<Tickets>,
    pub(crate) invocations: Arc<Invocations>,
    pub(crate) asked: Arc<DeviceAsked>,
    pub(crate) workspaces: Arc<ServiceWorkspaces>,
}

impl BootUnlock {
    /// Hand this machine's disk recovery key (`key` in `args`) to its person's devices: the host
    /// this device's login entered (or another key-holding host of the person's workspace) keeps
    /// it in the vault of their Servers workspace. Asked as this device from the endpoint the
    /// daemon runs under its key, since only the daemon dials as the device: a program of its own
    /// would dial from an endpoint the host does not take for this device's.
    ///
    /// # Errors
    /// No key was given, this device joined no host, no candidate host was reached within the
    /// per-host timeout, or every candidate refused.
    pub(crate) async fn keep_recovery_key(&self, args: &Value) -> Result<Value, Refusal> {
        self.keep_recovery_key_within(args, KEEP_RECOVERY_KEY_ATTEMPT)
            .await
    }

    /// [`Self::keep_recovery_key`] with a caller-supplied per-host attempt timeout.
    async fn keep_recovery_key_within(
        &self,
        args: &Value,
        attempt_timeout: Duration,
    ) -> Result<Value, Refusal> {
        let key = args
            .get("key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| malformed("the recovery key is needed"))?;
        let arguments = serde_json::Map::from_iter([("key".to_owned(), key.into())]);
        let action = tilo_action_services::machines::KEEP_RECOVERY_KEY;
        let mut failures = Vec::new();
        if let Some(session) = self.workspaces.session() {
            match tokio::time::timeout(
                attempt_timeout,
                session.host_action(action, arguments.clone()),
            )
            .await
            {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(refused)) => {
                    tracing::warn!(
                        why = %refused,
                        "recovery key was not kept over active host session; trying candidate hosts"
                    );
                    failures.push(format!("active session: {refused}"));
                }
                Err(_) => {
                    tracing::warn!(
                        within_s = attempt_timeout.as_secs(),
                        "active host session timed out keeping recovery key; trying candidate hosts"
                    );
                    failures.push(format!(
                        "active session: timed out after {} s",
                        attempt_timeout.as_secs()
                    ));
                }
            }
        }
        let mut candidates = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        if let Some(login) = &self.login {
            seen.insert(login.server_cert.device_public_key);
            candidates.push(login.clone());
        }
        for candidate in super::home::keeping_devices(&self.workspaces, &self.device).await {
            if seen.insert(candidate.server_cert.device_public_key) {
                candidates.push(candidate);
            }
        }
        if candidates.is_empty() && failures.is_empty() {
            return Err(failed(
                "this computer joined no host of its person's to keep its recovery key",
            ));
        }
        for candidate in &candidates {
            match self
                .keep_recovery_key_on_candidate(candidate, action, &arguments, attempt_timeout)
                .await
            {
                Ok(value) => return Ok(value),
                Err(failure) => failures.push(failure),
            }
        }
        Err(failed(format!(
            "could not keep recovery key on any host ({})",
            failures.join("; ")
        )))
    }

    async fn keep_recovery_key_on_candidate(
        &self,
        candidate: &tilo_device_identity::login::Device,
        action: &str,
        arguments: &serde_json::Map<String, Value>,
        attempt_timeout: Duration,
    ) -> Result<Value, String> {
        let host = describe_host(candidate);
        let deadline = tokio::time::sleep(attempt_timeout).deadline();
        let session = match tokio::time::timeout_at(
            deadline,
            tilo_api::daemon::enter::connect_signed(
                self.workspaces.signer(),
                candidate,
                Some(self.workspaces.lent()),
            ),
        )
        .await
        {
            Ok(Ok(session)) => session,
            Ok(Err(error)) => {
                let why = format!("{error:#}");
                tracing::warn!(
                    host = %host,
                    why = %why,
                    "could not reach host to keep recovery key"
                );
                return Err(format!("{host}: {why}"));
            }
            Err(_) => {
                tracing::warn!(
                    host = %host,
                    within_s = attempt_timeout.as_secs(),
                    "timed out reaching host to keep recovery key"
                );
                return Err(format!(
                    "{host}: timed out after {} s",
                    attempt_timeout.as_secs()
                ));
            }
        };
        let kept =
            tokio::time::timeout_at(deadline, session.host_action(action, arguments.clone())).await;
        session.close();
        match kept {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(refused)) => {
                let why = refused.to_string();
                tracing::warn!(
                    host = %host,
                    why = %why,
                    "host refused to keep recovery key"
                );
                Err(format!("{host}: {why}"))
            }
            Err(_) => {
                tracing::warn!(
                    host = %host,
                    within_s = attempt_timeout.as_secs(),
                    "host timed out keeping recovery key"
                );
                Err(format!(
                    "{host}: timed out after {} s",
                    attempt_timeout.as_secs()
                ))
            }
        }
    }

    /// Enrol the boot `args` names: answers `enrolled`, the enrolment response
    /// as postcard in hex.
    ///
    /// # Errors
    /// The arguments do not read, the person declined, none of their devices that keeps the root
    /// could be reached, or the certificate or the publishing failed.
    pub(crate) async fn enrol(&self, args: &Value) -> Result<Value, Refusal> {
        let request: EnrolRequest = hex_field(args, "request")
            .and_then(|bytes| postcard::from_bytes(&bytes).ok())
            .ok_or_else(|| malformed("the request is no enrolment request"))?;
        request
            .verify()
            .map_err(|error| malformed(format!("the enrolment request: {error}")))?;
        let half = hex_field(args, "half")
            .and_then(|bytes| <[u8; HALF_LEN]>::try_from(bytes.as_slice()).ok())
            .map(Half::from_bytes)
            .ok_or_else(|| malformed("the sibling half is 32 bytes in hex"))?;
        let cert = self.device.clone();
        let (person, this) = (cert.user_public_key, cert.device_public_key);
        let record = devices::of(self.workspaces.copies(), &person).await;
        let computer = record
            .listed(&person)
            .into_iter()
            .find(|listed| listed.cert.device_public_key == this)
            .map_or_else(
                || cert.device_label.clone(),
                |listed| listed.device.called(&listed.cert),
            );
        let approval = request.unattended_chain.map(|chain| {
            AutoApproval::unsigned(person, this, vec![chain], tilo_clock::unix_now_ns())
        });
        let mut certify = serde_json::Map::new();
        certify.insert(
            "key".to_owned(),
            json!(hex::encode(request.boot_public_key)),
        );
        certify.insert("for".to_owned(), json!("boot"));
        certify.insert(
            "request".to_owned(),
            json!(hex::encode(
                postcard::to_allocvec(&request).map_err(|error| failed(error.to_string()))?
            )),
        );
        certify.insert("device".to_owned(), json!(hex::encode(this)));
        certify.insert("computer".to_owned(), json!(computer));
        if let Some(digest) = approval.as_ref().map(AutoApproval::digest) {
            let digest = digest.ok_or_else(|| failed("the unlock policy could not be encoded"))?;
            certify.insert(
                "approval_digest".to_owned(),
                Value::String(hex::encode(digest)),
            );
        }
        let certify = Value::Object(certify);
        let answer = self.certify(&cert, certify).await?;
        let enrolled = certified_unlock(&answer, &request, &half, this, approval)?;
        self.publish(&cert, &enrolled).await?;
        let response = EnrolResponse {
            cert: enrolled.enrolment.cert.clone(),
            siblings: enrolled.siblings,
        };
        tracing::info!(device = %hex::encode(this), "device unlock: enrolled");
        Ok(json!({
            "enrolled": hex::encode(postcard::to_allocvec(&response).map_err(|error| failed(error.to_string()))?),
        }))
    }

    /// The person's `certifyKey` with `args`, through this device's one dispatch as the person on
    /// this device: run here under their root, or asked of a device of theirs that keeps it.
    /// Followed until it ends, at most as long as a person is given to answer.
    async fn certify(&self, cert: &DeviceCert, args: Value) -> Result<Value, Refusal> {
        let Value::Object(arguments) = args else {
            return Err(failed("the certificate's request is no object"));
        };
        let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key);
        let invocation = InvocationId::new();
        let request = InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation,
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(RESOURCE, CERTIFY_KEY),
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let workspace = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
        // The device's own code asks it, in process, for the person its certificate names.
        let receipt = super::services::device_action(
            (&self.invocations, Some(&self.asked)),
            &self.tickets,
            (&caller, true),
            &caller,
            request,
            &workspace,
        )
        .await
        .ok_or_else(|| failed("the person's certificate was not answered"))?
        .map_err(|error| failed(error.to_string()))?;
        let ended = match receipt.status {
            ReceiptStatus::Completed { output } => return Ok(output.value.unwrap_or(Value::Null)),
            ReceiptStatus::Failed { error } => return Err(failed(error.message)),
            ReceiptStatus::Rejected { error } => return Err(failed(error.to_string())),
            ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
                invocation,
                message,
            },
            ReceiptStatus::Accepted => {
                self.reached_root(&caller, &workspace, invocation).await?;
                self.followed(&caller, invocation).await?
            }
        };
        match ended {
            InvocationUpdate::Succeeded { output, .. } => Ok(output.value.unwrap_or(Value::Null)),
            InvocationUpdate::Cancelled { message, .. } if message.as_deref() == Some(DECLINED) => {
                Err(Refusal {
                    code: UNLOCK_DECLINED,
                    message: crate::i18n::t("boot-unlock-declined"),
                })
            }
            InvocationUpdate::Cancelled { message, .. } => {
                Err(failed(message.unwrap_or_else(|| {
                    "the certificate was stopped".to_owned()
                })))
            }
            InvocationUpdate::Failed { error, .. } => Err(failed(error.message)),
            other => Err(failed(format!("the certificate ended as {other:?}"))),
        }
    }

    /// Whether a device of the person's that keeps their root took up the call `invocation`,
    /// kept in `workspace`'s record for it, within [`REACHED_WITHIN`]: where none did, nobody
    /// can answer it, so it ends now and nothing waits for the person. A call this device already
    /// read the end of was taken up: the record no longer says so, since this device forgets it
    /// as it shows how the call ended, which it does as soon as the end reaches its copy, also
    /// when the mark that the root took it in reaches it with that end.
    pub(super) async fn reached_root(
        &self,
        caller: &Caller,
        workspace: &str,
        invocation: InvocationId,
    ) -> Result<(), Refusal> {
        let reached =
            self.workspaces
                .copies()
                .reached_at_root(workspace, invocation, REACHED_WITHIN);
        let reached = tokio::select! {
            reached = reached => reached,
            () = self.ended_here(caller, invocation) => true,
        };
        if reached {
            return Ok(());
        }
        if let Some(Err(error)) =
            tilo_actions::remote::ActionProvider::cancel(self.asked.as_ref(), caller, &invocation)
                .await
        {
            tracing::warn!(%error, "device unlock: the certificate nobody took up still waits");
        }
        Err(Refusal {
            code: NO_ROOT_DEVICE,
            message: crate::i18n::t("boot-unlock-no-root-device"),
        })
    }

    /// Once the call `invocation` ended as this device follows it; never, while it does not
    /// follow it.
    async fn ended_here(&self, caller: &Caller, invocation: InvocationId) {
        loop {
            if self
                .invocations
                .observe(caller, &invocation)
                .is_some_and(|state| state.update.is_terminal())
            {
                return;
            }
            let Some(change) = self.invocations.next_change(caller, &invocation) else {
                return std::future::pending().await;
            };
            change.await;
        }
    }

    /// How the call `invocation` ended, followed where the device records it.
    async fn followed(
        &self,
        caller: &Caller,
        invocation: InvocationId,
    ) -> Result<InvocationUpdate, Refusal> {
        let bound =
            Duration::from_nanos(APPROVAL_TIMEOUT_NS).saturating_add(Duration::from_secs(60));
        let deadline = tokio::time::Instant::now()
            .checked_add(bound)
            .ok_or_else(|| failed("the wait for the certificate's answer is out of range"))?;
        loop {
            // The record is here as soon as this device asked; whether its provider has said
            // yet how it stands is no end of it, and a call that just reached the person has
            // said nothing at all.
            if self.invocations.get(caller, &invocation).is_none() {
                return Err(failed(
                    "the person's certificate is no longer followed here",
                ));
            }
            if let Some(state) = self.invocations.observe(caller, &invocation)
                && state.update.is_terminal()
            {
                return Ok(state.update);
            }
            let Some(change) = self.invocations.next_change(caller, &invocation) else {
                return Err(failed(
                    "the person's certificate is no longer followed here",
                ));
            };
            if tokio::time::timeout_at(deadline, change).await.is_err() {
                // Nobody answered in the time a person has: nothing waits for them any more.
                let _ = tilo_actions::remote::ActionProvider::cancel(
                    self.asked.as_ref(),
                    caller,
                    &invocation,
                )
                .await;
                return Err(Refusal {
                    code: UNLOCK_DECLINED,
                    message: crate::i18n::t("boot-unlock-unanswered"),
                });
            }
        }
    }

    /// Publish `enrolled` in this device's own entry of the person's devices, keeping what else
    /// it published about disk unlock there.
    async fn publish(&self, cert: &DeviceCert, enrolled: &Enrolled) -> Result<(), Refusal> {
        let person = cert.user_public_key;
        let key = hex::encode(cert.device_public_key);
        let record = devices::of(self.workspaces.copies(), &person).await;
        let mut state = record
            .devices
            .get(&tilo_resource::Id::from_raw(key))
            .and_then(|device| device.facts.get(UNLOCK_FACT))
            .and_then(|value| hex::decode(value).ok())
            .and_then(|bytes| postcard::from_bytes::<UnlockFabricState>(&bytes).ok())
            .unwrap_or_default();
        let enrolment = enrolled.enrolment.clone();
        state
            .enrolments
            .retain(|current| current.slot != enrolment.slot);
        state.enrolments.push(enrolment);
        if let Some(approval) = &enrolled.approval {
            state
                .auto_approvals
                .retain(|current| current.device_public_key != approval.device_public_key);
            state.auto_approvals.push(approval.clone());
        }
        // The answers to boots are the record's own, never part of the fact.
        state.decisions.clear();
        state
            .validate(&cert.device_public_key)
            .map_err(|error| failed(format!("the enrolment: {error}")))?;
        let value =
            hex::encode(postcard::to_allocvec(&state).map_err(|error| failed(error.to_string()))?);
        devices::keep_own_fact(self.workspaces.copies(), cert, UNLOCK_FACT, &value)
            .await
            .map_err(|error| failed(format!("the enrolment is not kept: {error}")))
    }
}

/// What the person is asked for a boot key's certificate `request` asks for: whether the
/// computer that asks may unlock its disk with their devices, which computer it is, the key as a
/// short fingerprint, and that it then starts unasked where it asked for that. `None` for any
/// other call.
pub(crate) fn asked_facts(request: &InvokeRequest) -> Option<AskedFacts> {
    if request.target.address.action != CERTIFY_KEY {
        return None;
    }
    let InvokeArgument::Json(args) = &request.argument else {
        return None;
    };
    if args.get("for").and_then(Value::as_str) != Some("boot") {
        return None;
    }
    let computer = args.get("computer").and_then(Value::as_str)?.to_owned();
    let device = args.get("device").and_then(Value::as_str)?.to_owned();
    let key = args.get("key").and_then(Value::as_str)?;
    let fingerprint = key
        .as_bytes()
        .chunks(4)
        .take(4)
        .filter_map(|chunk| std::str::from_utf8(chunk).ok())
        .collect::<Vec<_>>()
        .join(" ");
    let unattended = args.contains_key("approval_digest");
    let line = |value: String| Fact::new(String::new(), value);
    let mut facts = vec![
        line(crate::i18n::t("boot-unlock-detail")),
        Fact::new(crate::i18n::t("boot-unlock-computer"), computer.clone()),
        Fact::new(crate::i18n::t("boot-unlock-key"), fingerprint),
    ];
    if unattended {
        facts.push(line(crate::i18n::t("boot-unlock-unattended")));
    }
    Some(AskedFacts {
        by: AskedBy::Device(Named {
            id: device,
            name: computer.clone(),
        }),
        words: crate::i18n::t_args(
            "boot-unlock-asked",
            &[("computer", computer.as_str().into())],
        ),
        facts,
        destructive: unattended,
        ..AskedFacts::default()
    })
}

/// A boot key certified, its half sealed, and what is published of it.
struct Enrolled {
    enrolment: UnlockEnrolment,
    approval: Option<AutoApproval>,
    siblings: Vec<SiblingContact>,
}

/// What the root's `answer` certifies for `request`: the certificate, the half sealed to the
/// secret-sync key it names, the person's devices that carry it, and the signed acceptance of the
/// boot chain where one was asked for.
fn certified_unlock(
    answer: &Value,
    request: &EnrolRequest,
    half: &Half,
    this: [u8; 32],
    approval: Option<AutoApproval>,
) -> Result<Enrolled, Refusal> {
    let cert: DeviceCert = hex_field(answer, "cert")
        .and_then(|bytes| tilo_user_identity::canonical::from_canonical_bytes(&bytes).ok())
        .ok_or_else(|| failed("the person's root gave no certificate for the boot key"))?;
    verify_device_cert(&cert)
        .map_err(|error| failed(format!("the boot key's certificate: {error}")))?;
    if cert.device_public_key != request.boot_public_key {
        return Err(failed("the certificate names another key than the boot's"));
    }
    let secret_sync = hex_field(answer, "secret_sync")
        .and_then(|bytes| tilo_seal::PublicKey::from_slice(&bytes).ok())
        .ok_or_else(|| failed("the person's root named no key to seal the half to"))?;
    let sealed_half = seal_sibling_half(&secret_sync, &cert, half)
        .map_err(|error| failed(format!("the half could not be sealed: {error}")))?;
    let approval = match approval {
        Some(mut approval) => {
            approval.signature = hex_field(answer, "approval_signature")
                .ok_or_else(|| failed("the unlock policy was not signed"))?;
            approval
                .validate()
                .map_err(|error| failed(format!("the unlock policy: {error}")))?;
            Some(approval)
        }
        None => None,
    };
    let siblings = answer
        .get("siblings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|sibling| {
            Some(SiblingContact {
                device_public_key: hex::decode(sibling.get("device")?.as_str()?)
                    .ok()?
                    .try_into()
                    .ok()?,
                label: sibling
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                // Where its daemon said it answers (an iroh endpoint address, as JSON): the boot
                // dials it there and falls back to finding it by key when it is empty.
                endpoint: sibling
                    .get("endpoint")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    Ok(Enrolled {
        enrolment: UnlockEnrolment {
            cert,
            device_public_key: this,
            sealed_half,
            slot: request.slot,
            attestation_key: request.attestation_key.clone(),
            kept_by: this,
        },
        approval,
        siblings,
    })
}

/// The bytes of the hex field `name` of `value`.
fn hex_field(value: &Value, name: &str) -> Option<Vec<u8>> {
    value
        .get(name)
        .and_then(Value::as_str)
        .and_then(|text| hex::decode(text).ok())
}

/// Short identifier for a candidate host (short device key hex, plus relay URL if configured).
fn describe_host(device: &tilo_device_identity::login::Device) -> String {
    let short_id = hex::encode(&device.server_cert.device_public_key[..4]);
    match device
        .server_address
        .as_ref()
        .and_then(|addr| addr.relay_url.as_deref())
        .filter(|url| !url.is_empty())
    {
        Some(relay) => format!("{short_id} (relay {relay})"),
        None => short_id,
    }
}

fn malformed(message: impl Into<String>) -> Refusal {
    Refusal {
        code: tilo_device_identity::login::MALFORMED_ASK,
        message: message.into(),
    }
}

fn failed(message: impl Into<String>) -> Refusal {
    Refusal {
        code: "device-action",
        message: message.into(),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a fixture that cannot start is the test's failure"
)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tilo_device_identity::login::{Device, ServerAddress};
    use tilo_user_identity::{DeviceCapabilities, sign_device_cert};

    /// When every candidate host fails to keep the recovery key, the refusal names the attempted
    /// host short ID, relay URL, and underlying failure reason, and never leaks the recovery key.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn keep_recovery_key_refusal_names_attempted_host_and_never_leaks_key() {
        let (workspaces, dir, key, cert, _daemon) = ServiceWorkspaces::test_of_person().await;
        let away_key = SigningKey::from_bytes(&[9; 32]);
        let away_pubkey = away_key.verifying_key().to_bytes();
        let away_short = hex::encode(&away_pubkey[..4]);
        let root = (super::super::ticket_tests::root_in(dir.path().to_path_buf()))()
            .expect("the person's root is kept")
            .expect("the person's root is there");
        let mut away_cert = DeviceCert {
            user_public_key: cert.user_public_key,
            device_public_key: away_pubkey,
            device_label: "away-cloud".to_owned(),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut away_cert, &root).expect("root signs test server cert");
        let relay_url = "https://live-eu1.tilo.sh/";
        let away_id = iroh::PublicKey::from_bytes(&away_pubkey).expect("valid iroh public key");
        let login = Device {
            site: "https://tilo.sh/".to_owned(),
            host_origin: "https://tilo.sh".to_owned(),
            workspace: tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key),
            workspace_name: None,
            agent: "Your agent".to_owned(),
            cert: cert.clone(),
            server_cert: away_cert,
            server_address: Some(ServerAddress {
                relay_url: Some(relay_url.to_owned()),
                endpoint_addr: iroh::EndpointAddr::new(away_id),
                web: None,
            }),
        };
        let tickets = Arc::new(Tickets::new(
            (key, cert.clone()),
            workspaces.endpoint(),
            None,
            super::super::ticket_tests::no_root(),
            None,
            Some(Arc::clone(&workspaces)),
            tilo_device_identity::login::Place::at(
                dir.path().join("place"),
                tilo_device_identity::IdentityPaths::under(dir.path().join("keys")),
            ),
            workspaces.copies().action_service(),
        ));
        let store = tilo_remote_actions::asked::AskedStore::opened(None, None, Vec::new())
            .expect("asked store opens");
        let invocations: Arc<Invocations> = Arc::default();
        let asked = DeviceAsked::new(
            store,
            Arc::clone(&invocations),
            Box::new(|_| Err("nothing waits here".to_owned())),
        );
        let boot_unlock = BootUnlock {
            device: cert,
            login: Some(login),
            tickets,
            invocations,
            asked,
            workspaces,
        };
        let secret_recovery_key = "SUPER-SECRET-RECOVERY-KEY-9999-DO-NOT-LEAK";
        let refusal = boot_unlock
            .keep_recovery_key_within(
                &json!({ "key": secret_recovery_key }),
                Duration::from_millis(250),
            )
            .await
            .expect_err("unreachable host must return a refusal");
        assert!(
            refusal.message.contains(&away_short),
            "refusal should name attempted host short id {away_short}: {}",
            refusal.message
        );
        assert!(
            refusal.message.contains(relay_url),
            "refusal should include relay URL {relay_url}: {}",
            refusal.message
        );
        assert!(
            !refusal.message.contains(secret_recovery_key),
            "refusal must never leak the recovery key: {}",
            refusal.message
        );
    }
}
