//! The files a template writes beside its code: the headless drive that
//! proves it, its source catalog and its committed surface.

use crate::AppSpec;

pub(crate) fn headless_actions(_spec: &AppSpec) -> String {
    String::from(
        "[\n  {\"perform\": {\"target\": \"name-input\", \"action\": \"set_value\", \"value\": \"Ada\"}},\n  {\"perform\": {\"target\": \"name-input\", \"action\": \"focus\"}},\n  {\"expect\": {\"target\": \"name-input\", \"role\": \"text_input\", \"value\": \"Ada\", \"focused\": true}},\n  {\"expect\": {\"target\": \"greeting\", \"role\": \"static_text\", \"name_contains\": \"Ada\"}}\n]\n",
    )
}

/// The starter's source catalog, keyed under the app's own id.
pub(crate) fn app_catalog(spec: &AppSpec) -> String {
    // The templates key their history messages `generated-…`, as they name
    // their kinds `generated.…`; the history looks them up under the app.
    // The words of their actions, after `## Actions`, are keyed by kind, so
    // they move with the kind to the app's whole id.
    let history = format!("{}-", tilo_history::app_prefix(&spec.app_id));
    let actions = format!("{}-", spec.app_id.replace(['.', '_', ':'], "-"));
    let mut prefix = &history;
    let catalog: String = spec
        .template
        .catalog()
        .lines()
        .map(|line| {
            if line.starts_with("## Actions") {
                prefix = &actions;
            }
            line.strip_prefix("generated-")
                .map_or_else(|| format!("{line}\n"), |rest| format!("{prefix}{rest}\n"))
        })
        .collect();
    catalog
}

/// The app's committed public surface: what `tilolang surface` writes for the starter's code,
/// under the app's own resource kind.
pub(crate) fn app_surface(spec: &AppSpec) -> String {
    spec.template
        .surface()
        .replace("kind = \"generated.", &format!("kind = \"{}.", spec.app_id))
}
