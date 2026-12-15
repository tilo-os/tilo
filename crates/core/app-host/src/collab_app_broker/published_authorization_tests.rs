//! The route record a published operation acts on: [`canonical_document`] is the one spelling of a
//! live one, beside the admission `BrokerActor::admit_published_in` decides.

#[cfg(test)]
mod tests {
    use crate::collab_app_broker::{ActionDescriptor, BrokerActor, PublishedSurface};
    use crate::route::CrdtRoute;
    use crate::test_support::{Workspace, WorkspaceId};
    use tilo_action_policy::{Grant, Grantee, Role};
    use tilo_action_types::{KindSet, Lifetime};

    const OWNER: &str = "owner-person";
    const WORKSPACE: &str = "workspace-7";
    const WRITER: &str = tilo_app_id::apps::WORD_PROCESSOR;

    /// Admit `action` on `surface` for `person` at `now`: whether it asks.
    fn authorize_person_published(
        workspace: &Workspace,
        now: u64,
        person: &str,
        capped: bool,
        surface: &PublishedSurface,
        action: &ActionDescriptor,
    ) -> Result<bool, String> {
        BrokerActor::person(person)
            .capped(capped)
            .admit_published_in(workspace, now, (surface, action))
            .map(|(asks, _)| asks)
    }

    fn workspace() -> Workspace {
        let mut w = Workspace::new(WorkspaceId::from_u128(7), "Workspace");
        w.policy.set_owner(OWNER.to_string());
        w
    }
    fn surface(record: &str, actions: Vec<ActionDescriptor>) -> PublishedSurface {
        PublishedSurface {
            peer_id: 9,
            app_id: WRITER.into(),
            route: CrdtRoute::record(WRITER, WORKSPACE, record),
            actions,
            live: true,
        }
    }
    fn action(action: &str) -> ActionDescriptor {
        ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("word-processor.document", action),
            resource_kind: "word-processor.document".into(),
            resource_label: "Document".into(),
            action_label: action.into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Document,
            params: vec![],
            contract: tilo_actions::ActionContract::default(),
            view: None,
            input: crate::collab_app_broker::InputSpec::None,
        }
    }

    mod page_access {
        use super::*;
        use tilo_action_policy::Answer::{Allow, Ask, Deny};
        use tilo_action_policy::agent_answers::{AnswerScope, Preset, grant};
        use tilo_action_types::ActionKind::{self, Outside, Read, Undoable};

        const BROWSER: &str = tilo_app_id::apps::BROWSER;
        const PAGE: &str = "tl.so.tilo.browser.Page";
        const AGENT: &str = "reader";

        fn operator() -> (Workspace, BrokerActor, PublishedSurface) {
            let mut w = workspace();
            let agent = BrokerActor::agent(AGENT, OWNER)
                .for_person(OWNER)
                .session_delegated();
            let preset = Preset::Operator.grants(
                &w.policy.workspace,
                (AGENT, OWNER),
                &Grantee::person(OWNER),
            );
            for grant in preset {
                w.policy.grant(grant);
            }
            let mut browser = surface("", vec![]);
            browser.app_id = BROWSER.into();
            browser.route = CrdtRoute::record(BROWSER, WORKSPACE, "");
            (w, agent, browser)
        }

        fn answer(
            w: &mut Workspace,
            app: &str,
            kind: ActionKind,
            said: tilo_action_policy::Answer,
        ) {
            w.policy.grant(grant(
                &w.policy.workspace,
                (AGENT, OWNER),
                (&AnswerScope::app(app), kind),
                said,
                Grantee::person(OWNER),
            ));
        }

        fn page(verb: &str, effect: ActionKind) -> ActionDescriptor {
            let mut action = action(verb);
            action.address.resource = "tl:so.tilo.browser:tab".into();
            action.resource_kind = PAGE.into();
            action.contract.kind = effect;
            action
        }

        #[test]
        fn an_agent_cannot_read_a_page_through_its_change_or_outside_grant() {
            let (mut w, agent, browser) = operator();
            let mut read = page("read_page", Undoable);
            read.contract
                .tags
                .push(tilo_actions::WINDOW_PAGE_TAG.into());
            let mut alias = page("another_name", Undoable);
            alias.address.resource = format!(
                "{}source:publication:{}",
                tilo_actions::BOUND_RESOURCE_PREFIX,
                hex::encode(&alias.address.resource)
            );
            // The tag is absent on an older publisher. The broker still knows the page's kind.
            for offered in [
                read,
                page("ask_page", Undoable),
                alias,
                page("let_leave", Outside),
                page("read", Read),
            ] {
                let emit = |w: &Workspace| agent.admit_published_in(w, 10, (&browser, &offered));
                let target = (
                    PAGE,
                    offered.address.resource.as_str(),
                    offered.address.action.as_str(),
                );
                let need = agent.need(&offered.contract);
                let node = tilo_broker_core::published::published_node(&w, BROWSER, &offered);
                assert!(emit(&w).is_ok(), "an operator can ask for {}", target.2);
                answer(&mut w, BROWSER, Read, Deny);
                assert_eq!(agent.action_answer_in(&w, BROWSER, target, &need, 10), Deny);
                assert!(emit(&w).is_err(), "a page was read via {}", target.2);
                assert!(
                    agent
                        .admit_kept_elsewhere_in(&w, 10, (&browser, &offered))
                        .is_err()
                );
                assert!(
                    !agent.may_in(&w, &node, need.kind, 10),
                    "a continuation after withdrawal"
                );
                answer(&mut w, BROWSER, Read, Allow);
            }
        }

        #[test]
        fn reading_a_page_gives_no_right_to_change_it_or_let_a_request_leave() {
            let (mut w, agent, browser) = operator();
            let asks = |w: &Workspace, offered: &ActionDescriptor| {
                agent
                    .admit_published_in(w, 10, (&browser, offered))
                    .map(|(asks, _)| asks)
            };
            let change = page("click_page", Undoable);
            let outside = page("let_leave", Outside);
            answer(&mut w, BROWSER, Undoable, Deny);
            assert!(asks(&w, &change).is_err());
            assert!(asks(&w, &page("ask_page", Undoable)).is_err());
            assert_eq!(asks(&w, &page("read", Read)), Ok(false));
            answer(&mut w, BROWSER, Undoable, Allow);
            answer(&mut w, BROWSER, Outside, Deny);
            assert!(asks(&w, &outside).is_err());
            assert_eq!(asks(&w, &change), Ok(false));
            answer(&mut w, BROWSER, Undoable, Ask);
            assert_eq!(asks(&w, &change), Ok(true));
            answer(&mut w, BROWSER, Undoable, Allow);
            answer(&mut w, BROWSER, Read, Ask);
            assert_eq!(asks(&w, &change), Ok(true));
            assert!(asks(&w, &outside).is_err());
            answer(&mut w, BROWSER, Read, Deny);
            // An agent's refusal leaves the window owner and unrelated actions alone.
            let person = BrokerActor::person(OWNER);
            for offered in [
                outside,
                page("cancel_sign_in", Read),
                page("stop_loading", Undoable),
            ] {
                assert!(
                    person
                        .admit_published_in(&w, 10, (&browser, &offered))
                        .is_ok()
                );
            }
            let mut bookmark = action("bookmark");
            bookmark.resource_kind = "tl.so.tilo.browser.Browser".into();
            assert_eq!(asks(&w, &bookmark), Ok(false));
            answer(&mut w, WRITER, Read, Deny);
            assert!(
                agent
                    .admit_published_in(&w, 10, (&surface("", vec![]), &action("edit")))
                    .is_ok()
            );
        }

        #[test]
        fn a_page_call_spends_each_needed_grant_once() {
            let (mut w, agent, browser) = operator();
            let call = page("read_page", Undoable);
            let once = |id, kinds| {
                Grant::new(
                    id,
                    Grantee::agent(AGENT, OWNER),
                    w.policy.node().app(BROWSER),
                    kinds,
                    Allow,
                    Grantee::person(OWNER),
                )
                .with_lifetime(Lifetime::Once)
            };
            let both = once("both", KindSet::READ_UNDOABLE);
            let read = once("read", KindSet::of(Read));
            let write = once("write", KindSet::UNDOABLE);
            for grants in [vec![both], vec![read, write]] {
                let mut expected = Vec::new();
                for grant in grants {
                    expected.push(grant.id.clone());
                    w.policy.grant(grant);
                }
                let (asks, mut spent) =
                    agent.admit_published_in(&w, 10, (&browser, &call)).unwrap();
                assert!(!asks);
                expected.sort();
                spent.sort();
                assert_eq!(spent, expected);
                assert!(w.policy.spend(&spent));
            }
        }
    }

    tilo_test_env::scenario! {
        fn a_published_action_is_admitted_by_role_cap_grant_and_route_record;

        phase a_capped_device_holds_the_person_to_the_foreign_device_bound;
        {
            let w = workspace();
            let mut send = action("send");
            send.contract.kind = tilo_actions::ActionKind::Outside;
            let typing = action("type-text");
            let s = surface("rec-1", vec![send.clone(), typing.clone()]);
            assert_eq!(
                authorize_person_published(&w, 10, OWNER, false, &s, &send),
                Ok(false)
            );
            assert_eq!(
                authorize_person_published(&w, 10, OWNER, true, &s, &send),
                Ok(true),
                "reaching outside asks first on a device that is not theirs"
            );
            assert_eq!(
                authorize_person_published(&w, 10, OWNER, true, &s, &typing),
                Ok(false)
            );
        }

        phase an_editor_reaching_outside_is_asked_and_the_owner_is_not;
        {
            let mut w = workspace();
            let member = "member-person";
            w.policy.add_member(member, Role::Editor);
            let mut send = action("send");
            send.contract.kind = tilo_actions::ActionKind::Outside;
            let typing = action("type-text");
            let s = surface("rec-1", vec![send.clone(), typing.clone()]);
            assert_eq!(
                authorize_person_published(&w, 10, member, false, &s, &send),
                Ok(true),
                "an editor's outside effect runs only on their confirmation"
            );
            assert_eq!(
                authorize_person_published(&w, 10, member, false, &s, &typing),
                Ok(false)
            );
            assert_eq!(
                authorize_person_published(&w, 10, OWNER, false, &s, &send),
                Ok(false)
            );
        }

        phase an_agent_is_asked_before_an_attended_action_whatever_it_is_allowed;
        // An agent the owner's device handed the session reads where reading
        // is allowed and is asked before an outside effect; an attended action
        // asks it every time, even where the owner allowed the agent
        // everything, while the owner pressing it is not asked.
        {
            let mut w = workspace();
            let agent = || {
                BrokerActor::agent("scribe", OWNER)
                    .for_person(OWNER)
                    .session_delegated()
            };
            let mut read = action("read-text");
            read.contract.kind = tilo_actions::ActionKind::Read;
            let mut save = action("save");
            save.contract.kind = tilo_actions::ActionKind::Outside;
            let mut choose = read.clone();
            choose.address.action = "open-file".into();
            choose
                .contract
                .tags
                .push(tilo_actions::ATTENDED_TAG.to_owned());
            let s = surface("rec-1", vec![read.clone(), save.clone(), choose.clone()]);
            let asks = |w: &Workspace, action: &ActionDescriptor| {
                agent()
                    .admit_published_in(w, 10, (&s, action))
                    .map(|(asks, _)| asks)
            };
            assert_eq!(asks(&w, &read), Ok(false));
            assert_eq!(asks(&w, &save), Ok(true), "an outside effect asks first");
            assert_eq!(asks(&w, &choose), Ok(true));
            w.policy.grant(Grant::new(
                "scribe-everything",
                Grantee::agent("scribe", OWNER),
                w.policy.node().app(WRITER),
                KindSet::ALL,
                tilo_action_policy::Answer::Allow,
                Grantee::person(OWNER),
            ));
            assert_eq!(asks(&w, &choose), Ok(true), "no grant lifts it");
            assert_eq!(
                authorize_person_published(&w, 10, OWNER, false, &s, &choose),
                Ok(false)
            );
        }

        phase a_person_is_checked_on_the_route_record_too;
        {
            let mut w = workspace();
            let member = "member-person";
            w.policy.add_member(member, Role::Editor);
            let typing = action("type-text");
            let s = surface("rec-1", vec![typing.clone()]);
            assert!(authorize_person_published(&w, 10, member, false, &s, &typing).is_ok());
            w.policy.grant(Grant::new(
                "rec-1-read-only",
                Grantee::person(member),
                collab_types::validator::document_node(&w.policy.workspace, WRITER, "rec-1"),
                KindSet::UNDOABLE,
                tilo_action_policy::Answer::Deny,
                Grantee::person(OWNER),
            ));
            assert!(authorize_person_published(&w, 10, member, false, &s, &typing).is_err());
            let s2 = surface("rec-2", vec![typing.clone()]);
            assert!(authorize_person_published(&w, 10, member, false, &s2, &typing).is_ok());
        }

        phase a_grant_lapses_at_the_policy_time_it_is_decided_at;
        {
            let mut w = workspace();
            let member = "member-person";
            w.policy.add_member(member, Role::Viewer);
            w.policy.grant(
                Grant::new(
                    "app-for-a-while",
                    Grantee::person(member),
                    w.policy.node().app(WRITER),
                    KindSet::UNDOABLE,
                    tilo_action_policy::Answer::Allow,
                    Grantee::person(OWNER),
                )
                .with_lifetime(Lifetime::Until(100_000)),
            );
            let typing = action("type-text");
            let s = surface("rec-1", vec![typing.clone()]);
            assert!(authorize_person_published(&w, 50, member, false, &s, &typing).is_ok());
            assert!(authorize_person_published(&w, 100, member, false, &s, &typing).is_err());
        }

        phase a_reserved_or_malformed_route_record_is_refused;
        {
            let w = workspace();
            let typing = action("type-text");
            assert!(
                authorize_person_published(&w, 10, OWNER, false, &surface("", vec![]), &typing).is_ok()
            );
            for record in [
                "@tilo:package-primary",
                "*",
                " padded",
                "é",
                &"x".repeat(129),
            ] {
                assert_eq!(
                    authorize_person_published(&w, 10, OWNER, false, &surface(record, vec![]), &typing),
                    Err("reserved or invalid route record".into()),
                    "{record:?}"
                );
            }
        }

        phase a_stranger_is_refused;
        {
            let w = workspace();
            let s = surface("rec-1", vec![]);
            assert!(
                authorize_person_published(&w, 10, "stranger", false, &s, &action("type-text"))
                    .is_err()
            );
        }
    }
}
