//! A run of a person's saved shortcut, as a write names it: which device may make it, what it
//! may take, and whose access decides it. One reading of the shortcut, the devices that run it
//! and its steps, at the governance a write is judged by, for every device that arms, runs,
//! signs or takes in a run.

use tilo_action_policy::Answer;
use tilo_member_types::{Acting, Actor};

use super::{ActionKind, MemberAccess, StatePeer, SystemTime, TreePath, now_ns};

/// One thing a change takes, as a shortcut's run is bound to it: what its claim names
/// ([`Self::of_claim`]), whether the change is sealed or in the clear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The verb `action`, on the record `record` where the deciding device knows it.
    Verb {
        action: tilo_actions::ActionKey,
        record: Option<String>,
    },
    /// A field edit of a record of `kind` in `app`.
    Edit {
        app: String,
        kind: String,
        record: Option<String>,
    },
    /// A step through a record's history, or a change of the framework's: no saved step takes
    /// one.
    Other,
}

impl Taken {
    /// What `claim`, a change of the record `record` of `app`, takes: each verb and edit it is
    /// made of, a group's every distinct member among them. The verb a resource store's change
    /// was written under is the store's verb on the record's kind
    /// ([`collab_types::claim::ClaimedAction::store_write`]). The record is named as the
    /// resource it publishes, a chunk as the document it splits, as rules and saved steps name
    /// it ([`Self::on_record`]).
    #[must_use]
    pub fn of_claim(
        claim: &collab_types::claim::ChangeClaim,
        (app, record): (&str, Option<&str>),
    ) -> Vec<Self> {
        use collab_types::claim::ClaimedAction;
        let members = claim.action.members();
        let store_kind = members.iter().find_map(|member| match member {
            ClaimedAction::Edit { kind, .. } if !kind.is_empty() => Some(kind.as_str()),
            _ => None,
        });
        let record = record.map(collab_types::receipt::published_resource);
        members
            .into_iter()
            .map(|member| match member {
                ClaimedAction::Verb { action, .. }
                    if action.app.is_empty() && action.kind.is_empty() =>
                {
                    Self::Verb {
                        action: tilo_actions::ActionKey::new(
                            app,
                            store_kind.unwrap_or_default(),
                            &action.action,
                        ),
                        record: record.clone(),
                    }
                }
                ClaimedAction::Verb { action, .. } => Self::Verb {
                    action: action.clone(),
                    record: record.clone(),
                },
                ClaimedAction::Edit { kind, .. } => Self::Edit {
                    app: app.to_owned(),
                    kind: kind.clone(),
                    record: record.clone(),
                },
                ClaimedAction::Group(_)
                | ClaimedAction::History(_)
                | ClaimedAction::Framework(_) => Self::Other,
            })
            .collect()
    }
}

impl Taken {
    /// The verb `action` on the record `document`, named as the resource it publishes, as a
    /// receiver of the change names it ([`Self::of_claim`]).
    #[must_use]
    pub fn on_record(action: tilo_actions::ActionKey, document: &str) -> Self {
        Self::Verb {
            action,
            record: Some(collab_types::receipt::published_resource(document)),
        }
    }
}

/// Why a write naming a shortcut's run is not that run, in the words its author is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunRefused {
    /// The workspace holds no shortcut by the id the run names.
    NotSaved,
    /// The shortcut's saved record proves no saver now: the device or agent that saved it was
    /// revoked, or the proof is not theirs.
    SaverRevoked,
    /// The run names someone other than the shortcut's saver.
    NotForSaver,
    /// An agent saved the shortcut, and the run does not name it.
    NoAgent,
    /// Its saver keeps their work off the device that made the run.
    Excluded,
    /// The device that made the run is neither its saver's nor one the workspace names as
    /// running its members' work.
    WrongDevice,
    /// The run takes something no saved step takes.
    OutsideSteps,
    /// The run takes a step its shortcut's saved rules do not allow.
    BeyondRules,
}

impl RunRefused {
    /// What the run's author is told.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NotSaved => "the workspace has no saved shortcut by the name the run gives",
            Self::SaverRevoked => {
                "the shortcut's saver no longer stands behind it: the device or agent that saved \
                 it was taken out, or its proof is not theirs"
            }
            Self::NotForSaver => "the run names someone other than the person who saved it",
            Self::NoAgent => "an agent saved the shortcut, and the run does not name that agent",
            Self::Excluded => "the shortcut's saver keeps their work off the device that ran it",
            Self::WrongDevice => {
                "the device that ran it is not its saver's, and the workspace does not name it as \
                 running its members' work"
            }
            Self::OutsideSteps => "the run did something none of the shortcut's saved steps does",
            Self::BeyondRules => "the run took a step the shortcut's saved rules do not allow",
        }
    }
}

/// The answer `member`, the device that signed a change or reads for a call, gives its invoker
/// taking the action at `node`, decided as the person whose saved shortcut it is a run of where
/// `owner_of` names them: the one rule a device acting for someone else, and every receiver
/// taking its change in, decides an invoker by ([`super::authority::answering`]), with no
/// caller's own call beside it. [`Answer::Ask`] is the person's own yes to wait for: a caller
/// that can ask them does, and a receiver, with nobody to ask, refuses it.
#[must_use]
pub fn decides_invoked(
    member: &MemberAccess,
    owner_of: &dyn Fn(&Acting) -> Option<MemberAccess>,
    invoker: &Acting,
    (node, kind): (&TreePath, ActionKind),
    cx: &tilo_action_policy::Context,
) -> Answer {
    let refused = std::cell::RefCell::new(None);
    super::authority::answering(None, member, owner_of, cx, &refused)(Some(invoker), node, kind)
}

impl StatePeer {
    /// Whether the device `device`, of the person `device_person` (their root, hex), runs the
    /// shortcuts `saver` saved in this workspace ([`Self::shortcut_host`]). What arms a saved
    /// shortcut's triggers on a device and what admits its runs' writes from one.
    #[must_use]
    pub fn runs_shortcuts_of(&self, device: &[u8; 32], device_person: &str, saver: &str) -> bool {
        self.shortcut_host(device, device_person, saver, tilo_clock::unix_now_ns())
            .is_ok()
    }

    /// Whether the device `device` of `device_person` runs `saver`'s shortcuts, in the
    /// governance this copy judges by: one `saver` did not keep their work off
    /// ([`tilo_action_policy::WorkspacePolicy::excludes_work`]) that is a device of theirs, or
    /// one this workspace's governance names among the devices keeping it, by the address that
    /// device signed for this workspace saying it runs the work of its members, as its person
    /// chose.
    fn shortcut_host(
        &self,
        device: &[u8; 32],
        device_person: &str,
        saver: &str,
        at_ns: u64,
    ) -> Result<(), RunRefused> {
        let doc = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or(RunRefused::NotSaved)?;
        if doc
            .shared_policy(&self.core.workspace)
            .excludes_work(saver, device)
        {
            return Err(RunRefused::Excluded);
        }
        if device_person.eq_ignore_ascii_case(saver) {
            return Ok(());
        }
        let workspace = tilo_server_protocol::WorkspaceId::parse(&self.core.workspace);
        let listed = super::keeping_devices::keeping_devices_of(doc)
            .iter()
            .filter_map(|hint| {
                tilo_failure::ignored!(
                    "an address another build signed is not one this one reads: it runs nothing",
                    tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint_at(
                        hint, at_ns,
                    )
                    .ok()
                )
            })
            .any(|address| {
                address.takes_members_work
                    && Some(&address.workspace_id) == workspace.as_ref()
                    && address.device_certificate.device_public_key == *device
            });
        if listed {
            Ok(())
        } else {
            Err(RunRefused::WrongDevice)
        }
    }

    /// The access of the person who saved the shortcut `invoker` is a run of, when the device
    /// `source` (the access `member`) signed it, bound by the rules saved with it, and the
    /// shortcut: the saver its record in the governance this copy judges by proves
    /// ([`crate::workspace::proven`]), the agent of theirs that saved it named in the run, the
    /// run acting for the saver alone ([`MemberAccess::may_write_for`]) and `source` a device
    /// that runs their shortcuts ([`Self::shortcut_host`]).
    pub(super) fn shortcut_run(
        &self,
        invoker: &Acting,
        (source, member): (&[u8; 32], &MemberAccess),
        now: SystemTime,
    ) -> Result<(MemberAccess, tilo_automation::Shortcut), RunRefused> {
        let Actor::Automation(id) = &invoker.by else {
            return Err(RunRefused::NotSaved);
        };
        let doc = self
            .core
            .workspace_doc
            .as_deref()
            .ok_or(RunRefused::NotSaved)?;
        let record = tilo_desktop_model::projection::workspace_shortcuts_of(doc)
            .into_iter()
            .find(|saved| saved.id() == id.as_str())
            .ok_or(RunRefused::NotSaved)?;
        let shortcut = tilo_failure::ignored!(
            "a record that does not decode proves no saver",
            record.decode().ok()
        )
        .ok_or(RunRefused::SaverRevoked)?;
        let saver = crate::workspace::proven(
            &self.core.workspace,
            &shortcut,
            &crate::workspace::workspace_revocations(doc),
            now_ns(now),
        )
        .ok_or(RunRefused::SaverRevoked)?;
        // A shortcut an agent saved runs through that agent, for its person
        // (`tilo_actions::remote::Caller::running_shortcut`): the agent's own grants bound it.
        if let Some(agent) = &saver.agent {
            let names_agent = invoker.nodes().into_iter().any(|node| {
                node.member_id()
                    .and_then(tilo_member_types::MemberId::as_agent)
                    .is_some_and(|(id, of)| id == agent && of.as_str() == saver.person)
            });
            if !names_agent {
                return Err(RunRefused::NoAgent);
            }
        }
        let person = member.person_id().ok_or(RunRefused::WrongDevice)?;
        self.shortcut_host(source, person, &saver.person, now_ns(now))?;
        let owner = MemberAccess::person(member.policy.clone(), saver.person)
            .granted(self.approved_keys(now))
            .within_shortcut(Some(shortcut.grant.as_slice()));
        if !owner.may_write_for(invoker) {
            return Err(RunRefused::NotForSaver);
        }
        Ok((owner, shortcut))
    }

    /// The access of the person whose saved shortcut `invoker` is a run of, signed by the device
    /// `source` (the access `member`), when everything in `takes` is a step of it
    /// ([`stepped`]): refused as [`Self::shortcut_run`] refuses it, for a change that takes
    /// nothing, and for one that takes anything outside the saved steps.
    pub(crate) fn automation_owner(
        &self,
        invoker: &Acting,
        (source, member): (&[u8; 32], &MemberAccess),
        takes: &[Taken],
        now: SystemTime,
    ) -> Result<MemberAccess, RunRefused> {
        let (owner, shortcut) = self.shortcut_run(invoker, (source, member), now)?;
        let steps = tilo_automation::requirements::invoked(&shortcut);
        if !takes
            .iter()
            .all(|taken| within_rules(taken, (&self.core.workspace, &steps), &shortcut.grant))
        {
            return Err(RunRefused::BeyondRules);
        }
        if takes.is_empty() || !takes.iter().all(|taken| stepped(taken, takes, &steps)) {
            return Err(RunRefused::OutsideSteps);
        }
        Ok(owner)
    }

    /// The answer to the change `source` (the access `member`) signed naming `invoker`, taking
    /// `takes`, taking the action at `node`: decided as every device that takes it in decides
    /// it ([`decides_invoked`]): the signer alone, then the invoker as the signer's own, or as
    /// the person whose saved shortcut it is a run of. The one rule a device acting on
    /// another's behalf decides it by; a read takes nothing, so no other person's run reads.
    #[must_use]
    pub fn decides_invoked(
        &self,
        invoker: &Acting,
        (source, member): (&[u8; 32], &MemberAccess),
        takes: &[Taken],
        (node, kind): (&TreePath, ActionKind),
        now: SystemTime,
    ) -> Answer {
        let owner_of = |acting: &Acting| {
            self.automation_owner(acting, (source, member), takes, now)
                .ok()
        };
        decides_invoked(
            member,
            &owner_of,
            invoker,
            (node, kind),
            &tilo_action_policy::Context::at_time(now),
        )
    }

    /// [`Self::decides_invoked`] for a write of `claims`, each a change of the record `record`
    /// of `app`: each decided by what it takes alone, as every receiver decides each change, so
    /// one claim's steps never cover another's.
    #[must_use]
    pub fn decides_claims_invoked(
        &self,
        invoker: &Acting,
        signer: (&[u8; 32], &MemberAccess),
        (app, record, claims): (&str, &str, &[&collab_types::claim::ChangeClaim]),
        at: (&TreePath, ActionKind),
        now: SystemTime,
    ) -> Answer {
        if claims.is_empty() {
            return self.decides_invoked(invoker, signer, &[], at, now);
        }
        claims.iter().fold(Answer::Allow, |answer, claim| {
            let takes = Taken::of_claim(claim, (app, Some(record)));
            answer.min(self.decides_invoked(invoker, signer, &takes, at, now))
        })
    }

    /// Whether a change `source` (the access `member`) signed with no call, naming `acting`,
    /// stays within what it may take: any change the device may write for its invoker
    /// ([`MemberAccess::may_write_for`]), and a shortcut's run only its saved steps
    /// ([`Self::automation_owner`]). The run's writes are then decided as its saver's.
    pub(super) fn run_takes(
        &self,
        acting: &Acting,
        (source, member): (&[u8; 32], &MemberAccess),
        takes: &[Taken],
        now: SystemTime,
    ) -> Result<(), RunRefused> {
        if !acting.is_automation() || member.may_write_for(acting) {
            return Ok(());
        }
        self.automation_owner(acting, (source, member), takes, now)
            .map(|_| ())
    }
}

/// Whether the shortcut's saved rules `grant` allow `taken`, on a record in `workspace`, as a
/// write: a verb at its step's node ([`tilo_automation::step_node`]), and a field edit of a
/// record of a step's own kind at the node of that step's action on the record, as the action
/// writing it. What binds a run to its rules where its change is decided as an edit of the
/// record, whose node names no action ([`tilo_action_policy::Authority::within_shortcut`] holds
/// a run to them at action nodes). An edit of a kind a step declares is bound by them through
/// the step's verb beside it ([`stepped`]); a verb or edit whose record the deciding device does
/// not know is bound by them at the action node it is decided at.
fn within_rules(
    taken: &Taken,
    (workspace, steps): (
        &str,
        &[(&tilo_actions::ActionKey, &tilo_automation::Selector)],
    ),
    grant: &[tilo_action_policy::Rule],
) -> bool {
    let allows = |app: &str, kind: &str, record: &str, action: &str| {
        let node = tilo_automation::step_node(
            Some(workspace),
            app,
            kind,
            &tilo_actions::ActionAddress::new(record, action),
        );
        [ActionKind::Undoable, ActionKind::Outside]
            .into_iter()
            .any(|kind| {
                tilo_automation::grant_answer(grant, &node, kind).answer
                    == tilo_action_policy::Answer::Allow
            })
    };
    match taken {
        Taken::Verb {
            action,
            record: Some(record),
        } => allows(&action.app, &action.kind, record, &action.action),
        Taken::Edit {
            app,
            kind,
            record: Some(record),
        } => {
            let mut own = steps
                .iter()
                .filter(|(step, _)| step.app == *app && step.kind == *kind)
                .peekable();
            own.peek().is_none() || own.any(|(step, _)| allows(app, kind, record, &step.action))
        }
        _ => true,
    }
}

/// Whether `taken`, one of what a change takes (`change`), is something one of `steps` takes:
/// the step's own action (on its record, where the step names one), an action that step
/// declares it takes ([`tilo_server_protocol::invocation::declares`]), or an edit of the step's
/// own record or of a record of a kind it declares a step in. An edit is the step's only beside
/// its verb in the same change, as an action that records the fields it sets writes them: an
/// edit alone takes no step.
fn stepped(
    taken: &Taken,
    change: &[Taken],
    steps: &[(&tilo_actions::ActionKey, &tilo_automation::Selector)],
) -> bool {
    let binds = |resource: &tilo_automation::Selector, record: Option<&String>| match resource {
        tilo_automation::Selector::Fixed(id) => record.is_none_or(|record| record == id),
        tilo_automation::Selector::FromBinding(_) | tilo_automation::Selector::FirstOfKind(_) => {
            true
        }
    };
    let target = |step: &tilo_actions::ActionKey, resource: &tilo_automation::Selector| {
        tilo_actions::remote::RemoteActionTarget {
            provider: step.app.clone(),
            address: tilo_actions::ActionAddress::new(
                match resource {
                    tilo_automation::Selector::Fixed(id) => id.as_str(),
                    tilo_automation::Selector::FromBinding(_)
                    | tilo_automation::Selector::FirstOfKind(_) => "",
                },
                step.action.as_str(),
            ),
        }
    };
    steps.iter().any(|(step, resource)| match taken {
        Taken::Verb { action, record } => {
            (*step == action && binds(resource, record.as_ref()))
                || tilo_server_protocol::invocation::declares(
                    &target(step, resource),
                    &action.app,
                    &action.kind,
                    &action.action,
                )
        }
        Taken::Edit { app, kind, record } => {
            let own = step.app == *app && step.kind == *kind;
            change.iter().any(|beside| {
                matches!(beside, Taken::Verb { action, record: at }
                    if *step == action && binds(resource, at.as_ref()))
            }) && if own {
                binds(resource, record.as_ref())
            } else {
                tilo_server_protocol::invocation::declares_kind(&target(step, resource), app, kind)
            }
        }
        Taken::Other => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_action_policy::{Grant, Grantee, WorkspacePolicy};

    /// Where the rules ask a person first, the one rule answers so, for a caller that can ask
    /// them; a receiver, with nobody to ask, takes no change on it.
    #[test]
    fn an_ask_is_answered_as_one_and_refused_by_receivers() {
        const OWNER: &str = "1111111111111111111111111111111111111111111111111111111111111111";
        const EDITOR: &str = "2222222222222222222222222222222222222222222222222222222222222222";
        let mut policy = WorkspacePolicy::new("w", OWNER);
        policy
            .members
            .insert(EDITOR.into(), tilo_action_policy::Role::Editor.into());
        let node = TreePath::workspace("w").app("so.tilo.notes");
        policy.grants.push(Grant::new(
            "ask-the-editor",
            Grantee::person(EDITOR),
            node.clone(),
            tilo_action_types::KindSet::ALL,
            Answer::Ask,
            Grantee::person(OWNER),
        ));
        let member = MemberAccess::person(policy, EDITOR);
        let invoker = Acting::person(EDITOR);
        let cx = tilo_action_policy::Context::at_time(std::time::SystemTime::now());
        let no_run = |_: &Acting| None;
        assert_eq!(
            decides_invoked(
                &member,
                &no_run,
                &invoker,
                (&node, ActionKind::Undoable),
                &cx
            ),
            Answer::Ask
        );
        let refused = std::cell::RefCell::new(None);
        let receives = super::super::authority::allowing(None, &member, &no_run, &cx, &refused);
        assert!(!receives(Some(&invoker), &node, ActionKind::Undoable));
        assert!(
            refused.borrow().is_none(),
            "the question is the signer's own, no caller's refusal"
        );
    }
}
