//! Before one-use analysis existed the generation was an integer. Those
//! readers ignore extra keys. Make the spent marker part of the generation
//! itself so that even a metadata-only write by an older host fails closed.
use super::super::AnalysisRecord;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Fields", into = "Fields")]
pub(in super::super) struct Publication {
    pub(in super::super) generation: u64,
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
#[serde(untagged)]
enum Generation {
    Original(u64),
    Reviewed {
        number: u64,
        #[serde(rename = "analysisOnce")]
        spent: AnalysisRecord,
    },
}

impl From<Publication> for Fields {
    fn from(value: Publication) -> Self {
        let number = value.generation;
        let generation = match value.analysis_once {
            Some(spent) => Generation::Reviewed { number, spent },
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
        let (generation, analysis_once) = match fields.generation {
            Some(Generation::Reviewed { number, spent }) => {
                if fields.analysis_once.is_some() {
                    return Err("conflicting analysis decisions");
                }
                (number, Some(spent))
            }
            Some(Generation::Original(n)) => (n, fields.analysis_once),
            None => (0, fields.analysis_once),
        };
        Ok(Self {
            generation,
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
