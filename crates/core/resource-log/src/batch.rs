//! The order: an origin's signed batches, chained, and the certificates that change a
//! log's origin.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::id::{DeviceKey, Epoch, Hash, LogId, Position, Signature, Signer, verify};
use crate::log::Covers;

const BATCH_LABEL: &str = "tilo resource-log batch";
const EPOCH_LABEL: &str = "tilo resource-log epoch";
const STATE_LABEL: &str = "tilo resource-log state";

/// Where a log's order stands.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub struct Head {
    pub epoch: Epoch,
    pub origin: DeviceKey,
    pub position: Position,
    /// The hash of the batch that ends at `position`; zero before the first.
    pub batch: Hash,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct BatchHeader {
    pub log: LogId,
    pub epoch: Epoch,
    pub origin: DeviceKey,
    /// The position of the first entry.
    pub first: Position,
    pub entries: Vec<Hash>,
    /// The workspace log's position the origin had applied when it ordered them.
    pub grants: Position,
    /// The hash of the batch before.
    pub prev: Hash,
}

/// Entries in order, signed by the log's origin.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Batch {
    pub header: BatchHeader,
    pub signature: Signature,
}

impl Batch {
    pub fn new(origin: &Signer, header: BatchHeader) -> Self {
        let signature = origin.sign(
            BATCH_LABEL,
            &postcard::to_allocvec(&header).unwrap_or_default(),
        );
        Self { header, signature }
    }

    pub fn hash(&self) -> Hash {
        Hash::of(
            "tilo resource-log batch hash",
            &postcard::to_allocvec(self).unwrap_or_default(),
        )
    }

    /// The position of the last entry.
    pub fn last(&self) -> Position {
        self.header
            .first
            .saturating_add(self.header.entries.len() as u64)
            .saturating_sub(1)
    }

    pub fn is_signed(&self) -> bool {
        verify(
            &self.header.origin.0,
            BATCH_LABEL,
            &postcard::to_allocvec(&self.header).unwrap_or_default(),
            &self.signature,
        )
    }

    /// Whether this batch is the next one after `head`, signed by its origin.
    pub fn follows(&self, head: &Head) -> bool {
        self.header.epoch == head.epoch
            && self.header.origin == head.origin
            && self.header.first == head.position.saturating_add(1)
            && self.header.prev == head.batch
            && !self.header.entries.is_empty()
            && self.is_signed()
    }

    /// The head after this batch.
    pub fn head(&self) -> Head {
        Head {
            epoch: self.header.epoch,
            origin: self.header.origin,
            position: self.last(),
            batch: self.hash(),
        }
    }
}

/// Two batches of one origin for the same place with different entries: proof it lied.
pub fn equivocates(a: &Batch, b: &Batch) -> bool {
    a.header.log == b.header.log
        && a.header.epoch == b.header.epoch
        && a.header.origin == b.header.origin
        && a.header.first == b.header.first
        && a.hash() != b.hash()
        && a.is_signed()
        && b.is_signed()
}

/// A new origin for a log, from a position on, signed by a majority of the workspace's
/// servers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct EpochCertificate {
    pub log: LogId,
    pub epoch: Epoch,
    pub origin: DeviceKey,
    /// The position and batch the new origin continues from.
    pub position: Position,
    pub batch: Hash,
    pub signatures: Vec<(DeviceKey, Signature)>,
}

impl EpochCertificate {
    pub fn new(log: LogId, epoch: Epoch, origin: DeviceKey, from: Head) -> Self {
        Self {
            log,
            epoch,
            origin,
            position: from.position,
            batch: from.batch,
            signatures: Vec::new(),
        }
    }

    fn digest(&self) -> Vec<u8> {
        postcard::to_allocvec(&(self.log, self.epoch, self.origin, self.position, self.batch))
            .unwrap_or_default()
    }

    pub fn sign(&mut self, server: &Signer) {
        let signature = server.sign(EPOCH_LABEL, &self.digest());
        self.signatures.push((server.device(), signature));
    }

    /// Whether more than half of `servers` signed it.
    pub fn is_valid(&self, servers: &[DeviceKey]) -> bool {
        let digest = self.digest();
        let signed: BTreeSet<DeviceKey> = self
            .signatures
            .iter()
            .filter(|(device, sig)| {
                servers.contains(device) && verify(&device.0, EPOCH_LABEL, &digest, sig)
            })
            .map(|(device, _)| *device)
            .collect();
        signed.len().saturating_mul(2) > servers.len()
    }

    /// The head the new origin's first batch follows.
    pub fn head(&self) -> Head {
        Head {
            epoch: self.epoch,
            origin: self.origin,
            position: self.position,
            batch: self.batch,
        }
    }
}

/// A signature over a state answer: the log, its head and the hash of the resources.
pub fn sign_state(
    server: &Signer,
    log: LogId,
    head: &Head,
    covers: Covers,
    resources: Hash,
) -> Signature {
    server.sign(
        STATE_LABEL,
        &postcard::to_allocvec(&(log, head, covers, resources)).unwrap_or_default(),
    )
}

pub fn state_signed(
    server: DeviceKey,
    log: LogId,
    head: &Head,
    covers: Covers,
    resources: Hash,
    signature: &Signature,
) -> bool {
    verify(
        &server.0,
        STATE_LABEL,
        &postcard::to_allocvec(&(log, head, covers, resources)).unwrap_or_default(),
        signature,
    )
}
