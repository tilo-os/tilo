//! The membership exchange a device proves itself a member of a workspace with, over
//! whatever carries it: a native device's iroh connection to the host's join service
//! ([`crate::enroll::prove_membership`]), or a page's WebTransport session to the same
//! service, which has no iroh endpoint of its own.

use std::future::Future;

use crate::join::{self, JoinTransportRequest, JoinTransportResponse, WorkspaceId};
use crate::member_list_since::received;
use tilo_user_identity::{DeviceCert, EndpointDelegation};

/// How long the statement a membership request carries that its endpoint
/// speaks for its device lasts: long enough for a session and its retries,
/// short enough that a leaked endpoint key is bounded by the device that
/// signed for it.
const MEMBERSHIP_DELEGATION_LIFETIME_NS: u64 = 24 * 60 * 60 * 1_000_000_000;

/// The workspace's current state for a device that is a member: the membership
/// exchange for `workspace_id`, challenged and proven with the device's key and
/// presenting `device`, the certificate it is a member with or the renewal of it.
/// `endpoint` is the key the host sees the requests come from, and `ask` carries
/// one request to the host's join service and brings its answer back. `request_id`
/// names this exchange. The answer is checked by whoever takes it in. With it
/// comes the row the device signed of its own, on top of `earlier`, what it
/// signed into the workspace before: empty where the workspace lists it already.
/// `held` is the workspace's governance as the device holds it already, as it
/// entered: the host then sends only what it lacks
/// ([`crate::member_list_since`]), and the answer holds the whole.
///
/// # Errors
/// The serving device cannot be reached, or refuses the proof.
pub async fn prove<F, Fut>(
    endpoint: [u8; 32],
    ask: F,
    request_id: [u8; 32],
    workspace_id: WorkspaceId,
    device: &DeviceCert,
    signer: &dyn collab_types::signer::DeviceSigner,
    (earlier, held): (&[Vec<u8>], &[Vec<u8>]),
) -> Result<(join::JoinBootstrap, Vec<Vec<u8>>), join::JoinError>
where
    F: Fn(JoinTransportRequest) -> Fut,
    Fut: Future<Output = Result<JoinTransportResponse, join::JoinError>>,
{
    let delegation = endpoint_delegation(endpoint, device, signer).await?;
    let challenge = since(
        JoinTransportRequest::MembershipChallenge(join::MembershipChallengeRequest {
            workspace_id,
            device_cert: device.clone(),
            request_id,
            delegation,
        }),
        held,
    )?;
    let (challenge, governance) = match received(ask(challenge).await?, held)? {
        JoinTransportResponse::MembershipChallenge(value) => (value.challenge, value.governance),
        JoinTransportResponse::Error { code, message } => {
            // An answer frame is the workspace's refusal, whatever code it carries: only the
            // refresh code says the invitation is spent.
            return Err(join::JoinError::coded(
                refused(&message),
                if join::is_refresh(code) { code } else { 403 },
            ));
        }
        _ => {
            return Err(join::JoinError::device(
                "the host answered no membership challenge",
            ));
        }
    };
    // A further device of a member writes its own row; a device the
    // workspace lists already writes nothing. A redemption of its own the host
    // has not taken in yet lists it too: the row is signed on top of it, never
    // beside it, where either could win the device's row.
    let admission = crate::own_admission::sign_further_device_row(
        &workspace_id.to_string(),
        (&governance, earlier),
        device,
        signer,
        tilo_clock::wall(),
    )
    .await?;
    let proof = join::sign_membership_proof(challenge, signer).await?;
    let complete = since(
        JoinTransportRequest::MembershipComplete(join::MembershipCompleteRequest {
            proof,
            admission: admission.clone(),
        }),
        held,
    )?;
    match received(ask(complete).await?, held)? {
        JoinTransportResponse::MembershipComplete(bootstrap) => Ok((bootstrap, admission)),
        JoinTransportResponse::Error { code, message } => Err(join::JoinError::coded(
            refused(&message),
            if join::is_refresh(code) { code } else { 403 },
        )),
        _ => Err(join::JoinError::device("the host answered no membership")),
    }
}

/// `request`, asked since the heads of `held`, the governance this device holds, where it holds
/// any: the host's answer, put back together by [`received`], is the one `request` alone has.
///
/// # Errors
/// `held` is not a workspace's governance.
fn since(request: JoinTransportRequest, held: &[Vec<u8>]) -> Result<JoinTransportRequest, String> {
    if held.is_empty() {
        return Ok(request);
    }
    Ok(JoinTransportRequest::Since {
        heads: crate::member_list_since::heads(held)?,
        request: Box::new(request),
    })
}

/// The member list a device signs its own admission into `workspace_id` on, as the workspace's
/// host gives it to a device its entry answered may sign itself in, asked under the entry's
/// `request_id` by `device` from `endpoint` through `ask`. `held` is what the device holds of it
/// already, from an earlier answer of the same entry: the host then sends only the rest. The
/// whole list.
///
/// # Errors
/// The host cannot be reached, or refuses: its entry did not answer this device so.
pub async fn entry_list<F, Fut>(
    (endpoint, ask): ([u8; 32], F),
    request_id: [u8; 32],
    workspace_id: WorkspaceId,
    device: &DeviceCert,
    signer: &dyn collab_types::signer::DeviceSigner,
    held: &[Vec<u8>],
) -> Result<Vec<Vec<u8>>, String>
where
    F: Fn(JoinTransportRequest) -> Fut,
    Fut: Future<Output = Result<JoinTransportResponse, String>>,
{
    let delegation = endpoint_delegation(endpoint, device, signer).await?;
    let request = JoinTransportRequest::EntryList(join::MembershipChallengeRequest {
        workspace_id,
        device_cert: device.clone(),
        request_id,
        delegation,
    });
    match received(ask(since(request, held)?).await?, held)? {
        JoinTransportResponse::EntryList { governance } => Ok(governance),
        JoinTransportResponse::Error { message, .. } => Err(refused(&message)),
        _ => Err("the host answered no member list".into()),
    }
}

/// This device's statement that `endpoint` speaks for it while that is not its
/// own key: a device that keeps its device key apart from the transport key it
/// dials with asks the key it can sign with to vouch for the transport key.
pub(crate) async fn endpoint_delegation(
    endpoint: [u8; 32],
    device: &DeviceCert,
    signer: &dyn collab_types::signer::DeviceSigner,
) -> Result<Option<EndpointDelegation>, String> {
    if endpoint == device.device_public_key {
        return Ok(None);
    }
    let now = tilo_clock::unix_now_ns();
    let unsigned = EndpointDelegation::unsigned(
        device.device_public_key,
        endpoint,
        now,
        now.saturating_add(MEMBERSHIP_DELEGATION_LIFETIME_NS),
    );
    let digest = unsigned
        .signing_digest()
        .map_err(|error| error.to_string())?;
    // A page's key signs through its promise, so this is awaited rather than
    // taken from the turn.
    let signature = signer
        .sign(digest.to_vec())
        .await
        .map_err(|error| error.to_string())?;
    Ok(Some(unsigned.with_signature(signature)))
}

/// Words of a host's, fit to show: its control characters dropped and its length bounded.
#[must_use]
pub fn fit(message: &str) -> String {
    message
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}

/// A host's refusal, in words fit to show: its control characters dropped and
/// its length bounded.
pub fn refused(message: &str) -> String {
    // Where the workspace is kept now is passed on as it parses, and only that: the device
    // entering goes there, and nothing the host put around the marker does.
    if let Some(keeping) = tilo_workspace_join::kept_elsewhere(message) {
        return tilo_workspace_join::kept_elsewhere_at(&keeping);
    }
    format!("the workspace's host refused: {}", fit(message))
}

impl From<crate::MembershipError> for tilo_workspace_join::JoinError {
    /// A joining device the workspace does not admit is refused in the words its
    /// membership refusal already has.
    fn from(error: crate::MembershipError) -> Self {
        Self::new(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::refused;

    /// A host's words reach a person without control characters, bounded, and a kept-elsewhere
    /// refusal whole, as the device follows where the workspace is kept now.
    #[test]
    fn a_hosts_refusal_is_fit_to_show() {
        assert_eq!(
            refused("gone \u{1b}[31m now"),
            "the workspace's host refused: gone [31m now"
        );
        let long = refused(&"x".repeat(400));
        assert!(
            long.ends_with(&"x".repeat(240)) && long.chars().count() < 300,
            "a host's words are bounded: {} characters",
            long.chars().count()
        );
        let kept = tilo_workspace_join::kept_elsewhere_at(&[]);
        assert_eq!(
            refused(&kept),
            kept,
            "where the workspace is kept now passes whole"
        );
        // Words that only start with it are the host's, fit like any other.
        let forged = format!("{} not a list\u{1b}", crate::join::KEPT_ELSEWHERE);
        assert_eq!(
            refused(&forged),
            format!(
                "the workspace's host refused: {} not a list",
                crate::join::KEPT_ELSEWHERE
            ),
            "a kept-elsewhere prefix that does not parse does not pass whole"
        );
        // Junk in front of a valid marker passes only as the marker renders: none of the junk
        // does.
        let mut junk = "x".repeat(1000);
        junk.push('\u{1b}');
        let fronted = format!("{junk}{kept}");
        assert_eq!(
            refused(&fronted),
            kept,
            "only what parses passes, and as it parses"
        );
    }
}
