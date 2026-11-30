//! Catalogue rows for `tilo.activity / workspace.activity`.

use tilo_actions::ActionKind::Read;
use tilo_actions::ParamType::{Boolean, Integer};
use tilo_actions::remote::{Caller, CatalogueRow, workspace_activity};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::workspaces::actions::Publisher;

use super::follows::{Param, opt, verb_row};
use crate::PersonServices;
use crate::activity;
use crate::person_caller::CallerAuth;

pub(super) const ACTIVITY: Publisher = Publisher {
    provider: workspace_activity::PROVIDER,
    kind: workspace_activity::RESOURCE,
};

const SUMMARY_PARAMS: [Param; 2] = [
    opt(
        "leftAtMs",
        Integer,
        "Optional start of the away window in Unix milliseconds.",
    ),
    opt(
        "backAtMs",
        Integer,
        "Optional end of the away window in Unix milliseconds.",
    ),
];
const EXPLAIN_PARAMS: [Param; 2] = [
    opt(
        "limit",
        Integer,
        "Maximum recent notices to include (1..=30, default 10).",
    ),
    opt(
        "includePersonal",
        Boolean,
        "Include the calling person's own held look-round drops.",
    ),
];

const VERBS: [(&str, &str, &str, &[Param]); 3] = [
    (
        activity::SUMMARY,
        "Read workspace activity summary",
        "Derive whether the calling person is clear or has open questions, waiting notices, or tasks needing attention, with explicit source freshness and away stretch items.",
        &SUMMARY_PARAMS,
    ),
    (
        workspace_activity::EXPLAIN,
        "Explain recent activity decisions",
        "Explain recent notices in this workspace alongside the calling person's rule revision, quiet-window status, shared workspace standards, and optional personal held drops.",
        &EXPLAIN_PARAMS,
    ),
    (
        workspace_activity::AMBIENT,
        "Read ambient workspace activity",
        "Opt-in summary of shared workspace activity (active members, task counts, shared workspace standards) carrying zero personal facts.",
        &[],
    ),
];

#[must_use]
pub(crate) fn agent_rows() -> Vec<CatalogueRow> {
    VERBS
        .iter()
        .map(|&(id, label, description, params)| {
            let mut row = verb_row(
                &(id, label, Read, params),
                ACTIVITY,
                workspace_activity::RESOURCE,
                "Workspace activity",
            );
            if let Some(action) = &mut row.action {
                action.description = Some(description.to_owned());
            }
            row
        })
        .collect()
}

impl PersonServices {
    pub(crate) async fn activity_catalogue_rows(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        let Ok(resolved) = self
            .resolve_person_caller(workspace_id, caller, auth)
            .await
        else {
            return Vec::new();
        };
        Self::filter_hosted_rows(auth, resolved.caller.workspace(), agent_rows(), |_| true)
    }
}
