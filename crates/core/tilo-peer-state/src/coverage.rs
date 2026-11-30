//! Host-authenticated replay floors for exact retained checkpoints.
//! Carried in the existing workspace CRDT; this does not change neighbour v1 bytes.
pub(crate) mod read;
use automerge::AutoCommit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
/// Per-route map: a commit rewrites only the routes it changed.
pub const FIELD_V2: &str = "document_checkpoint_coverage_v2";
pub(crate) const LAYOUT: crate::route_maps::Layout = crate::route_maps::Layout { routes: FIELD_V2 };
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub workspace: String,
    pub app: String,
    pub record: String,
    pub payload_hash: [u8; 32],
    pub heads: Vec<String>,
    pub author: [u8; 32],
    pub sequence: u64,
    pub watermarks: BTreeMap<String, u64>,
}
/// Identity of the workspace's whole coverage for "unchanged"
/// comparisons; `None` when the workspace carries none.
pub fn coverage_bytes(doc: &AutoCommit) -> Option<Vec<u8>> {
    crate::route_maps::identity(doc, LAYOUT)
}

/// One route value. `Compact` drops what the route key and fixed-width
/// binary forms already determine (app/record, hex heads and watermark
/// authors, the textual workspace UUID); it is chosen only when it expands back
/// to exactly the same `Coverage`, otherwise the route stores `Full`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RouteValue {
    Compact(CompactCoverage),
    Full(Coverage),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CompactCoverage {
    workspace: [u8; 16],
    payload_hash: [u8; 32],
    heads: Vec<[u8; 32]>,
    author: [u8; 32],
    sequence: u64,
    watermarks: Vec<([u8; 32], u64)>,
}
impl RouteValue {
    pub(crate) fn payload_hash(&self) -> [u8; 32] {
        match self {
            Self::Compact(compact) => compact.payload_hash,
            Self::Full(coverage) => coverage.payload_hash,
        }
    }
    /// Whether a document whose admitted checkpoints reach `covered` (per
    /// hex author) already holds this row's checkpoint.
    pub(crate) fn admitted_in(&self, covered: &BTreeMap<String, u64>) -> bool {
        let (author, sequence) = match self {
            Self::Compact(compact) => (compact.author, compact.sequence),
            Self::Full(coverage) => (coverage.author, coverage.sequence),
        };
        covered.get(&hex::encode(author)).copied().unwrap_or(0) >= sequence
    }
    fn expand(self, key: &str) -> Result<Coverage, String> {
        match self {
            Self::Full(coverage) => Ok(coverage),
            Self::Compact(compact) => {
                let (app, record) = key
                    .split_once('\0')
                    .ok_or("compact checkpoint coverage without a route key")?;
                Ok(Coverage {
                    workspace: uuid::Uuid::from_bytes(compact.workspace).to_string(),
                    app: app.into(),
                    record: record.into(),
                    payload_hash: compact.payload_hash,
                    heads: compact.heads.iter().map(hex::encode).collect(),
                    author: compact.author,
                    sequence: compact.sequence,
                    watermarks: compact
                        .watermarks
                        .iter()
                        .map(|(author, seq)| (hex::encode(author), *seq))
                        .collect(),
                })
            }
        }
    }
    fn of(key: &str, coverage: &Coverage) -> Self {
        let hash = |text: &String| -> Option<[u8; 32]> { hex::decode(text).ok()?.try_into().ok() };
        let compact = (|| {
            Some(CompactCoverage {
                workspace: *uuid::Uuid::parse_str(&coverage.workspace).ok()?.as_bytes(),
                payload_hash: coverage.payload_hash,
                heads: coverage.heads.iter().map(hash).collect::<Option<_>>()?,
                author: coverage.author,
                sequence: coverage.sequence,
                watermarks: coverage
                    .watermarks
                    .iter()
                    .map(|(author, seq)| Some((hash(author)?, *seq)))
                    .collect::<Option<_>>()?,
            })
        })()
        .map(Self::Compact)
        .filter(|value| value.clone().expand(key).ok().as_ref() == Some(coverage));
        compact.unwrap_or_else(|| Self::Full(coverage.clone()))
    }
}
pub(crate) fn encode_route(key: &str, coverage: &Coverage) -> Result<Vec<u8>, String> {
    postcard::to_allocvec(&RouteValue::of(key, coverage)).map_err(|e| e.to_string())
}
/// One stored route value.
pub(crate) fn decode_value(bytes: &[u8]) -> Result<RouteValue, String> {
    if let Some(value) = crate::route_maps::exact::<RouteValue>(bytes) {
        return Ok(value);
    }
    Err(format!(
        "invalid checkpoint coverage: {}",
        postcard::from_bytes::<RouteValue>(bytes)
            .err()
            .map_or_else(|| "trailing bytes".to_string(), |e| e.to_string())
    ))
}
fn decode_route(key: &str, bytes: &[u8]) -> Result<Coverage, String> {
    decode_value(bytes)?.expand(key)
}
/// Whether `bytes` is how a writer stores `row`.
fn stored_as(key: &str, row: &Coverage, bytes: &[u8]) -> bool {
    encode_route(key, row).ok().as_deref() == Some(bytes)
}
/// Raw route values of the workspace (empty without the map).
pub(crate) fn route_values(doc: &AutoCommit) -> Result<BTreeMap<String, Vec<u8>>, String> {
    Ok(crate::route_maps::route_bytes(doc, LAYOUT)?.unwrap_or_default())
}
/// The keys of the coverage rows recorded in `doc` ([`route_key`]).
pub(crate) fn route_keys(doc: &AutoCommit) -> Result<Vec<String>, String> {
    Ok(crate::route_maps::route_keys(doc, LAYOUT)?.unwrap_or_default())
}
/// The coverage rows recorded in `doc`.
pub fn entries(doc: &AutoCommit) -> Result<BTreeMap<String, Coverage>, String> {
    let mut rows = BTreeMap::new();
    for (key, bytes) in route_values(doc)? {
        let row = decode_route(&key, &bytes)?;
        rows.insert(key, row);
    }
    Ok(rows)
}
/// The coverage row of the route `key` ([`route_key`]), reading that route alone.
pub(crate) fn route_entry(doc: &AutoCommit, key: &str) -> Result<Option<Coverage>, String> {
    crate::route_maps::route(doc, LAYOUT, key)?
        .map(|bytes| decode_route(key, &bytes))
        .transpose()
}
/// The coverage rows of `routes` that `doc` holds.
pub(crate) fn rows_of(
    doc: Option<&AutoCommit>,
    routes: &BTreeSet<String>,
) -> Result<BTreeMap<String, Coverage>, String> {
    let mut rows = BTreeMap::new();
    if let Some(doc) = doc {
        for route in routes {
            if let Some(row) = route_entry(doc, route)? {
                rows.insert(route.clone(), row);
            }
        }
    }
    Ok(rows)
}
/// Every stored coverage encoding is canonical.
pub fn canonical(doc: &AutoCommit) -> bool {
    route_values(doc).is_ok_and(|routes| {
        routes.iter().all(|(key, bytes)| {
            decode_route(key, bytes).is_ok_and(|row| stored_as(key, &row, bytes))
        })
    })
}
pub fn route_key(app: &str, record: &str) -> String {
    format!("{app}\0{record}")
}
/// Write one coverage row.
pub fn put(doc: &mut AutoCommit, coverage: Coverage) -> Result<(), String> {
    put_all(doc, vec![coverage])
}
/// Publish `coverages` and, in the SAME workspace change, the complete durable
/// receipt set `receipts(new coverage rows)` (the host's durable publish).
/// One change per durable publication instead of a coverage change plus a
/// receipt change, and receipts for the just-published coverage store only
/// their generation.
pub(crate) fn put_all_with_receipts(
    doc: &mut AutoCommit,
    coverages: Vec<Coverage>,
    receipts: impl FnOnce(
        &BTreeMap<String, Coverage>,
    ) -> Result<BTreeMap<String, crate::durability::DurableReceipt>, String>,
) -> Result<(), String> {
    let (rows, next) = next_rows(doc, coverages)?;
    let receipts = crate::durability::encode_all(&receipts(&rows)?, &rows)?;
    crate::route_maps::write_raw(
        doc,
        &[(LAYOUT, &next), (crate::durability::LAYOUT, &receipts)],
    )?;
    Ok(())
}
/// Decoded coverage rows and their raw encoded values, by route.
type CoverageRows = (BTreeMap<String, Coverage>, BTreeMap<String, Vec<u8>>);
fn next_rows(doc: &AutoCommit, coverages: Vec<Coverage>) -> Result<CoverageRows, String> {
    let mut rows = entries(doc)?;
    let mut incoming = BTreeSet::new();
    for coverage in coverages {
        let route = route_key(&coverage.app, &coverage.record);
        if !incoming.insert(route.clone()) {
            return Err("duplicate checkpoint coverage route in batch".into());
        }
        rows.insert(route, coverage);
    }
    let next = rows
        .iter()
        .map(|(key, row)| Ok((key.clone(), encode_route(key, row)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    Ok((rows, next))
}
pub(crate) fn put_all(doc: &mut AutoCommit, coverages: Vec<Coverage>) -> Result<(), String> {
    // Only the incoming routes are read and written: a record's coverage costs the same
    // however many records the workspace covers.
    let mut next = BTreeMap::new();
    for coverage in coverages {
        let route = route_key(&coverage.app, &coverage.record);
        let bytes = encode_route(&route, &coverage)?;
        if next.insert(route, bytes).is_some() {
            return Err("duplicate checkpoint coverage route in batch".into());
        }
    }
    if next.is_empty() {
        return Ok(());
    }
    // A durable receipt stored as "the route's current coverage" must keep
    // naming the coverage it was issued for: pin it in full, in the same
    // change, before that route's coverage changes.
    let pinned = crate::durability::pin_before_coverage_change(doc, &next)?;
    crate::route_maps::put_routes(doc, LAYOUT, &next)?;
    crate::route_maps::put_routes(doc, crate::durability::LAYOUT, &pinned)?;
    Ok(())
}
/// Check that `after` never regresses a coverage row of `before`.
pub fn monotonic(before: Option<&AutoCommit>, after: &AutoCommit) -> Result<(), String> {
    monotonic_of(before, after, None)
}
/// [`monotonic`] of the rows of `routes` alone, the routes a batch wrote, or of every row when
/// it does not name them: a record's coverage costs the same however many records are covered.
pub(crate) fn monotonic_of(
    before: Option<&AutoCommit>,
    after: &AutoCommit,
    routes: Option<&BTreeSet<String>>,
) -> Result<(), String> {
    let (old, new) = match routes {
        None => (
            before.map(entries).transpose()?.unwrap_or_default(),
            entries(after)?,
        ),
        Some(routes) => (rows_of(before, routes)?, rows_of(Some(after), routes)?),
    };
    for (key, prior) in old {
        let next = new
            .get(&key)
            .ok_or("checkpoint coverage cannot be erased")?;
        if next.sequence < prior.sequence
            || next.author != prior.author
            || next.workspace != prior.workspace
            || next.app != prior.app
            || next.record != prior.record
            || next
                .watermarks
                .iter()
                .any(|(key, value)| key.len() != 64 || *value == 0)
            || prior
                .watermarks
                .iter()
                .any(|(author, seq)| next.watermarks.get(author).copied().unwrap_or(0) < *seq)
        {
            return Err("checkpoint coverage regression".into());
        }
        if next.sequence == prior.sequence && *next != prior {
            return Err("checkpoint coverage changed without a new sequence".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use automerge::transaction::Transactable as _;

    #[test]
    fn duplicate_batch_routes_leave_governance_unchanged() {
        let coverage = Coverage {
            workspace: "workspace".into(),
            app: "app".into(),
            record: "record".into(),
            payload_hash: [1; 32],
            heads: vec!["head".into()],
            author: [2; 32],
            sequence: 1,
            watermarks: BTreeMap::new(),
        };
        // A workspace document as its founding leaves it: the coverage map
        // exists before any route is written.
        let mut doc = AutoCommit::new();
        doc.put_object(automerge::ROOT, FIELD_V2, automerge::ObjType::Map)
            .unwrap();
        put(&mut doc, coverage.clone()).unwrap();
        let heads = doc.get_heads();
        let rows = entries(&doc).unwrap();
        let mut next = coverage;
        next.sequence = 2;
        assert!(
            put_all(&mut doc, vec![next.clone(), next])
                .unwrap_err()
                .contains("duplicate")
        );
        assert_eq!(doc.get_heads(), heads);
        assert_eq!(entries(&doc).unwrap(), rows);
    }
}
