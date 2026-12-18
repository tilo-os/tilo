//! Workspace settings: what the sheet shows of the workspace in front, and what the person's
//! choices there change.

use tilo_session_core::desktop::workspace_settings as domain;

#[cfg(target_os = "linux")]
pub(crate) mod agents;
#[cfg(target_os = "linux")]
mod emoji;
#[cfg(target_os = "linux")]
mod served;
#[cfg(target_os = "linux")]
mod servers;
#[cfg(target_os = "linux")]
mod shell;

#[cfg(target_os = "linux")]
pub use served::{WORKSPACE_SETTINGS, WorkspaceSettingsReading, WorkspaceSettingsState};
#[cfg(target_os = "linux")]
pub(crate) use shell::*;

/// This machine's applications, as the workspace settings name them.
#[derive(Default)]
pub(crate) struct Directory {
    /// What the apps publish, where this device opens any: the catalogue that names their actions
    /// as the sheet asking to allow one does.
    actions: Option<std::rc::Rc<dyn crate::search::AppActions>>,
    /// The workspace whose published actions name what its grants are for.
    workspace: String,
}

impl domain::AppDirectory for Directory {
    fn app_display_name(&self, app_id: &str) -> Option<String> {
        crate::app_names::listed_name(app_id)
    }

    fn action_display_name(&self, app_id: &str, action: &str) -> Option<String> {
        self.actions
            .as_ref()?
            .published(&self.workspace)
            .into_iter()
            .filter(|published| published.app == app_id)
            .flat_map(|published| published.actions)
            .find(|descriptor| descriptor.address.action == action)
            .map(|descriptor| descriptor.action_label)
            .filter(|label| !label.trim().is_empty())
    }

    /// The packages installed on this computer; else, and on a page, which keeps none of its own,
    /// the fleet's apps that run here: on a page those its workspace's server serves it.
    fn installed_apps(&self) -> Vec<String> {
        #[cfg(target_os = "linux")]
        if let Some(lists) = crate::app_icons::app_lists()
            && !lists.named.is_empty()
        {
            return lists.named.iter().map(|app| app.id.clone()).collect();
        }
        let here: &[&str] = if cfg!(target_arch = "wasm32") {
            &["web"]
        } else {
            &["linux", "macos", "tilo-os"]
        };
        tilo_desktop_search::availability::catalog()
            .iter()
            .filter(|app| app.platforms.iter().any(|platform| here.contains(platform)))
            .map(|app| app.id.to_owned())
            .collect()
    }
}

/// The shared document permission controls used by native and hosted settings.
#[must_use]
pub fn document_access_pane(
    mut routes: Vec<(String, String)>,
    rules: Vec<collab_types::DocumentAccessRule>,
    mut recipients: Vec<tilo_device_surfaces::workspace_settings::Choice>,
) -> tilo_device_surfaces::workspace_settings::DocumentAccess {
    use sheet::Choice;
    use tilo_device_surfaces::workspace_settings as sheet;
    use tilo_session_core::desktop::i18n::t;
    routes = routes
        .into_iter()
        .filter_map(|(app, document)| {
            if app.is_empty() {
                Some((app, document))
            } else {
                let document = collab_types::document_access_target(&app, &document)?.to_owned();
                Some((app, document))
            }
        })
        .collect();
    routes.sort();
    routes.dedup();
    let mut by_document = std::collections::BTreeMap::<_, Vec<sheet::Rule>>::new();
    for rule in rules {
        by_document
            .entry((rule.app, rule.document))
            .or_default()
            .push(sheet::Rule {
                who: rule.recipient,
                access: rule.access,
            });
    }
    let documents = routes
        .into_iter()
        .map(|(app, document)| {
            let label = if app.is_empty() {
                if document.is_empty() {
                    t("workspace-settings-access-all-apps")
                } else {
                    let name = crate::app_names::listed_name(&document)
                        .unwrap_or_else(|| document.clone());
                    tilo_session_core::desktop::i18n::t_args(
                        "workspace-settings-access-app-default",
                        &[("app", name.into())],
                    )
                }
            } else {
                let name = crate::app_names::listed_name(&app).unwrap_or_else(|| app.clone());
                if document.is_empty()
                    || (app == fs_protocol::tree::FILES_APP
                        && document == fs_protocol::tree::document_id())
                {
                    name
                } else {
                    format!("{name}: {document}")
                }
            };
            let rules = by_document
                .remove(&(app.clone(), document.clone()))
                .unwrap_or_default();
            sheet::Document {
                app,
                document,
                label,
                rules,
            }
        })
        .collect();
    recipients.insert(
        0,
        Choice {
            key: "everyone".into(),
            label: t("workspace-settings-document-everyone"),
        },
    );
    let levels = [
        ("inherit", "workspace-settings-document-inherit"),
        ("no-access", "workspace-settings-document-no-access"),
        ("view", "workspace-settings-document-view"),
        ("edit", "workspace-settings-document-edit"),
    ]
    .into_iter()
    .map(|(key, label)| Choice {
        key: key.into(),
        label: t(label),
    })
    .collect();
    sheet::DocumentAccess {
        title: t("workspace-settings-document-access"),
        documents,
        recipients,
        levels,
        document_label: t("workspace-settings-document-label"),
        access_label: t("workspace-settings-document-access"),
        empty: t("workspace-settings-document-empty"),
    }
}
