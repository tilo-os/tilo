//! Before one-use analysis existed the generation was an integer. Those
//! readers ignore extra keys. Make the spent marker part of the generation
//! itself so that even a metadata-only write by an older host fails closed.
use super::super::{AnalysisRecord, ContextSource};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Fields", into = "Fields")]
pub(in super::super) struct Publication {
    pub(in super::super) generation: u64,
    /// Imported graph rows predate per-device references. Clearing the
    /// last held device must not make its old imports attributable.
    pub(in super::super) isolated_seeds: BTreeSet<ContextSource>,
    pub(in super::super) analysis_once: Option<AnalysisRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields {
    #[serde(default, deserialize_with = "present")]
    generation: Option<Generation>,
    // Earlier decisions sat beside the numeric generation. Never write
    // this encoding back out, even for an unrelated device rename.
    #[serde(default, skip_serializing, deserialize_with = "present")]
    analysis_once: Option<AnalysisRecord>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Generation {
    Original(u64),
    Reviewed {
        number: u64,
        #[serde(rename = "analysisOnce")]
        spent: AnalysisRecord,
        #[serde(
            rename = "isolatedSeeds",
            default,
            skip_serializing_if = "BTreeSet::is_empty"
        )]
        isolated: BTreeSet<ContextSource>,
    },
    // An unspent hold is not a paid attempt. Keep the generation unreadable
    // to writers that would strip its graph isolation on a metadata edit.
    Isolated {
        number: u64,
        #[serde(rename = "isolatedSeeds")]
        isolated: BTreeSet<ContextSource>,
    },
}

impl From<Publication> for Fields {
    fn from(value: Publication) -> Self {
        let number = value.generation;
        let isolated = value.isolated_seeds;
        let generation = match value.analysis_once {
            Some(spent) => Generation::Reviewed {
                number,
                spent,
                isolated,
            },
            None if !isolated.is_empty() => Generation::Isolated { number, isolated },
            None => Generation::Original(number),
        };
        Self {
            generation: Some(generation),
            analysis_once: None,
        }
    }
}

impl TryFrom<Fields> for Publication {
    type Error = &'static str;

    fn try_from(fields: Fields) -> Result<Self, Self::Error> {
        let (generation, analysis_once, isolated_seeds) = match fields.generation {
            Some(Generation::Reviewed {
                number,
                spent,
                isolated,
            }) => {
                if fields.analysis_once.is_some() {
                    return Err("conflicting analysis decisions");
                }
                (number, Some(spent), isolated)
            }
            Some(Generation::Isolated { number, isolated }) => {
                if fields.analysis_once.is_some() || isolated.is_empty() {
                    return Err("invalid device isolation");
                }
                (number, None, isolated)
            }
            Some(Generation::Original(n)) => (n, fields.analysis_once, BTreeSet::new()),
            None => (0, fields.analysis_once, BTreeSet::new()),
        };
        Ok(Self {
            generation,
            isolated_seeds,
            analysis_once,
        })
    }
}

// A missing key predates the feature. An explicit null is malformed.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
