//! Declarative catalogue verb/param builders for person providers.

use tilo_actions::remote::CatalogueRow;
use tilo_actions::{ActionKind, ActionParam, ParamType};
use tilo_workspace_service::workspaces::actions::{Publisher, Verb};

#[derive(Clone, Copy)]
pub(super) struct Param(
    &'static str,
    ParamType,
    bool,
    &'static str,
    &'static [&'static str],
);

pub(super) type VerbSpec = (&'static str, &'static str, ActionKind, &'static [Param]);

pub(super) const fn req(name: &'static str, ty: ParamType, about: &'static str) -> Param {
    Param(name, ty, true, about, &[])
}

pub(super) const fn opt(name: &'static str, ty: ParamType, about: &'static str) -> Param {
    Param(name, ty, false, about, &[])
}

pub(super) const fn req_choices(
    name: &'static str,
    ty: ParamType,
    about: &'static str,
    choices: &'static [&'static str],
) -> Param {
    Param(name, ty, true, about, choices)
}

pub(super) fn build_params(specs: &[Param]) -> Vec<ActionParam> {
    specs
        .iter()
        .map(|&Param(n, ty, r, about, choices)| {
            let p = if r {
                ActionParam::required(n, ty, about)
            } else {
                ActionParam::optional(n, ty, about)
            };
            if choices.is_empty() {
                p
            } else {
                p.with_choices(choices.iter().copied())
            }
        })
        .collect()
}

pub(super) const fn verb(
    id: &'static str,
    label: &'static str,
    kind: ActionKind,
    params: fn() -> Vec<ActionParam>,
) -> Verb {
    Verb {
        id,
        label,
        check: "",
        kind,
        params,
    }
}

pub(super) fn verb_row(
    &(id, label, kind, params): &VerbSpec,
    publisher: Publisher,
    resource: &str,
    resource_label: &str,
) -> CatalogueRow {
    let mut row = verb(id, label, kind, Vec::new).row(publisher, resource, resource_label);
    if let Some(a) = &mut row.action {
        a.params = build_params(params);
        if matches!(a.contract.result, tilo_actions::ResultSpec::None) {
            a.contract.result = tilo_actions::ResultSpec::Json {
                schema: serde_json::json!({}),
            };
        }
    }
    row
}

pub(super) fn verb_rows(
    verbs: &[VerbSpec],
    publisher: Publisher,
    resource: &str,
    label: &str,
) -> Vec<CatalogueRow> {
    verbs
        .iter()
        .map(|spec| verb_row(spec, publisher, resource, label))
        .collect()
}
