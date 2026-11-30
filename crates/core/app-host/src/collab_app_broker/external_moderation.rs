//! Specific external moderation completion under retained action ownership.
use super::{AppBrokerState, Arc, JoinedChannel, OriginalInvocation};
use registry_types::ModerationCase;
use runtime_collab::external_moderation::{MAX_WIRE_BYTES, Request, validate_receipt};
use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::sync::Weak;
use std::time::Duration;

// Tests may add a CA for an exact ephemeral loopback destination. No URL,
// signature, identity, ownership or server verification is replaced.
#[cfg(test)]
pub(super) static TEST_ROOTS: std::sync::Mutex<Vec<(String, Vec<u8>)>> =
    std::sync::Mutex::new(Vec::new());

type Reply = Result<ModerationCase, String>;
/// The most a committed report may take, whole.
const MAX_REPORT_BYTES: usize = 32 << 20;
pub(super) enum Entry {
    Running,
    Complete(Reply),
}
#[derive(Default)]
pub(super) struct Registry(HashMap<u64, Entry>);

struct Context {
    original: Arc<OriginalInvocation>,
    state: Weak<AppBrokerState>,
    request: Request,
    document: super::NativeDocumentReadContext,
    /// The broker's runtime, which the committed report's read is awaited on: the checks run on
    /// the moderation's own thread, never on the broker's.
    runtime: tokio::runtime::Handle,
}
impl Context {
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the upgraded broker state is read until the last frontier check, which ends the function"
    )]
    fn recheck(&self) -> Result<(), String> {
        let state = self
            .state
            .upgrade()
            .ok_or("external moderation broker retired")?;
        self.original.check_execution_frontier(&state)?;
        self.original.check_resource_publication(&state)?;
        let (_, published) = state
            .published_action(
                self.original.route(),
                &self.original.request().address.resource,
                &self.original.request().address.action,
            )
            .ok_or("external moderation publication retired")?;
        if published.kind != self.original.operation_kind()
            || published.contract != *self.original.contract()
        {
            return Err("external moderation current action contract mismatch".into());
        }
        self.original.check_lifecycle()?;
        let now = tilo_clock::unix_now();
        if now < self.request.operation.issued_at_unix
            || now >= self.request.operation.expires_at_unix
        {
            return Err("external moderation operation expired or not yet valid".into());
        }
        let registries = state
            .membership
            .as_ref()
            .and_then(|membership| membership.package_registries(&self.original.route().cluster_id))
            .and_then(|rows| app_cli::config::registries_from_rows(&rows))
            .unwrap_or_default();
        trusted_destination(&registries, &self.request.operation.destination)?;
        self.check_committed_evidence(&state)?;
        self.original.check_execution_frontier(&state)
    }

    fn check_committed_evidence(&self, state: &AppBrokerState) -> Result<(), String> {
        use crate::services::ResourceRequestContext;
        use collab_types::store::wire::{Command, RecordPage, RecordPages};
        use tilo_actions::remote::Caller;

        self.document.revalidate()?;
        let service = state
            .services
            .resources
            .as_ref()
            .ok_or("external moderation record owner unavailable")?;
        let itself = state
            .services
            .device_itself
            .as_ref()
            .ok_or("external moderation record owner unavailable")?;
        let route = self.document.route();
        let certificate = self.document.certificate();
        let caller =
            Caller::authenticated(certificate.user_public_key, certificate.device_public_key)
                .in_workspace(route.cluster_id.clone())
                .through_app(route.app_id.clone());
        let mut context = ResourceRequestContext::for_the_device_itself(
            itself,
            route.app_id.clone(),
            route.cluster_id.clone(),
            caller,
        )
        .of_app_process()
        .on_record(route.document_id.clone());
        if let Some(kind) = self.document.resource_type() {
            context = context.of_kind(Some(kind.to_owned()));
        }
        let mut pages = RecordPages::default();
        let mut from = 0;
        let bytes = loop {
            let command = Command::RecordChanges {
                record: None,
                after: Vec::new(),
                from,
            };
            // The device checks what the app's record contains before it acts on the app's
            // request: its own read, not one the app asked for, and nothing of it reaches the app.
            let decided =
                crate::services::Decided::by_the_device_itself(itself, context.clone(), command);
            let reply = self
                .runtime
                .block_on(service.command(decided))
                .map_err(|error| {
                    format!("external moderation committed report unavailable: {error}")
                })?;
            match pages.join(reply) {
                Ok(RecordPage::From(next)) => from = next,
                Ok(RecordPage::Done { changes, .. }) => break changes,
                Ok(RecordPage::Pending | RecordPage::Absent) => {
                    return Err("external moderation committed report unavailable".into());
                }
                Err(reply) => {
                    return Err(format!(
                        "external moderation committed report answered {reply:?}"
                    ));
                }
            }
        };
        if bytes.len() > MAX_REPORT_BYTES {
            return Err("external moderation committed report exceeds limit".into());
        }
        let document = automerge::Automerge::load(&bytes)
            .map_err(|_| "external moderation committed report is invalid")?;
        let argument = self
            .original
            .request()
            .argument
            .as_deref()
            .ok_or("external moderation original report arguments unavailable")?;
        let argument: serde_json::Value = serde_json::from_str(
            argument
                .strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)
                .unwrap_or(argument),
        )
        .map_err(|_| "external moderation invalid original report arguments")?;
        let app = argument
            .get("app")
            .and_then(serde_json::Value::as_str)
            .ok_or("external moderation original report app unavailable")?;
        validate_committed_report(&document, app, &self.request.operation)?;
        self.document.revalidate()
    }

    fn run(&self) -> Reply {
        self.recheck()?;
        // Parse, but never normalize the approved destination used in the signature.
        let url = destination_url(&self.request.operation.destination.base_url)?;
        let client = tilo_net::http::blocking_client();
        #[cfg(test)]
        let client = {
            let root = TEST_ROOTS
                .lock()
                .map_err(|_| "test CA registry poisoned")?
                .iter()
                .find(|(base, _)| base == &self.request.operation.destination.base_url)
                .map(|(_, root)| root.clone());
            match root {
                Some(root) => client.add_root_certificate(
                    reqwest::Certificate::from_der(&root).map_err(|error| error.to_string())?,
                ),
                None => client,
            }
        };
        let client = client
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        // The identity is loaded afresh for every operation. Revocation, identity
        // selection and device removal invalidate ownership; no signing key is cached.
        let workspace = &self.original.route().cluster_id;
        let certificate = tilo_identity::trusted_device::certificate(workspace)
            .map_err(|error| error.to_string())?;
        if certificate.user_public_key != self.original.certificate()?.user_public_key {
            return Err("external moderation cannot use another person's signing identity".into());
        }
        // The device signs: the key this daemon took, or the daemon asked by a program beside it.
        let device = tilo_identity::trusted_device::device_signer(
            &tilo_identity::provisioning::collaboration_identity_paths(),
        )
        .map_err(|error| error.to_string())?;
        if collab_types::signer::DeviceSigner::device_public_key(device.as_ref())
            != certificate.device_public_key
        {
            return Err("external moderation's device is not the one its certificate names".into());
        }
        self.recheck()?;
        let signed = registry_types::sign_external_moderation_as(
            &self.request.operation,
            certificate.device_public_key,
            |message| {
                collab_types::signer::sign_now(device.as_ref(), message.to_vec()).map_err(|error| {
                    registry_types::moderation::ModerationWireError::Unsigned(error.0)
                })
            },
        )
        .map_err(|error| error.to_string())?;
        drop(device);
        self.recheck()?;
        // Re-read enrollment immediately before disclosure as well as signing.
        let current = tilo_identity::trusted_device::certificate(workspace)
            .map_err(|error| error.to_string())?;
        if certificate != current {
            return Err("external moderation signing identity changed".into());
        }
        let response = client
            .post(url)
            .json(&signed)
            .send()
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if response
            .content_length()
            .is_some_and(|length| length > MAX_WIRE_BYTES as u64)
        {
            return Err("external moderation response exceeds limit".into());
        }
        let mut bytes = Vec::new();
        response
            .take((MAX_WIRE_BYTES as u64).saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > MAX_WIRE_BYTES {
            return Err("external moderation response exceeds limit".into());
        }
        if !status.is_success() {
            return Err(format!("registry refused moderation request ({status})"));
        }
        let case: ModerationCase =
            serde_json::from_slice(&bytes).map_err(|_| "invalid external moderation receipt")?;
        validate_receipt(&self.request, &case)?;
        self.recheck()?;
        Ok(case)
    }
}

fn validate_committed_report(
    document: &automerge::Automerge,
    app: &str,
    operation: &registry_types::ExternalModerationOperation,
) -> Result<(), String> {
    use automerge::{ObjType, ReadDoc as _, Value};
    use registry_types::ModerationMutation;
    let object = |parent: &automerge::ObjId, key: &str| {
        let values = document.get_all(parent, key).map_err(|e| e.to_string())?;
        match values.as_slice() {
            [(Value::Object(ObjType::Map), object)] => Ok(object.clone()),
            _ => Err("external moderation committed report absent or ambiguous".to_string()),
        }
    };
    let reports = object(&automerge::ROOT, "reports")?;
    let report = object(&reports, app)?;
    let text = |key: &str| -> Result<Option<String>, String> {
        let values = document.get_all(&report, key).map_err(|e| e.to_string())?;
        match values.as_slice() {
            [] => Ok(None),
            [(Value::Scalar(value), _)] if value.is_null() => Ok(None),
            [(Value::Scalar(value), _)] => value
                .as_str()
                .map(|s| Some(s.to_owned()))
                .ok_or_else(|| "external moderation invalid committed report text".into()),
            [(Value::Object(ObjType::Text), object)] => {
                document.text(object).map(Some).map_err(|e| e.to_string())
            }
            _ => Err("external moderation ambiguous committed report text".into()),
        }
    };
    let note = text("note")?.unwrap_or_default();
    let status = text("status")?.unwrap_or_default();
    let case = text("case")?;
    let digest = registry_types::report_evidence_digest(app, &status, &note, case.as_deref())
        .map_err(|error| error.to_string())?;
    let matches = match &operation.mutation {
        ModerationMutation::FileReport {
            package_id,
            category,
            summary,
            evidence_digest_hex,
        } => {
            package_id == app
                && category == "policy"
                && summary == note.trim()
                && status == "Not submitted"
                && case.is_none()
                && evidence_digest_hex == &digest
        }
        ModerationMutation::PublisherAppeal {
            case_id,
            reason,
            evidence_digest_hex,
        } => {
            case.as_deref() == Some(case_id.as_str())
                && reason == &note
                // Appeals may omit the protocol's supplemental digest, but the
                // case and full reason must still match the committed evidence.
                && evidence_digest_hex
                    .as_ref()
                    .is_none_or(|value| value == &digest)
        }
        _ => false,
    };
    if !matches {
        return Err(
            "external moderation differs from the original committed report evidence".into(),
        );
    }
    Ok(())
}

/// The operation names a destination, not a trust anchor. `configured` is the
/// workspace's registry list, read again on every frontier check so disabling a
/// registry or rotating its pin also retires already admitted requests.
fn trusted_destination(
    configured: &app_cli::config::RegistriesFile,
    destination: &registry_types::ModerationDestination,
) -> Result<(), String> {
    destination_url(&destination.base_url)?;
    if !configured.enabled().any(|registry| {
        registry.base_url == destination.base_url
            && registry
                .owner_pubkey_hex
                .eq_ignore_ascii_case(&destination.owner_pubkey_hex)
            && registry.owner_pubkey_hex != app_cli::config::placeholder_owner_pubkey()
            && hex::decode(&registry.owner_pubkey_hex).is_ok_and(|key| key.len() == 32)
    }) {
        return Err(
            "external moderation destination and owner are not a trusted configured registry"
                .into(),
        );
    }
    Ok(())
}

fn destination_url(base: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(base)
        .map_err(|_| "registry destination must be credential-free HTTPS")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("registry destination must be credential-free HTTPS".into());
    }
    url.set_path(&format!(
        "{}/moderation/mutations",
        url.path().trim_end_matches('/')
    ));
    Ok(url)
}

pub(super) fn is_envelope(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_WIRE_BYTES {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|value| {
        value.get("protocol").and_then(serde_json::Value::as_str)
            == Some(runtime_collab::external_moderation::PROTOCOL)
    })
}

/// Start the moderation `bytes` asks for, continuing the invocation `parent`: its request checked
/// here, and everything that reads the workspace (the committed report among it) or the registry
/// on a thread of its own, never on the broker's, whose event loop may carry what it reads.
pub(super) fn start(
    channel: &JoinedChannel,
    bytes: &[u8],
    parent: &[u8],
) -> Result<tokio::sync::oneshot::Receiver<Reply>, String> {
    if bytes.len() > MAX_WIRE_BYTES {
        return Err("external moderation request exceeds limit".into());
    }
    let request: Request =
        serde_json::from_slice(bytes).map_err(|_| "invalid external moderation request")?;
    request.validate()?;
    let invocation =
        uuid::Uuid::parse_str(&request.invocation).map_err(|_| "invalid moderation invocation")?;
    if parent != invocation.as_bytes() {
        return Err("external moderation continuation invocation differs".into());
    }
    let context = Context {
        original: OriginalInvocation::for_external_moderation(channel, &request)?,
        state: Arc::downgrade(&channel.state),
        document: channel.document_read_context()?,
        request,
        runtime: tokio::runtime::Handle::try_current()
            .map_err(|_| "external moderation needs the broker's runtime")?,
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("tilo-external-moderation".into())
        .spawn(move || {
            // A moderation worker's panic is a terminal refusal of this run alone: it
            // unwinds to this panic boundary, where outside one a release build's panic
            // hook ends the whole process.
            let reply =
                tilo_rt::panic_boundary::isolate(|| moderate(&context)).unwrap_or_else(|_| {
                    Err("external moderation worker panicked; outcome unobserved".into())
                });
            let _ = send.send(reply);
        })
        .map_err(|error| error.to_string())?;
    Ok(receive)
}

/// The moderation `context` asks for, on its own thread: decided again, then answered from the
/// registry when it ran already, refused while it runs, or run and kept.
#[allow(
    clippy::significant_drop_tightening,
    reason = "the registry's guard is let go before the run; the state is read until the end"
)]
fn moderate(context: &Context) -> Reply {
    context.recheck()?;
    let state = context
        .state
        .upgrade()
        .ok_or("external moderation broker retired")?;
    let id = context.original.request().wire_id;
    let retained: HashSet<_> = state
        .pending_invocations
        .lock()
        .map_err(|_| "invocation registry unavailable")?
        .keys()
        .copied()
        .collect();
    {
        let mut registry = state
            .external_moderation_jobs
            .lock()
            .map_err(|_| "moderation registry unavailable")?;
        registry
            .0
            .retain(|id, entry| retained.contains(id) || matches!(entry, Entry::Running));
        match registry.0.get(&id) {
            Some(Entry::Running) => {
                return Err(
                    "external moderation already executing; observe the original invocation".into(),
                );
            }
            Some(Entry::Complete(reply)) => return reply.clone(),
            None => {
                if registry.0.len() >= 256 {
                    return Err("external moderation retained execution limit reached".into());
                }
                registry.0.insert(id, Entry::Running);
            }
        }
    }
    drop(state);
    let reply = tilo_rt::panic_boundary::isolate(|| context.run())
        .unwrap_or_else(|_| Err("external moderation worker panicked; outcome unobserved".into()));
    if let Some(state) = context.state.upgrade()
        && let Ok(mut registry) = state.external_moderation_jobs.lock()
    {
        registry.0.insert(id, Entry::Complete(reply.clone()));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    tilo_test_env::scenario! {
        fn external_moderation_binds_evidence_and_destination;

        phase external_moderation_appeal_optional_digest_cannot_bypass_committed_evidence;
        {
            use automerge::{AutoCommit, ObjType, transaction::Transactable as _};
            use registry_types::{
                ExternalModerationOperation, ModerationDestination, ModerationMutation,
            };

            let app = "so.tilo.notes";
            let note = "The reported behavior has been corrected.";
            let status = "Submitted";
            let case_id = "case-1";
            let mut document = AutoCommit::new();
            let reports = document
                .put_object(automerge::ROOT, "reports", ObjType::Map)
                .unwrap();
            let report = document.put_object(&reports, app, ObjType::Map).unwrap();
            document.put(&report, "note", note).unwrap();
            document.put(&report, "status", status).unwrap();
            document.put(&report, "case", case_id).unwrap();
            let document = automerge::Automerge::load(&document.save()).unwrap();
            let mut operation = ExternalModerationOperation {
                destination: ModerationDestination {
                    base_url: "https://registry.example".into(),
                    owner_pubkey_hex: "ab".repeat(32),
                },
                request_id: "cd".repeat(16),
                issued_at_unix: 10,
                expires_at_unix: 20,
                mutation: ModerationMutation::PublisherAppeal {
                    case_id: case_id.into(),
                    reason: note.into(),
                    evidence_digest_hex: None,
                },
            };
            assert!(validate_committed_report(&document, app, &operation).is_ok());
            for (case, reason, digest) in [
                ("another-case", note, None),
                (case_id, "An unrelated appeal reason", None),
                (case_id, note, Some("00".repeat(32))),
            ] {
                operation.mutation = ModerationMutation::PublisherAppeal {
                    case_id: case.into(),
                    reason: reason.into(),
                    evidence_digest_hex: digest,
                };
                assert!(validate_committed_report(&document, app, &operation).is_err());
            }
            operation.mutation = ModerationMutation::PublisherAppeal {
                case_id: case_id.into(),
                reason: note.into(),
                evidence_digest_hex: Some(
                    registry_types::report_evidence_digest(app, status, note, Some(case_id)).unwrap(),
                ),
            };
            assert!(validate_committed_report(&document, app, &operation).is_ok());
            assert!(validate_committed_report(&document, "so.tilo.mail", &operation).is_err());
        }

        phase external_moderation_destination_requires_https_without_credentials_or_redirect_hints;
        {
            for base in [
                "http://registry.example",
                "https://user@registry.example",
                "file:///registry",
                "https://registry.example?q=1",
                "https://registry.example/#fragment",
            ] {
                assert!(destination_url(base).is_err(), "{base}");
            }
            assert_eq!(
                destination_url("https://registry.example/base/")
                    .unwrap()
                    .as_str(),
                "https://registry.example/base/moderation/mutations"
            );
        }
    }
}
