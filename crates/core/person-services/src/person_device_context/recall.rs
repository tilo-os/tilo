//! An ordinary Profile has one editable employment property. The same
//! observation must support Learned, the briefing and the graph. The raw
//! upload stays intact for authorized reads and the next review.
use super::{
    AnalysisRecord, ContextSource, DeviceContextStore, DeviceContextWrite, DeviceSummary,
    PendingDeviceDistillation, PersonServices, analysis,
};
use crate::person_learned::{ObservedFact, PROFILE_SOURCE, review_fingerprint};
use std::collections::BTreeMap;
use tilo_actions::remote::person_device_context::{ProfileData, shareable_profile_field};
use tilo_workspace_agent::learned::{Fact, Learned, Observation};

fn observation(workspace: &str, device: &str, observed_ms: i64) -> Option<Observation> {
    let bytes = serde_json::to_vec(&["tilo:learned:v1", workspace, device, "profile.role"]).ok()?;
    Some(Observation {
        key: blake3::hash(&bytes).to_hex().to_string(),
        observed_ms,
    })
}

fn suggestion(fact: &Fact) -> bool {
    fact.source == PROFILE_SOURCE && fact.by.is_some() && !fact.is_confirmed()
}

struct Role {
    device_updated_ms: i64,
    observation: Observation,
    full_name: String,
    organization: String,
    job_title: String,
}

impl Role {
    fn statement(&self) -> String {
        analysis::profile_work(&self.organization, &self.job_title)
    }

    fn supports(&self, fact: &Fact) -> bool {
        fact.observation.as_ref() == Some(&self.observation) && self.statement() == fact.text
    }
}

/// Only the device which supplied a verified observation can use it.
/// In particular, identical words on a second Mac are not a renewal.
#[derive(Default)]
pub(crate) struct ProfileDecisions {
    roles: BTreeMap<String, Role>,
    saved: Vec<String>,
}

impl ProfileDecisions {
    fn current(&self, device: &str, time: i64) -> Option<&Role> {
        self.roles
            .get(device)
            .filter(|r| r.device_updated_ms == time)
    }

    pub(crate) fn allows_work(&self, device: &str, time: i64, profile: &ProfileData) -> bool {
        self.current(device, time).is_some_and(|r| {
            r.full_name == profile.full_name
                && r.organization == profile.organization
                && r.job_title == profile.job_title
        })
    }

    /// Intermediate classifiers can mention employment that the final
    /// review never approved. A section citation is not a second source.
    /// Keep independently cited rows, including others in the same report.
    pub(crate) fn project_reports(&self, book: &mut super::OpenLoopsBook) {
        use tilo_actions::remote::person_device_context::{
            CompanyProfileRecord, DistilledRelationItem,
        };
        // Check the whole audited row before graph mastering collapses its
        // citations. Only inspect reference fields, never titles or evidence.
        let independent = |refs: &[String]| {
            !refs.iter().any(|id| {
                super::open_loops::scan_src_tokens(id)
                    .iter()
                    .any(|id| id == "src:profile")
            })
        };
        let company = |name: &str| self.roles.values().any(|r| r.organization == name);
        let member = |name: &str, role: &str, org: &str| {
            self.roles.values().any(|r| {
                r.full_name == name
                    && r.job_title == role
                    && (org.is_empty() || r.organization == org)
            })
        };
        let relation = |edge: &DistilledRelationItem| {
            independent(&edge.source_refs)
                || self.roles.values().any(|r| {
                    edge.subject == r.full_name
                        && match edge.predicate.as_str() {
                            "works_at" => {
                                edge.object_entity == r.organization
                                    && edge.object_literal.is_empty()
                            }
                            "role_is" => {
                                edge.object_literal == r.job_title && edge.object_entity.is_empty()
                            }
                            _ => false,
                        }
                })
        };
        if let Some(sort) = &mut book.sorted_universe {
            sort.entities
                .retain(|e| independent(&e.source_refs) || company(&e.name));
            sort.sorted_people.retain(|p| {
                independent(&p.source_refs) || member(&p.name, &p.verified_role, &p.entity)
            });
            sort.sorted_projects.retain(|p| independent(&p.source_refs));
            sort.sorted_goals.retain(|g| independent(&g.source_refs));
        }
        if let Some(co) = &mut book.company_blueprint {
            // Profile verifies employment. It cannot establish ownership
            // of a goal or assign a human to a workflow. Mixed references
            // have no field-level attribution for such a claim.
            co.company_goals.retain(|g| independent(&g.source_refs));
            co.operating_workflows
                .retain(|w| independent(&w.source_refs));
            co.proposed_agents.retain(|a| independent(&a.source_refs));
            co.org_gaps.retain(|g| independent(&g.source_refs));
            let profile = &mut co.company_profile;
            co.org_members
                .retain(|p| independent(&p.source_refs) || member(&p.name, &p.role, &profile.name));
            if !independent(&profile.source_refs) && !company(&profile.name) {
                *profile = CompanyProfileRecord::default();
            }
            co.relations.retain(relation);
        }
        if let Some(ex) = &mut book.executive_dossier {
            ex.ownership_debate.retain(|d| independent(&d.source_refs));
            ex.chairman_brief.retain(|b| independent(&b.source_refs));
            ex.decisions.retain(|d| independent(&d.source_refs));
            ex.meeting_briefs.retain(|b| independent(&b.source_refs));
            ex.delegations.retain(|d| independent(&d.source_refs));
            ex.source_conflicts.retain(|c| {
                independent(std::slice::from_ref(&c.source_ref_a))
                    && independent(std::slice::from_ref(&c.source_ref_b))
            });
            ex.relations.retain(relation);
            ex.stakeholders
                .retain(|p| independent(&p.source_refs) || member(&p.name, &p.role_or_org, ""));
        }
    }
}

impl DeviceContextStore {
    fn has_profile(&self, device: &DeviceSummary, workspace: &str) -> bool {
        device.present_sources.contains(&ContextSource::Profile)
            && device.enabled_sources.contains(&ContextSource::Profile)
            && self.attributable(device, Some(workspace))
    }

    fn role_time(&self, device: &DeviceSummary) -> i64 {
        self.attempt(device)
            .and_then(|a| a.profile_role_observed_ms)
            .unwrap_or(device.updated_at_ms)
    }
}

impl PersonServices {
    /// Both sealed versions are available only while publishing under the
    /// device write lock. Preserve the property's age, never an approval.
    pub(super) fn carry_profile_times(
        &self,
        person: &[u8; 32],
        current: &DeviceContextStore,
        next: &mut DeviceContextStore,
    ) -> Result<(), String> {
        for (id, device) in &next.devices {
            let Some(previous) = current.devices.get(id) else {
                continue;
            };
            let Some(workspace) = next.attempt(device).and_then(|a| a.workspace.as_deref()) else {
                continue;
            };
            if !current.has_profile(previous, workspace) || !next.has_profile(device, workspace) {
                continue;
            }
            let at = current.role_time(previous);
            if at == device.updated_at_ms {
                continue;
            }
            if previous.content_hash != device.content_hash {
                let Some(old) = self.committed_sections(person, current, id)?.profile else {
                    continue;
                };
                let Some(new) = self.committed_sections(person, next, id)?.profile else {
                    continue;
                };
                if old.job_title != new.job_title || old.organization != new.organization {
                    continue;
                }
            }
            let key = next.input_version(device);
            if let Some(attempt) = next.upload_attempts.get_mut(&key) {
                attempt.profile_role_observed_ms = Some(at);
            }
        }
        Ok(())
    }

    fn profile_evidence(
        &self,
        person: &[u8; 32],
        workspace: &str,
        state: &DeviceContextStore,
        device: &DeviceSummary,
    ) -> Option<Role> {
        if !state.has_profile(device, workspace) {
            return None;
        }
        let profile = self.review_sections(person, state, device)?.profile?;
        if !shareable_profile_field(&profile.full_name)
            || !shareable_profile_field(&profile.organization)
        {
            return None;
        }
        Some(Role {
            device_updated_ms: device.updated_at_ms,
            observation: observation(workspace, &device.device_id, state.role_time(device))?,
            full_name: profile.full_name,
            organization: profile.organization,
            job_title: if shareable_profile_field(&profile.job_title) {
                profile.job_title
            } else {
                String::new()
            },
        })
    }

    /// Check the original committed device, never the merged review input.
    /// The caller holds this revision through the Learned operation.
    pub fn profile_role_observation(
        &self,
        write: &DeviceContextWrite,
        workspace: &str,
        pending: &PendingDeviceDistillation,
        text: &str,
    ) -> Option<ObservedFact> {
        let person = &write.person;
        let state = self.load_device_context_store(person).ok()?;
        if !state.current(pending) {
            return None;
        }
        let device = state.devices.get(&pending.device_id)?;
        let role = self.profile_evidence(person, workspace, &state, device)?;
        (role.statement() == text).then(|| ObservedFact {
            observation: role.observation,
            text: Some(text.to_owned()),
            source: PROFILE_SOURCE.to_owned(),
        })
    }

    fn reviewed_roles(
        &self,
        person: &[u8; 32],
        workspace: &str,
        state: &DeviceContextStore,
    ) -> BTreeMap<String, Role> {
        state
            .devices
            .values()
            .filter(|d| {
                state.independent_review(d)
                    || (!d.distillation_pending && d.distilled_hash == d.content_hash)
            })
            .filter_map(|d| {
                self.profile_evidence(person, workspace, state, d)
                    .map(|r| (d.device_id.clone(), r))
            })
            .collect()
    }

    fn profile_support(&self, owner: &str, workspace: &str) -> Option<ProfileDecisions> {
        let mut person = [0; 32];
        hex::decode_to_slice(owner, &mut person).ok()?;
        let state = self.load_device_context_store(&person).ok()?;
        let roles = self.reviewed_roles(&person, workspace, &state);
        // Saved review has its own exact receipt and briefing checks.
        let saved = match state.publication.analysis_once {
            Some(AnalysisRecord::Published {
                workspace: ws,
                facts,
                ..
            }) if ws == workspace => facts,
            _ => Vec::new(),
        };
        Some(ProfileDecisions { roles, saved })
    }

    /// Filter a read, never the CRDT. Neither a section citation alone nor
    /// an equally worded current upload proves the origin of a legacy row.
    pub(crate) fn project_profile_facts(
        &self,
        workspace: &str,
        learned: &mut Learned,
        revision: &mut String,
    ) {
        let mut support = BTreeMap::new();
        let mut visible = blake3::Hasher::new();
        visible.update(revision.as_bytes());
        let before = learned.facts.len();
        learned.facts.retain(|id, f| {
            if !suggestion(f) {
                return true;
            }
            if let Some(owner) = f.about.as_deref() {
                let current = support
                    .entry(owner.to_owned())
                    .or_insert_with(|| self.profile_support(owner, workspace).unwrap_or_default());
                if current.roles.values().any(|r| r.supports(f))
                    || (!current.saved.is_empty()
                        && review_fingerprint(id, f)
                            .is_ok_and(|hash| current.saved.contains(&hash)))
                {
                    return true;
                }
            }
            visible.update(id.as_str().as_bytes());
            false
        });
        if before != learned.facts.len() {
            *revision = visible.finalize().to_hex().to_string();
            revision.truncate(16);
        }
    }

    pub(super) fn profile_decisions(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        workspace: Option<&str>,
    ) -> Option<ProfileDecisions> {
        if !state
            .devices
            .values()
            .any(|d| d.present_sources.contains(&ContextSource::Profile))
        {
            return None;
        }
        let mut result = ProfileDecisions::default();
        let Some(ws) = workspace else {
            return Some(result);
        };
        // An initial inventory (including a small, unselected upload) is
        // evidence for the reviewer, never proof of current employment.
        let Ok(Some((learned, _))) = self.read_learned(ws) else {
            return Some(result);
        };
        let owner = hex::encode(person);
        result.roles = self.reviewed_roles(person, ws, state);
        result.roles.retain(|_, role| {
            learned
                .facts
                .iter()
                .any(|(_, f)| f.is_about(&owner) && suggestion(f) && role.supports(f))
        });
        Some(result)
    }

    pub(super) fn visible_summary(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        device: &DeviceSummary,
        decisions: Option<&ProfileDecisions>,
    ) -> DeviceSummary {
        let mut view = device.clone();
        if state.isolated(device) {
            view.life_summary.clear();
            return view;
        }
        if view.life_summary.is_empty() {
            return view;
        }
        // A reminder or file name in the inventory may itself look like
        // a citation. Project the actual Profile record independently of
        // any such text, retaining only inventory already in this view.
        let summary = view.life_summary.as_str();
        let inventory = if let Some((heading, body)) = summary.split_once("\n\n")
            && !heading.starts_with("Identity & locale: ")
        {
            body
        } else {
            summary
        };
        if inventory.starts_with("Identity & locale: ") {
            let evidence = if device.distillation_pending {
                self.review_sections(person, state, device)
            } else {
                self.merged_sections_for_distillation(person, state, &device.device_id)
            };
            let mut identity = super::DeviceContextSections {
                profile: evidence.and_then(|s| s.profile),
                ..Default::default()
            };
            let original = identity.fallback_summary();
            if let Some(p) = &mut identity.profile
                && !decisions
                    .is_some_and(|d| d.allows_work(&device.device_id, device.updated_at_ms, p))
            {
                p.organization.clear();
                p.job_title.clear();
            }
            let start = summary.len().saturating_sub(inventory.len());
            let rendered = identity.fallback_summary();
            if !original.is_empty()
                && inventory
                    .strip_prefix(&original)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
            {
                view.life_summary
                    .replace_range(start..start.saturating_add(original.len()), &rendered);
            } else {
                // A stale merged identity has no verified attribution.
                let end = inventory.find('\n').unwrap_or(inventory.len());
                view.life_summary
                    .replace_range(start..start.saturating_add(end), "");
            }
            return view;
        }
        if view
            .life_summary
            .lines()
            .any(|line| line.ends_with(PROFILE_SOURCE))
        {
            // The grounded briefing contains canonical statements. Drop
            // only unsupported findings and any heading they leave empty.
            let approved = decisions
                .and_then(|p| p.current(&device.device_id, device.updated_at_ms))
                .map(|r| format!("- {} {PROFILE_SOURCE}", r.statement()));
            view.life_summary = view
                .life_summary
                .split("\n\n")
                .filter_map(|block| {
                    let lines: Vec<_> = block
                        .lines()
                        .filter(|line| {
                            !line.ends_with(PROFILE_SOURCE) || approved.as_deref() == Some(*line)
                        })
                        .collect();
                    match lines.as_slice() {
                        [] => None,
                        [heading] if heading.starts_with("## ") => None,
                        _ => Some(lines.join("\n")),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        view
    }
}
