//! `collab-types` — the cryptographic foundation of workspaces,
//! documents and role-based access control.
//!
//! Self-contained: pure types, pure functions, no I/O, no async runtime,
//! no compositor or UI dependencies. Signed-roles wire enforcement, MLS
//! encryption, and threshold identity all layer on the primitives here.
//!
//! - [`identity`] — `AttestationId`, the route tag a signed op carries, and
//!   avatar bytes.
//! - [`artifact`] — `ArtifactId`: the artifact a document's ops belong to.
//! - [`role`] — `Role`, `OpKind`, `ArtifactKind` of the op envelope; who may
//!   make which change is decided by `tilo-action-policy` grants.
//! - [`op`] — `SignedOp`, the per-op envelope wrapping every CRDT
//!   mutation crossing a process or network boundary.
//! - [`commit`] — `WorkspaceCommit`, the one signed record of every unit
//!   change one action made, carried inside the signed payload of the
//!   document frame of each of its parts.
//! - [`canonical`] — deterministic `postcard` serialisation; every
//!   signed payload bottoms out here so signatures are stable across
//!   machines and Rust versions.
//! - [`crypto`] — Ed25519 signing + verification primitives.
//! - [`content_keys`] — the content keys ops are sealed under: the keyring a
//!   member holds, the history bundle a joiner receives, and the endpoint
//!   handle an app is given. The MLS group that derives and rotates them lives
//!   in `tilo-key-group`.
//! - [`validator`] — inbound document-op validation: pure functions over an
//!   [`validator::InboundState`] snapshot.
//! - [`scope`] — `Scope`: the workspace or record a live track belongs to,
//!   and the id its name carries.
//!
//! Filesystem records and control protocols live in `fs-protocol`, the
//! first-party app catalogue in `tilo-desktop-model`, and the launcher's collab
//! preamble in `launcher::services`; none of them is collaboration vocabulary.
//!
//! Non-goals: no network code (the validator operates on a snapshot); no
//! MLS group state (this crate carries content keys and signed MLS metadata,
//! while `tilo-key-group` owns the group secrets that derive them); no
//! FROST/threshold sharing; no persistence.
//!
//! Every on-wire struct derives `Serialize`/`Deserialize` and carries
//! `#[serde(deny_unknown_fields)]` so an extension field can't quietly
//! slip past a future name-based decoder. Canonical bytes for signing
//! flow through [`canonical::canonical_bytes`] (postcard's deterministic
//! byte order); [`canonical::from_canonical_bytes`] enforces exact-length
//! input — trailing bytes are an error, not a silent drop.

pub mod actors;
pub mod app_actions;
pub mod app_surface;
pub mod artifact;
pub mod before_call;
pub mod calls;
pub mod canonical;
pub mod channel_key;
pub mod claim;
pub mod commit;
pub mod compaction;
pub mod content_keys;
pub mod crypto;
pub mod direct;
pub mod document;
pub mod document_read;
pub mod document_transfer;
pub mod handoff;
pub mod history;
pub mod identity;
pub mod member;
pub mod mls_governance;
pub mod op;
pub mod peer;
pub mod photo;
pub mod presence;
pub mod readers;
pub mod realtime;
pub mod receipt;
pub mod record_id;
pub mod redaction;
pub mod refusal;
pub mod role;
pub mod scope;
pub mod signer;
pub use tilo_actions::stamp;
pub mod store;
pub mod surface;
pub mod touch;
pub mod tree_placement;
pub mod tree_values;
pub mod units;
pub mod validator;
pub mod workspace_document;
pub mod workspace_grant;
pub mod workspace_id;

/// The URI scheme that asks an app to open one of its own documents
/// (`tilo-document:<document id>`): how a launch delivers an invocation to the
/// view of the document it addresses. Every app accepts it; it names a document
/// in the app's own store and grants nothing.
pub const DOCUMENT_URI_SCHEME: &str = "tilo-document";

/// The id a development build of `app` runs under on the device whose key is `device`: a name of
/// its own, marked as that device's build, so a dev build never takes an installed app's id or
/// the grants given to it.
#[must_use]
pub fn dev_app_id(app: &str, device: &[u8; 32]) -> String {
    format!("{app}.dev.{}", hex::encode(&device[..8]))
}

/// Whether `app`, signed by `publisher`, is a development build the device whose key is `device`
/// built: signed by that key, and run under the id its development builds run under
/// ([`dev_app_id`]). Only that device installs, changes or brings back such a build's record.
#[must_use]
pub fn dev_built_by(app: &str, publisher: &str, device: &[u8; 32]) -> bool {
    publisher.eq_ignore_ascii_case(&hex::encode(device)) && app.ends_with(&dev_app_id("", device))
}

// Convenience re-exports so downstream callers can do
// `use collab_types::{SignedOp, Role, OpKind, ArtifactKind, ...}`
// without reaching into individual modules.
pub use artifact::{
    ArtifactId, FILES_OPEN_VERBS, FILES_TREE_KIND, file_content_artifact, files_call_verbs,
    files_history_step, files_open_puts, files_open_step,
};
pub use canonical::{CanonicalError, canonical_bytes};
pub use claim::{
    ChangeClaim, ClaimError, ClaimedAction, CommitNamed, FrameworkChange, Invoker, UnitPath,
    check_claimed, claims_of, field_edit_mutation, record_unit,
};
pub use commit::{
    COMMIT_VERSION, CommitAuthor, CommitError, CommitGroup, CommitPart, MAX_COMMIT_BYTES,
    UnitMutation, WorkspaceCommit,
};
pub use compaction::{
    CompactionCheckpoint, CompactionError, SEALED_COMPACTION_VERSION, SEGMENTED_COMPACTION_VERSION,
    SealedCheckpoint, SealedCompaction, SealedCompactionSegment, encode_compaction_payload,
    hash_op_prefix, hash_sealed_prefix, is_compaction_piece, is_compaction_segment,
    is_sealed_checkpoint, parse_compaction_payload, sealed_ciphertext, segment_hash,
};
pub use content_keys::{
    CONTENT_KEY_EXPORTER_LABEL, ContentKeyError, ContentKeyring, ContentKeys,
    HISTORY_TRANSPORT_EXPORTER_LABEL, KeyHistory, MAX_HISTORY_KEYS, MEDIA_STREAM_TAG_LEN,
    SenderMediaKeys, history_record,
};
pub use crypto::{
    Ed25519PublicKey, Signature, VerifyError, generate_keypair, sign_event, sign_op, verify_event,
    verify_op,
};
pub use direct::{canonical_pair, direct_pair_id, direct_resource};
pub use document_transfer::{
    DocumentError, DocumentFrame, DocumentMutationKind, DocumentRoute, DocumentSegment,
    MAX_DOCUMENT_TRANSFER_BYTES, Transfers,
};
pub use identity::{AttestationId, AvatarBytes};
pub use member::{Member, MemberList, Person};
pub use mls_governance::{
    JoinMaterial, Joining, MAX_COMMIT_DEVICES, MLS_ACCESS_VERSION, MLS_GOVERNANCE_VERSION,
    MlsAccessRequestV1, MlsGovernanceAction, MlsGovernanceError, MlsGovernanceFrame,
};
pub use op::{
    ContentRetention, DocumentMutation, DocumentMutationEncodeError, DocumentMutationError,
    EncryptionMetadata, EncryptionScheme, MAX_DOCUMENT_MUTATION_BYTES, RoutedDocumentPayload,
    SignedOp, WholeDocumentPayload, artifact_before_reader_sets, document_artifact_id,
    document_attestation_id, governance_head, names_document, next_unordered_document_sequence,
    sealed_before_reader_sets, validate_document_payload_route,
    validate_whole_document_payload_route,
};
pub use peer::{PeerPresence, PeerPresencePayload};
pub use photo::{MAX_PHOTO_CHARS, PhotoError, avatar_of, photo, photo_bytes, photo_url};
pub use readers::{
    DEVICE_READERS, EVERY_MEMBER, NamedReaders, ROLE_READERS, Readers, app_document_id,
    content_artifact_id, is_store_document, placed_owner, reader_group, reader_set_name,
    stays_on_device, store_content_resource, store_document_readers,
};
pub use receipt::{
    Allows, ChangeAuthor, Receipt, ReceiptRefusal, ReceiptSurface, SurfaceSource, Surfaces,
    TreeWrite, WrittenDocument, WrittenNodes, check_appearances, check_claims,
    check_claims_by_kind, check_continuations, claim_node, is_tree_record, node_scope, tree_node,
    tree_node_in, tree_refusal, tree_writes, written_node,
};
pub use record_id::{
    person_document_context, person_document_for_workspace, person_document_id,
    person_resource_type, personal_cluster,
};
pub use redaction::{
    MAX_REDACTION_REASON_BYTES, OpId, RedactRequest, RedactedMarker, RedactionError,
    encode_redact_payload, hash_target_op, parse_redact_payload,
};
pub use refusal::{RefusalReason, WriteRefusal};
pub use role::{ArtifactKind, OpKind, Role};
pub use stamp::Stamp;
pub use tilo_member_types::{MemberId, PersonId, PersonIdError};
pub use tree_values::{ValueKind, founding_admits, tree_admits, tree_holds};
pub use workspace_id::{is_person_workspace, person_workspace, person_workspace_of};

pub use validator::{DEFAULT_WORKSPACE, InboundState, ValidationError, document_node};
pub use validator::{
    DocumentAccessRule, document_access_changes, document_access_rules, document_access_scopes,
    document_access_target,
};
pub use workspace_document::{
    CONTENT_REFUSAL_APP, CONTENT_REFUSAL_KIND, EARLIER_RECORDS, ShellRecordCall,
    WORKSPACE_DOCUMENTS, WorkspaceDocument, bound_kind, content_refusal_document_id,
    decided_as_app_record, is_content_refusal_document, is_person_record, is_sealed_kind,
    is_unread_record, persons_own_shell_record_call, read_by_alone, sealed_kind,
    shared_workspace_document, shell_own_record_call, shell_press_view, shell_press_view_document,
    workspace_document, workspace_document_id, workspace_document_of_kind,
};
pub use workspace_id::WorkspaceId;
