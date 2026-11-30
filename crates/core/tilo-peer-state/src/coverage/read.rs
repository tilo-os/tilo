//! The checkpoint coverage check.
use crate::workspace::read::{ReadError, Selection, WorkspaceRead, WorkspaceValue};
use std::collections::BTreeMap;

/// One per-route value (`super::FIELD_V2`).
fn decode_row(bytes: &[u8]) -> Result<super::RouteValue, postcard::Error> {
    match super::decode_value(bytes) {
        Ok(value) => Ok(value),
        Err(_) => tilo_failure::ignored!(
            "the fallback's error is the row's error, returned to the caller",
            postcard::from_bytes(bytes)
        ),
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CoverageMatchError {
    Decode(postcard::Error),
    NoMatch,
}
/// How a stored checkpoint stands against its route's coverage.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Listed {
    /// No coverage or no checkpoint to compare, or the checkpoint is the
    /// covered one.
    Current,
    /// The coverage names a checkpoint the document has not admitted yet:
    /// coverage and checkpoint arrive as separate frames.
    Arriving,
}
/// Check a stored checkpoint against its route's coverage row, if
/// any. A checkpoint older than coverage whose body the document has not
/// admitted (`covered`, per hex author) is arriving; one that differs from
/// coverage it already admitted is refused.
pub(crate) fn coverage_snapshot_matches(
    workspace: Option<&impl WorkspaceRead>,
    (app, record): (&str, &str),
    covered: &BTreeMap<String, u64>,
    snapshot: Option<&[u8]>,
) -> Result<Listed, CoverageMatchError> {
    let (Some(snapshot), Some(workspace)) = (snapshot, workspace) else {
        return Ok(Listed::Current);
    };
    let mut hosted = Listed::Current;
    let mut resolve = |row: &[u8]| -> Result<(), CoverageMatchError> {
        hosted = row_matches(row, covered, snapshot)?;
        Ok(())
    };
    // The route's own entry, looked up by its key: a walk of every route's key to find it made
    // a start that checks each record's checkpoint cost the square of the records.
    let key = super::route_key(app, record);
    let v2 = workspace.visit_property(
        &automerge::ROOT,
        super::FIELD_V2,
        Selection::Winner,
        |value| {
            let WorkspaceValue::Object { object, .. } = value else {
                return Ok(());
            };
            let inner = workspace.visit_property(&object, &key, Selection::Winner, |entry| {
                let WorkspaceValue::Bytes(bytes) = entry else {
                    return Ok(());
                };
                resolve(bytes)
            });
            match inner {
                Ok(_) | Err(ReadError::Malformed) => Ok(()),
                Err(ReadError::Visitor(error)) => Err(error),
            }
        },
    );
    match v2 {
        Ok(_) | Err(ReadError::Malformed) => Ok(hosted),
        Err(ReadError::Visitor(error)) => Err(error),
    }
}

/// How `snapshot` stands against the coverage row stored as `row`.
fn row_matches(
    row: &[u8],
    covered: &BTreeMap<String, u64>,
    snapshot: &[u8],
) -> Result<Listed, CoverageMatchError> {
    let row = decode_row(row).map_err(CoverageMatchError::Decode)?;
    if crate::document::snapshot_hash(snapshot).is_ok_and(|hash| hash == row.payload_hash()) {
        Ok(Listed::Current)
    } else if row.admitted_in(covered) {
        Err(CoverageMatchError::NoMatch)
    } else {
        Ok(Listed::Arriving)
    }
}

/// Every coverage row `workspace` holds as bytes, by its route's key, read in one walk: what
/// [`coverage_snapshot_matches`] reads one route of, for a caller that checks every record.
pub(crate) struct CoverageRows(BTreeMap<String, Vec<u8>>);

impl CoverageRows {
    pub(crate) fn of(workspace: Option<&automerge::AutoCommit>) -> Self {
        use automerge::{ObjType, ReadDoc as _, ScalarValueRef, Value, ValueRef};
        let rows = workspace.and_then(|doc| match doc.get(automerge::ROOT, super::FIELD_V2) {
            Ok(Some((Value::Object(ObjType::Map), object))) => Some(
                doc.map_range(&object, ..)
                    .filter_map(|item| match item.value {
                        ValueRef::Scalar(ScalarValueRef::Bytes(bytes)) => {
                            Some((item.key.into_owned(), bytes.into_owned()))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        });
        Self(rows.unwrap_or_default())
    }

    /// [`coverage_snapshot_matches`] for the route of `app` and `record`.
    pub(crate) fn matches(
        &self,
        (app, record): (&str, &str),
        covered: &BTreeMap<String, u64>,
        snapshot: Option<&[u8]>,
    ) -> Result<Listed, CoverageMatchError> {
        match (snapshot, self.0.get(&super::route_key(app, record))) {
            (Some(snapshot), Some(row)) => row_matches(row, covered, snapshot),
            _ => Ok(Listed::Current),
        }
    }
}

#[cfg(test)]
mod tests;
