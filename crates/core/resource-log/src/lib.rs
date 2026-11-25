//! Tilo's resource log: every change to a resource is a signed action in one log, each
//! log has one order, and a resource's state is derived from its log. Devices keep the
//! logs, or the parts of logs, they use; servers order logs and keep all of them.
//!
//! The design is `docs/architecture/resource-log.md`. Layers, from the bottom:
//!
//! - [`id`], [`value`], [`text`]: ids, keys, values, and text whose characters have ids.
//! - [`state`]: a log's resources at a position.
//! - [`action`]: built-in field edits, app verbs, and the transaction they write through.
//! - [`entry`], [`batch`]: the signed records: entries, and an origin's batches.
//! - [`workspace`]: members, devices, grants and servers, as the workspace log's resources.
//! - [`log`]: one log on one device: replaying the order, provisional entries, keeping part.
//! - [`sync`], [`node`]: what devices and servers send each other, and how they answer.
//! - [`store`]: batches and checkpoints on disk.

pub mod action;
pub mod batch;
pub mod blobs;
pub mod entry;
pub mod id;
pub mod log;
pub mod node;
pub mod state;
pub mod store;
pub mod sync;
pub mod text;
pub mod value;
pub mod workspace;

pub use action::{Action, ApplyError, Apps, Edit, NoApps, Tx, Verb};
pub use entry::{Body, Entry, Sealer, Unsealed};
pub use id::{DeviceKey, Hash, LogId, MemberId, Position, ResourceId, Signer, WorkspaceId};
pub use log::{Invocation, Keeps, Log, Outcome};
pub use node::{Identity, Node};
pub use state::{Field, Resource, ResourceType};
pub use sync::{Message, Want};
pub use value::{BlobRef, OrderKey, Value};
