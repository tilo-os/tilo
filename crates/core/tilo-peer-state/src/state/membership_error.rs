//! Why a device holds no current authority in the workspace, as the refusal
//! its caller reads.
use super::backend;
use super::delegates;

/// Why a device holds no current authority in the workspace.
///
/// Each kind is a different thing to do about it: a stranger's device is
/// unknown ([`Self::UnknownDevice`]), a removed member's is known and
/// admitted but no longer a member ([`Self::NoMembership`]), and a device the
/// workspace revoked must stop, not retry ([`Self::Revoked`]).
#[derive(Clone, Debug, thiserror::Error)]
pub enum MembershipError {
    /// The workspace holds no certificate for the device.
    #[error("certified identity missing")]
    UnknownDevice,
    /// The device's certificate does not verify, or has run out.
    #[error(transparent)]
    Certificate(tilo_user_identity::DeviceCertError),
    /// The workspace's root has revoked the device.
    #[error("device revoked by workspace")]
    Revoked,
    /// The device's person confined it to another workspace alone: it is
    /// nothing here.
    #[error("this device reaches another workspace alone")]
    OtherWorkspace,
    /// The device was placed for records of this workspace, and the write,
    /// read or action is of anything else
    /// ([`tilo_user_identity::DeviceCapabilities::records`]).
    #[error("this device reaches the records it was placed for alone")]
    OutsideItsRecords,
    /// The workspace's rules (its members, roles and grants) are not here
    /// to decide against yet.
    #[error("the workspace's rules are not here yet")]
    RulesMissing,
    /// The workspace's member list carries no row for the device.
    #[error("device is absent from the member list")]
    Absent,
    /// The row the workspace holds is another certificate than the device's.
    #[error("certificate mismatch with the member list")]
    CertificateMismatch,
    /// The revocations in the member list are not this workspace's root's.
    #[error("revocation root mismatch")]
    RevocationRoot,
    /// A revocation entry does not verify.
    #[error(transparent)]
    Revocation(tilo_user_identity::RevocationError),
    /// The device's delegation is withdrawn, expired or names another.
    #[error(transparent)]
    Delegate(delegates::DelegateInactive),
    /// The device's person is a stranger here, or the workspace blocks them.
    #[error("person has no workspace membership")]
    NoMembership,
    /// The workspace's rows for this person's access do not decode, so
    /// whether they are a member cannot be told: not the same as being none,
    /// and the person is owed the difference.
    #[error("this person's access rows do not read back")]
    UnreadableAccess,
    /// The member list's row for the device does not decode.
    #[error("the identity row does not decode")]
    MalformedIdentity(#[source] std::sync::Arc<crate::state::RowError>),
}
impl MembershipError {
    /// Why a device the workspace grants nothing is refused, as it is told it.
    #[must_use]
    pub const fn refusal_reason(&self) -> neighbour_wire::RefusalReason {
        use neighbour_wire::RefusalReason;
        match self {
            Self::Revoked => RefusalReason::Revoked,
            Self::Certificate(tilo_user_identity::DeviceCertError::Expired) => {
                RefusalReason::Expired
            }
            Self::UnknownDevice
            | Self::Absent
            | Self::Certificate(tilo_user_identity::DeviceCertError::NotYetValid) => {
                RefusalReason::NotCertified
            }
            Self::RulesMissing => RefusalReason::MissingDependency,
            Self::Certificate(_)
            | Self::CertificateMismatch
            | Self::RevocationRoot
            | Self::Revocation(_)
            | Self::UnreadableAccess
            | Self::MalformedIdentity(_) => RefusalReason::Malformed,
            Self::Delegate(_)
            | Self::NoMembership
            | Self::OtherWorkspace
            | Self::OutsideItsRecords => RefusalReason::Forbidden,
        }
    }
}

impl From<backend::CertificateLookupError> for MembershipError {
    fn from(error: backend::CertificateLookupError) -> Self {
        match error {
            backend::CertificateLookupError::Missing => Self::UnknownDevice,
            backend::CertificateLookupError::Validity(error) => Self::Certificate(error),
            backend::CertificateLookupError::Revoked => Self::Revoked,
            backend::CertificateLookupError::OtherWorkspace => Self::OtherWorkspace,
        }
    }
}
