//! The question a computer asks when a local program wants to act as an agent.
//! A workspace can carry the reply. The requesting device checks who produced it
//! and which read it answers before showing the words or offering to resolve it.

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use tilo_actions::remote::{RemoteActionTarget, WORKSPACE_INVOCATIONS_PROVIDER};
use tilo_actions::{ActionAddress, InvocationId};

/// The local device-key dispatch that keeps the request.
pub const DISPATCH: &str = "device-key";

/// The call kept while the agent waits for admission.
#[must_use]
pub fn let_in() -> RemoteActionTarget {
    RemoteActionTarget {
        provider: crate::device_tickets::PROVIDER.into(),
        address: ActionAddress::new(AGENTS, "letIn"),
    }
}

const AGENTS: &str = "agents";
const PENDING: &str = "pending";

#[must_use]
pub fn is_pending(target: &RemoteActionTarget) -> bool {
    target.provider == WORKSPACE_INVOCATIONS_PROVIDER
        && target.address.resource == AGENTS
        && target.address.action == PENDING
}

/// Read a pending agent admission from another of the person's own devices.
#[must_use]
pub fn pending() -> RemoteActionTarget {
    RemoteActionTarget {
        provider: WORKSPACE_INVOCATIONS_PROVIDER.into(),
        address: ActionAddress::new(AGENTS, PENDING),
    }
}

/// Only what the person needs to answer. The record is resolved by its normal
/// invocation action, on the computer that signed this question.
#[derive(Debug, Serialize, Deserialize)]
pub struct Question {
    pub record: InvocationId,
    pub computer: String,
    pub words: String,
}

#[derive(Serialize, Deserialize)]
pub struct SignedQuestion {
    question: Question,
    signature: String,
}

impl Question {
    fn digest(&self, read: InvocationId) -> Result<[u8; 32], postcard::Error> {
        let bytes = postcard::to_allocvec(&(read, self))?;
        Ok(blake3::derive_key(
            "tilo.agent-admission.question.v1",
            &bytes,
        ))
    }

    /// Bind this answer to the invocation that read it.
    ///
    /// # Errors
    /// The question could not be encoded.
    pub fn sign(
        self,
        read: InvocationId,
        device: &SigningKey,
    ) -> Result<SignedQuestion, postcard::Error> {
        let signature = hex::encode(device.sign(&self.digest(read)?).to_bytes());
        Ok(SignedQuestion {
            question: self,
            signature,
        })
    }
}

impl SignedQuestion {
    /// The key comes from the session's own roster, never from the reply.
    #[must_use]
    pub fn verified(self, read: InvocationId, device: &[u8; 32]) -> Option<Question> {
        let key = VerifyingKey::from_bytes(device).ok()?;
        let signature = Signature::from_slice(&hex::decode(self.signature).ok()?).ok()?;
        key.verify_strict(&self.question.digest(read).ok()?, &signature)
            .ok()?;
        Some(self.question)
    }
}
