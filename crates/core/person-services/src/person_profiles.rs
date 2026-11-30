//! Per-person assistant profiles and workspace bindings (`so.tilo.assistant` / `assistant.profiles`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::remote::ActionCallError::{self, UnknownAction};
pub use tilo_actions::remote::person_profiles::{
    ASSIGN, AssignProfile, CREATE, CreateProfile, DEFAULT_PROFILE_ID, DEFAULT_PROFILE_NAME, DELETE,
    DeleteProfile, LIST, MAX_ID_BYTES, MAX_NAME_BYTES, MAX_PROFILES, PROVIDER, ProfileSummary,
    ProfilesView, RENAME, RESOURCE, RenameProfile, SWITCH_WORKSPACE, SwitchWorkspace,
    WorkspaceOption, is_valid_profile_id, target,
};
use tilo_actions::remote::{Caller, InvokeRequest};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCert;

use crate::PersonServices;
use crate::person_doc_store::{PersonJsonCache, short_id};
use crate::person_settings::{answer, argument};

pub const KIND: &str = RESOURCE;
const MAX_PROFILES_STORE_BYTES: u64 = 256 * 1024;

fn localized(language: Option<&str>, key: &str) -> String {
    tilo_workspace_service::i18n::message(language, key, &tilo_history::FluentArgs::new())
}

fn validate_name(raw: &str, lang: Option<&str>) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        Err(localized(lang, "profile-name-empty"))
    } else if t.len() > MAX_NAME_BYTES {
        Err(localized(lang, "profile-name-too-long"))
    } else if t.chars().any(char::is_control) {
        Err(localized(lang, "profile-name-single-line"))
    } else {
        Ok(t.to_owned())
    }
}

const fn refused(reason: String) -> ActionCallError {
    ActionCallError::Refused { reason }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileRecord {
    name: String,
    created_at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesDoc {
    #[serde(default)]
    profiles: BTreeMap<String, ProfileRecord>,
    #[serde(default)]
    bindings: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_workspace: Option<String>,
}

impl ProfilesDoc {
    #[must_use]
    pub fn explicit_profile(&self, workspace: &str) -> Option<&str> {
        self.bindings
            .get(workspace)
            .map(String::as_str)
            .filter(|id| *id == DEFAULT_PROFILE_ID || self.profiles.contains_key(*id))
    }

    #[must_use]
    pub fn effective_profile_id(&self, workspace: &str) -> String {
        self.explicit_profile(workspace)
            .unwrap_or(DEFAULT_PROFILE_ID)
            .to_owned()
    }

    #[must_use]
    pub fn profile_name(&self, profile_id: &str) -> String {
        if profile_id == DEFAULT_PROFILE_ID {
            DEFAULT_PROFILE_NAME.to_owned()
        } else {
            self.profiles
                .get(profile_id)
                .map_or_else(|| DEFAULT_PROFILE_NAME.to_owned(), |p| p.name.clone())
        }
    }

    #[must_use]
    pub fn summary_for(&self, profile_id: &str, workspaces: &[WorkspaceOption]) -> ProfileSummary {
        let workspace_count = workspaces
            .iter()
            .filter(|w| w.profile_id == profile_id)
            .count();
        if profile_id == DEFAULT_PROFILE_ID {
            ProfileSummary {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: DEFAULT_PROFILE_NAME.to_owned(),
                is_default: true,
                created_at_ms: 0,
                workspace_count,
            }
        } else if let Some(rec) = self.profiles.get(profile_id) {
            ProfileSummary {
                id: profile_id.to_owned(),
                name: rec.name.clone(),
                is_default: false,
                created_at_ms: rec.created_at_ms,
                workspace_count,
            }
        } else {
            self.summary_for(DEFAULT_PROFILE_ID, workspaces)
        }
    }

    #[must_use]
    pub fn all_summaries(&self, workspaces: &[WorkspaceOption]) -> Vec<ProfileSummary> {
        let mut out = vec![self.summary_for(DEFAULT_PROFILE_ID, workspaces)];
        let mut custom: Vec<ProfileSummary> = self
            .profiles
            .keys()
            .map(|id| self.summary_for(id, workspaces))
            .collect();
        custom.sort_by(|a, b| {
            a.created_at_ms
                .cmp(&b.created_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        out.extend(custom);
        out
    }

    fn ensure_exists(&self, profile: &str, lang: Option<&str>) -> Result<(), String> {
        self.profiles
            .contains_key(profile)
            .then_some(())
            .ok_or_else(|| localized(lang, "profile-not-found"))
    }
}

pub(crate) type ProfileCache = PersonJsonCache<ProfilesDoc>;

impl PersonServices {
    fn profiles_store_path(&self, person: &[u8; 32]) -> PathBuf {
        self.person_settings_root(person)
            .join("assistant")
            .join("profiles.json")
    }

    fn cached_profiles(&self, person: &[u8; 32]) -> ProfilesDoc {
        self.inner.profiles.read_or_load(
            person,
            &self.profiles_store_path(person),
            MAX_PROFILES_STORE_BYTES,
            "profiles",
        )
    }

    fn change_profiles<R>(
        &self,
        person: &[u8; 32],
        lang: Option<&str>,
        change: impl FnOnce(&mut ProfilesDoc) -> Result<R, String>,
    ) -> Result<(R, ProfilesDoc), String> {
        let path = self.profiles_store_path(person);
        let too_large = localized(lang, "profile-store-too-large");
        let (res, doc, _) = self.inner.profiles.mutate(
            person,
            &path,
            MAX_PROFILES_STORE_BYTES,
            ("profiles", &too_large),
            |doc| Ok((change(doc)?, true)),
        )?;
        Ok((res, doc))
    }

    fn notify_profile_change(&self) {
        self.person_settings_changed();
        self.notify_day_changed();
    }

    #[must_use]
    pub fn profile_id_for_workspace(&self, person: &[u8; 32], workspace: &str) -> String {
        self.cached_profiles(person).effective_profile_id(workspace)
    }

    #[must_use]
    pub fn profile_for_workspace(&self, person: &[u8; 32], workspace: &str) -> ProfileSummary {
        let cached = self.cached_profiles(person);
        cached.summary_for(&cached.effective_profile_id(workspace), &[])
    }

    pub async fn profiles_view(&self, device: &DeviceCert, current_ws: &str) -> ProfilesView {
        let person = device.user_public_key;
        let cached = self.cached_profiles(&person);
        let workspaces: Vec<WorkspaceOption> = self
            .listed_workspaces(device, None)
            .await
            .into_iter()
            .map(|e| {
                let profile_id = cached.effective_profile_id(&e.workspace);
                let profile_name = cached.profile_name(&profile_id);
                let (is_own, is_current) = (
                    self.owns_for_person(&person, &e.workspace),
                    e.workspace == current_ws,
                );
                WorkspaceOption {
                    id: e.workspace,
                    name: e.name,
                    is_own,
                    is_current,
                    profile_id,
                    profile_name,
                }
            })
            .collect();
        let active_id = cached.effective_profile_id(current_ws);
        ProfilesView {
            current_workspace: current_ws.to_owned(),
            active_profile: cached.summary_for(&active_id, &workspaces),
            profiles: cached.all_summaries(&workspaces),
            workspaces,
        }
    }

    async fn verify_accessible_workspace(
        &self,
        device: &DeviceCert,
        workspace: &str,
        lang: Option<&str>,
    ) -> Result<String, ActionCallError> {
        let canonical = WorkspaceId::parse(workspace.trim())
            .map(|id| id.to_string())
            .ok_or_else(|| refused(localized(lang, "profile-workspace-invalid")))?;
        self.listed_workspaces(device, Some(&canonical))
            .await
            .iter()
            .any(|e| e.workspace == canonical)
            .then_some(canonical)
            .ok_or_else(|| refused(localized(lang, "profile-workspace-not-member")))
    }

    async fn target_workspace(
        &self,
        device: &DeviceCert,
        explicit: Option<&str>,
        current: &str,
        lang: Option<&str>,
    ) -> Result<String, ActionCallError> {
        match explicit {
            Some(ws) => self.verify_accessible_workspace(device, ws, lang).await,
            None => Ok(current.to_owned()),
        }
    }

    async fn switch_workspace_action(
        &self,
        person: &[u8; 32],
        device: &DeviceCert,
        current_ws: &str,
        arg: SwitchWorkspace,
    ) -> Result<String, ActionCallError> {
        let lang = arg.language.as_deref();
        let target = self
            .verify_accessible_workspace(device, &arg.workspace, lang)
            .await?;
        let cached = self.cached_profiles(person);
        let src_p = cached.effective_profile_id(current_ws);
        let bind_target = arg.keep_profile && cached.explicit_profile(&target).is_none();
        let bind_cur = cached.explicit_profile(current_ws).is_none();
        let (tc, cc) = (target.clone(), current_ws.to_owned());
        self.change_profiles(person, lang, move |doc| {
            if bind_cur {
                doc.bindings.insert(cc, src_p.clone());
            }
            if bind_target {
                doc.bindings.insert(tc.clone(), src_p);
            }
            doc.active_workspace = Some(tc);
            Ok(())
        })
        .map_err(refused)?;
        self.notify_profile_change();
        Ok(target)
    }

    async fn create_profile_action(
        &self,
        person: &[u8; 32],
        device: &DeviceCert,
        current_ws: &str,
        arg: CreateProfile,
    ) -> Result<(), ActionCallError> {
        let lang = arg.language.as_deref();
        let name = validate_name(&arg.name, lang).map_err(refused)?;
        let target = self
            .target_workspace(device, arg.workspace.as_deref(), current_ws, lang)
            .await?;
        let new_id = short_id("p_", 12);
        let now_ms = tilo_clock::unix_now_ms_i64();
        let (id_c, target_c) = (new_id.clone(), target.clone());
        self.change_profiles(person, lang, move |doc| {
            if doc.profiles.len() >= MAX_PROFILES {
                return Err(localized(lang, "profile-limit-reached"));
            }
            doc.profiles.insert(
                id_c.clone(),
                ProfileRecord {
                    name,
                    created_at_ms: now_ms,
                },
            );
            doc.bindings.insert(target_c, id_c);
            Ok(())
        })
        .map_err(refused)?;
        if let Err(error) = self.seed_profile_day(person, &new_id, Some(&target)).await {
            tracing::warn!(%error, "profiles: failed to seed day document for new profile");
        }
        self.notify_profile_change();
        Ok(())
    }

    async fn assign_profile_action(
        &self,
        person: &[u8; 32],
        device: &DeviceCert,
        current_ws: &str,
        arg: AssignProfile,
    ) -> Result<(), ActionCallError> {
        let lang = arg.language.as_deref();
        if !is_valid_profile_id(&arg.profile) {
            return Err(refused(localized(lang, "profile-id-invalid")));
        }
        let target = self
            .target_workspace(device, arg.workspace.as_deref(), current_ws, lang)
            .await?;
        let (profile, target_c) = (arg.profile, target);
        self.change_profiles(person, lang, move |doc| {
            if profile != DEFAULT_PROFILE_ID {
                doc.ensure_exists(&profile, lang)?;
            }
            doc.bindings.insert(target_c, profile);
            Ok(())
        })
        .map_err(refused)?;
        self.notify_profile_change();
        Ok(())
    }

    pub(crate) async fn person_profiles_invoke(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        if request.target.provider != PROVIDER || request.target.address.resource != RESOURCE {
            return Err(UnknownAction);
        }
        let device = Self::require_person_device(caller, certificate, workspace_id)?;
        let (person, current_ws) = (device.person, device.workspace.to_string());
        let result_ws = match request.target.address.action.as_str() {
            LIST => current_ws,
            SWITCH_WORKSPACE => {
                self.switch_workspace_action(
                    &person,
                    device.certificate,
                    &current_ws,
                    argument(request, "a workspace to switch to")?,
                )
                .await?
            }
            CREATE => {
                self.create_profile_action(
                    &person,
                    device.certificate,
                    &current_ws,
                    argument(request, "a name for the new profile")?,
                )
                .await?;
                current_ws
            }
            ASSIGN => {
                self.assign_profile_action(
                    &person,
                    device.certificate,
                    &current_ws,
                    argument(request, "a profile to assign")?,
                )
                .await?;
                current_ws
            }
            RENAME => {
                let arg: RenameProfile = argument(request, "a profile and its new name")?;
                let lang = arg.language.as_deref();
                if arg.profile == DEFAULT_PROFILE_ID {
                    return Err(refused(localized(lang, "profile-default-cannot-rename")));
                }
                let name = validate_name(&arg.name, lang).map_err(refused)?;
                let profile = arg.profile;
                self.change_profiles(&person, lang, move |doc| {
                    doc.ensure_exists(&profile, lang)?;
                    if let Some(rec) = doc.profiles.get_mut(&profile) {
                        rec.name = name;
                    }
                    Ok(())
                })
                .map_err(refused)?;
                current_ws
            }
            DELETE => {
                let arg: DeleteProfile = argument(request, "a profile to remove")?;
                let lang = arg.language.as_deref();
                if arg.profile == DEFAULT_PROFILE_ID {
                    return Err(refused(localized(lang, "profile-default-cannot-delete")));
                }
                let profile = arg.profile;
                let pc = profile.clone();
                self.change_profiles(&person, lang, move |doc| {
                    doc.ensure_exists(&pc, lang)?;
                    doc.profiles.remove(&pc);
                    doc.bindings.retain(|_, v| v != &pc);
                    Ok(())
                })
                .map_err(refused)?;
                self.remove_profile_day(&person, &profile, Some(&current_ws))
                    .await;
                self.notify_profile_change();
                current_ws
            }
            _ => return Err(UnknownAction),
        };
        answer(&Ok::<_, String>(
            self.profiles_view(device.certificate, &result_ws).await,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_doc_tracks_bindings_and_summaries() {
        let mut doc = ProfilesDoc::default();
        assert_eq!(doc.effective_profile_id("ws-1"), DEFAULT_PROFILE_ID);
        doc.profiles.insert(
            "p_work".into(),
            ProfileRecord {
                name: "Work".into(),
                created_at_ms: 42,
            },
        );
        doc.bindings.insert("ws-1".into(), "p_work".into());
        assert_eq!(doc.effective_profile_id("ws-1"), "p_work");
        assert_eq!(doc.profile_name("p_work"), "Work");
        assert_eq!(doc.effective_profile_id("ws-2"), DEFAULT_PROFILE_ID);
        let opts = vec![WorkspaceOption {
            id: "ws-1".into(),
            name: "Studio".into(),
            is_own: true,
            is_current: true,
            profile_id: "p_work".into(),
            profile_name: "Work".into(),
        }];
        let summaries = doc.all_summaries(&opts);
        assert_eq!(summaries.len(), 2);
        assert!(summaries[0].is_default && summaries[0].workspace_count == 0);
        assert_eq!(summaries[1].id, "p_work");
        assert_eq!(summaries[1].workspace_count, 1);
    }
}
