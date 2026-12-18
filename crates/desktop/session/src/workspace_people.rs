//! The People tab of the workspace settings on every host: who shares the workspace, their roles,
//! and what the viewer may change of them. What the members are is the host's to say — the shell
//! reads its workspace's policy, a page asks the workspace's host — and the tab is built here, once,
//! from them.

use tilo_action_policy::Role;
use tilo_device_surfaces::workspace_settings as sheet;
use tilo_session_core::desktop::i18n::t;
use tilo_session_core::desktop::workspace_settings as domain;
use tilo_session_core::desktop::workspace_settings::people::PeopleContent;

/// The People tab as `content` (the workspace's members, in the viewer's words) shows it.
#[must_use]
pub fn tab(content: PeopleContent) -> sheet::PeoplePane {
    let custom_roles: Vec<sheet::RoleChoice> = content
        .custom_roles
        .into_iter()
        .map(|(key, label)| sheet::RoleChoice {
            key,
            label,
            allows: String::new(),
        })
        .collect();
    sheet::PeoplePane {
        count: content.count,
        status: content.status,
        header: content.header,
        you_tag: content.you_tag,
        remove: content.remove,
        people: content
            .people
            .into_iter()
            .map(|entry| member(entry, &custom_roles))
            .collect(),
        roles: Role::ALL
            .into_iter()
            .filter(|role| Role::Editor.includes(*role))
            .map(|role| sheet::RoleChoice {
                key: role.key().to_owned(),
                label: domain::role_label(role),
                allows: domain::role_capability_preview(role),
            })
            .collect(),
        custom_roles,
        role_editor: sheet::RoleEditor {
            manage: content.manage_roles,
            title: t("workspace-settings-custom-roles"),
            create: t("workspace-settings-create-role"),
            name: t("workspace-settings-role-name"),
            rename: t("workspace-settings-rename-role"),
            save: t("workspace-settings-save-role"),
            remove_decision: sheet::Decision {
                title: t("workspace-settings-delete-role"),
                description: t("workspace-settings-delete-role-detail"),
                keep: t("workspace-settings-keep-role"),
                review: String::new(),
                confirm: t("workspace-settings-delete-role-confirm"),
            },
        },
        empty: sheet::Empty {
            title: content.empty.0,
            detail: content.empty.1,
        },
        note: content.note,
        holders_header: content.holders_header,
        holders: content
            .holders
            .into_iter()
            .map(|holder| sheet::Holder {
                name: holder.name,
                can_read: holder.can_read,
            })
            .collect(),
        remove_decision: sheet::Decision {
            title: t("workspace-settings-remove-sheet-title"),
            description: t("workspace-settings-remove-sheet-description"),
            keep: t("workspace-settings-keep-access"),
            review: t("workspace-settings-review-activity"),
            confirm: t("workspace-settings-remove-person"),
        },
        may_transfer: content.may_transfer,
        transfer: t("workspace-settings-transfer"),
        transfer_decision: sheet::Decision {
            title: t("workspace-settings-transfer-sheet-title"),
            description: t("workspace-settings-transfer-sheet-description"),
            keep: t("workspace-settings-keep-workspace"),
            review: String::new(),
            confirm: t("workspace-settings-transfer-confirm"),
        },
    }
}

/// One member's row, their custom roles named among `custom_roles`.
fn member(entry: domain::people::Person, custom_roles: &[sheet::RoleChoice]) -> sheet::Member {
    sheet::Member {
        // Under the name: the parts of the workspace their role is over, when it is not
        // all of it, then their custom roles, then their extra permissions.
        details: entry
            .scope
            .as_deref()
            .into_iter()
            .chain(
                custom_roles
                    .iter()
                    .filter(|role| entry.additional_roles.contains(&role.key))
                    .map(|role| role.label.as_str()),
            )
            .chain(entry.extra.as_deref())
            .collect::<Vec<_>>()
            .join(", "),
        key: entry.user,
        name: entry.name,
        you: entry.you,
        role: entry.role,
        role_key: Some(entry.role_key),
        additional_roles: entry.additional_roles,
        offers: match entry.offers {
            domain::people::Offers::Nothing => sheet::Offers::Nothing,
            domain::people::Offers::Role => sheet::Offers::Role,
            domain::people::Offers::RoleAndRemove => sheet::Offers::RoleAndRemove,
        },
        can_manage: entry.can_manage,
    }
}

/// The holders a workspace's keeper answered for, in the People tab's terms.
#[must_use]
pub fn holders(
    holders: &[tilo_server_protocol::workspaces::WorkspaceHolder],
) -> Vec<domain::people::MemberHolder> {
    holders
        .iter()
        .map(|holder| domain::people::MemberHolder {
            device: holder.device.clone(),
            name: holder.label.clone(),
            reads: holder.reads,
            cloud: holder.cloud,
        })
        .collect()
}

/// One tab's name in the strip, and the shorter one a narrow sheet uses.
#[must_use]
pub fn tab_label(tab: sheet::Tab) -> sheet::TabLabel {
    let (label, short) = match tab {
        sheet::Tab::General => (
            "workspace-settings-tab-general",
            "workspace-settings-tab-general",
        ),
        sheet::Tab::People => (
            "workspace-settings-tab-people",
            "workspace-settings-tab-people",
        ),
        sheet::Tab::Agents => (
            "workspace-settings-tab-agents",
            "workspace-settings-tab-agents",
        ),
        sheet::Tab::Permissions => (
            "workspace-settings-tab-privacy-security",
            "workspace-settings-tab-privacy",
        ),
        sheet::Tab::Apps => (
            "workspace-settings-tab-apps-files",
            "workspace-settings-tab-apps",
        ),
        sheet::Tab::Emoji => (
            "workspace-settings-tab-emoji",
            "workspace-settings-tab-emoji",
        ),
    };
    sheet::TabLabel {
        tab,
        key: tab.key().to_owned(),
        label: t(label),
        short: t(short),
    }
}

/// What the person is in the workspace, as the sheet says under its name.
#[must_use]
pub fn role_line(role: Option<Role>) -> String {
    role.map_or_else(|| t("workspace-settings-role-guest"), domain::role_label)
}

/// The note the sheet shows when the workspace refused a change: the workspace's own reason.
#[must_use]
pub fn refusal(reason: &str) -> sheet::Refusal {
    sheet::Refusal {
        title: t("workspace-settings-refused"),
        detail: Some(reason.to_owned()),
        done: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_server_protocol::workspaces::WorkspaceHolder;

    /// A workspace's holders reach the People tab as what each is called and
    /// what it can read: a page and the session's own sheet say them alike.
    #[test]
    fn holders_keep_their_names_and_what_each_can_read() {
        let holder = |label: &str, reads: bool, cloud: bool| WorkspaceHolder {
            device: label.to_owned(),
            person: "person".to_owned(),
            label: label.to_owned(),
            reads,
            cloud,
        };
        let listed = holders(&[
            holder("Kitchen NAS", true, false),
            holder("tilo.sh", true, true),
            holder("Backup box", false, false),
        ]);
        assert_eq!(
            listed,
            [
                domain::people::MemberHolder {
                    device: "Kitchen NAS".to_owned(),
                    name: "Kitchen NAS".to_owned(),
                    reads: true,
                    cloud: false,
                },
                domain::people::MemberHolder {
                    device: "tilo.sh".to_owned(),
                    name: "tilo.sh".to_owned(),
                    reads: true,
                    cloud: true,
                },
                domain::people::MemberHolder {
                    device: "Backup box".to_owned(),
                    name: "Backup box".to_owned(),
                    reads: false,
                    cloud: false,
                },
            ]
        );
    }
}
