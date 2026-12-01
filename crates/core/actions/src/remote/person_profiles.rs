//! Assistant profiles and workspace bindings contract (`so.tilo.assistant` / `assistant.profiles`).

remote_target!(tilo_app_id::apps::ASSISTANT, "assistant.profiles");

pub const LIST: &str = "list";
pub const SWITCH_WORKSPACE: &str = "switch-workspace";
pub const CREATE: &str = "create";
pub const ASSIGN: &str = "assign";
pub const RENAME: &str = "rename";
pub const DELETE: &str = "delete";

pub const DEFAULT_PROFILE_ID: &str = "default";
pub const DEFAULT_PROFILE_NAME: &str = "Default";
pub const MAX_PROFILES: usize = 32;
pub const MAX_NAME_BYTES: usize = 80;
pub const MAX_ID_BYTES: usize = 64;

#[must_use]
pub fn is_valid_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

wire_structs! {
    camel ProfileSummary {
        id: String, name: String, is_default: bool, created_at_ms: i64, workspace_count: usize,
    }
    camel WorkspaceOption {
        id: String, name: String, is_own: bool, is_current: bool,
        profile_id: String, profile_name: String,
    }
    camel ProfilesView {
        current_workspace: String,
        active_profile: ProfileSummary,
        profiles: Vec<ProfileSummary>,
        workspaces: Vec<WorkspaceOption>,
    }
    camel_strict_raw SwitchWorkspace {
        workspace: String,
        #[serde(default = "crate::remote::wire::default_true")]
        keep_profile: bool,
        @opt language: Option<String>,
    }
    camel_strict CreateProfile { name: String, @opt workspace: Option<String>, @opt language: Option<String> }
    camel_strict AssignProfile { profile: String, @opt workspace: Option<String>, @opt language: Option<String> }
    camel_strict RenameProfile { profile: String, name: String, @opt language: Option<String> }
    camel_strict DeleteProfile { profile: String, @opt language: Option<String> }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;
    use crate::api::ActionAddress;
    use serde_json::json;

    #[test]
    fn targets_profile_ids_and_wire_types_round_trip() {
        assert_eq!(
            target(LIST).address,
            ActionAddress::new("assistant.profiles", "list")
        );
        assert!(is_valid_profile_id(DEFAULT_PROFILE_ID) && is_valid_profile_id("p_0123456789ab"));
        assert!(
            !is_valid_profile_id("")
                && !is_valid_profile_id("BadCase")
                && !is_valid_profile_id(&"a".repeat(MAX_ID_BYTES + 1))
        );

        let def = ProfileSummary {
            id: DEFAULT_PROFILE_ID.into(),
            name: DEFAULT_PROFILE_NAME.into(),
            is_default: true,
            created_at_ms: 0,
            workspace_count: 1,
        };
        let view = ProfilesView {
            current_workspace: "ws-1".into(),
            active_profile: def.clone(),
            profiles: vec![def],
            workspaces: vec![WorkspaceOption {
                id: "ws-1".into(),
                name: "Home".into(),
                is_own: true,
                is_current: true,
                profile_id: DEFAULT_PROFILE_ID.into(),
                profile_name: DEFAULT_PROFILE_NAME.into(),
            }],
        };
        let encoded = serde_json::to_value(&view).unwrap();
        assert_eq!(encoded["currentWorkspace"], "ws-1");
        assert_eq!(
            serde_json::from_value::<ProfilesView>(encoded).unwrap(),
            view
        );

        let switch: SwitchWorkspace =
            serde_json::from_value(json!({ "workspace": "ws-2" })).unwrap();
        assert!(switch.keep_profile && switch.language.is_none());
        assert!(
            serde_json::from_value::<SwitchWorkspace>(
                json!({ "workspace": "ws-2", "extra": true })
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<CreateProfile>(json!({ "name": "Work", "unknown": 1 }))
                .is_err()
        );
    }
}
