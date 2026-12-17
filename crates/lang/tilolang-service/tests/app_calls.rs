//! What an app the session's service runs calls over the connection its daemon vouches for as the
//! app: a person's own press runs the app's code in place, and a call that has to ask goes out, its
//! invocation answered once the dispatch decided it, a refusal in the dispatch's words.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_actions::remote::{ActionCallError, InvokeRequest, PendingPoll, ReceiptStatus};
use tilo_service::Service as _;

use crate::fixtures::{Replica, Workspace};

const APP: &str = "test.player";
const SOURCE: (&str, &str) = (
    r#"app test.player "Player"

type Player {
    plays: Int merge counter
    wiped: Bool
}

root Player

default view player for Player

view player(p: Player) {
    text("{p.plays} plays")
}

/// Asks the service for the stream: reaching outside, which the code of `play` does for it.
action fetch(p: Player) {
    p.plays += 1
    outside("youtube.stream", ("key", "720p"))
}

action play(p: Player) {
    fetch(p)
}

/// Marks the record wiped, which Undo takes back: a destructive action that stays in the
/// workspace, which a person's press confirms first. The plays it counts are read from the record,
/// so a call whose store has not answered waits on that read.
destructive action wipe(p: Player, plays: Int = p.plays) {
    p.wiped = true
    p.plays -= plays
}

/// Reads the record, then calls the destructive action: a press whose body reads the store before
/// it wipes.
action reset(p: Player) {
    wipe(p, p.plays)
}

/// Reaches outside with the key the record holds: a call nobody admitted asks first. Its key is
/// read from the record, so it too waits on that read when the store has not answered.
action publish(p: Player, key: Text = "{p.plays}") {
    p.plays += 1
    outside("youtube.stream", ("key", key))
}
"#,
    "",
);

const WORKSPACE: &str = "6f1d9c2e-4b3a-4f8e-9a51-0c2d7e8b1a44";

/// What the dispatch was handed, each call with how to end it.
type Sent = Rc<RefCell<Vec<(InvokeRequest, Box<dyn FnOnce(ReceiptStatus) + Send>)>>>;

/// The app's connection, as the daemon's dispatch would take its calls: kept for the test to end.
struct Dispatch(Sent);

impl tilo_service::AppCalls for Dispatch {
    fn send(
        &self,
        request: InvokeRequest,
        ended: Box<dyn FnOnce(ReceiptStatus) + Send>,
    ) -> Result<(), String> {
        self.0.borrow_mut().push((request, ended));
        Ok(())
    }
}

/// The player's service, its calls reaching `sent`, the app's resource, and the id its count of plays reads
/// under.
fn player() -> (tilolang_service::ResourceService, Sent, String, String) {
    let (ada, loaded) = Replica::new("ada", Workspace::new(), &[SOURCE]);
    let field = crate::fixtures::field_id(&loaded.last().expect("the app").meta, "Player", "plays");
    let mut service = tilolang_service::ResourceService::of_app(APP, ada.host, "ada");
    let sent = Sent::default();
    let calls = Rc::clone(&sent);
    let connect: tilo_service::ConnectApp = Rc::new(move |from| {
        assert_eq!(
            from.app, APP,
            "the connection is vouched for as the app itself"
        );
        Ok(Rc::new(Dispatch(Rc::clone(&calls))) as Rc<dyn tilo_service::AppCalls>)
    });
    service.reach_workspace(&connect, WORKSPACE, std::sync::Arc::new(|| ()));
    // The app's resource, which its root is made under on the first action that reaches it.
    let root = format!("tl:{APP}");
    (service, sent, root, field)
}

/// How many times the player's root says it played, its count read under `field`: none before
/// the root is made.
fn plays(service: &tilolang_service::ResourceService, field: &str) -> i64 {
    service
        .resources()
        .iter()
        .flat_map(|resource| std::iter::once(resource).chain(&resource.children))
        .filter(|resource| resource.kind == format!("tl.{APP}.Player"))
        .filter_map(|resource| service.read(resource.id.as_str()))
        .filter_map(|reading| reading.get(field).and_then(serde_json::Value::as_i64))
        .sum()
}

/// Whether the player's root says it was wiped, its flag read under the app's own field for it.
fn wiped(service: &tilolang_service::ResourceService) -> bool {
    let package = service
        .host()
        .package(APP)
        .expect("the app is loaded over the workspace");
    let field = crate::fixtures::field_id(&package.meta, "Player", "wiped");
    service
        .resources()
        .iter()
        .flat_map(|resource| std::iter::once(resource).chain(&resource.children))
        .filter(|resource| resource.kind == format!("tl.{APP}.Player"))
        .filter_map(|resource| service.read(resource.id.as_str()))
        .any(|reading| reading.get(&field).and_then(serde_json::Value::as_bool) == Some(true))
}

/// The person's approve of a call, as their answer carries it: enough for a run made again to be
/// the run they answered.
fn approved() -> tilo_actions::remote::asked::Approval {
    tilo_actions::remote::asked::Approval::new(
        tilo_actions::remote::asked::RecordRef {
            workspace: WORKSPACE.to_owned(),
            record: "asked-1".to_owned(),
            device: None,
        },
        None,
    )
}

tilo_test_env::scenario! {
    fn an_apps_own_code_runs_in_place_on_a_press_and_asks_through_the_dispatch_otherwise;

    phase a_press_runs_what_the_code_calls_of_its_own_in_place;
    {
        let (mut service, sent, root, field) = player();
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "play", &serde_json::Map::new())
        })
        .expect("the press plays");
        assert!(
            matches!(started, tilo_service::Started::Done(_)),
            "the press is done at once: {started:?}"
        );
        assert!(sent.borrow().is_empty(), "nothing went through the dispatch");
        assert_eq!(plays(&service, &field), 1, "the stream was asked for once");
    }

    phase a_press_that_waited_on_the_store_runs_again_as_the_press;
    {
        let (mut service, sent, root, field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        // The press reads what the workspace's store has not answered yet: its run is taken back
        // and waits for the answer.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "play", &serde_json::Map::new())
        })
        .expect("the press is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a press that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // It runs again as the person's press it was: what its own code calls runs in place.
        assert!(
            matches!(answer.poll_ready(), PendingPoll::Ready(Ok(_))),
            "the press is done once the store answered"
        );
        assert!(sent.borrow().is_empty(), "nothing went through the dispatch");
        assert_eq!(plays(&service, &field), 1, "the stream was asked for once");
    }

    phase a_retry_of_another_invocation_does_not_run_on_the_press;
    {
        let (mut service, sent, root, field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        holding.1.set(true);
        // The person presses Play; it reads what the store has not answered yet and waits.
        let pressed = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "play", &serde_json::Map::new())
        })
        .expect("the press is taken");
        let tilo_service::Started::Later(mut pressed_answer) = pressed else {
            panic!("the press waits for the store: {pressed:?}");
        };
        // Another step, that nobody admitted, reads the same store and waits on it too.
        let other = tilolang_tilo::page::unadmitted(|| {
            service.invoke(&root, "publish", &serde_json::Map::new())
        })
        .expect("the call is taken");
        let tilo_service::Started::Later(mut other_answer) = other else {
            panic!("the other call waits for the store: {other:?}");
        };
        assert!(
            sent.borrow().is_empty(),
            "neither first pass asked anybody: both stopped on the store"
        );
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // The pressed invocation's retry runs on its yes: nothing asks again for it.
        assert!(
            matches!(pressed_answer.poll_ready(), PendingPoll::Ready(Ok(_))),
            "the pressed invocation is done on its own yes"
        );
        // The other invocation's retry is not the one pressed: what it reaches asks.
        assert!(
            matches!(other_answer.poll_ready(), PendingPoll::Waiting),
            "the other invocation waits for the person's yes"
        );
        let asked: Vec<String> = sent
            .borrow()
            .iter()
            .map(|(request, _)| request.target.address.action.clone())
            .collect();
        assert_eq!(asked, ["publish"], "only the step nobody pressed asks");
        assert_eq!(plays(&service, &field), 1, "only the pressed play ran");
    }

    phase a_press_that_outlived_its_bound_is_refused;
    {
        let (mut service, sent, root, field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        service.set_clock(|| "2026-12-06T00:00:00Z".to_owned());
        let _ = service.poll();
        // The press is admitted now, and reads what the store has not answered yet.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "play", &serde_json::Map::new())
        })
        .expect("the press is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a press that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        // The store answers more than the press's bound later: the wait outlived the press.
        service.set_clock(|| "2026-12-06T00:31:00Z".to_owned());
        service.store_answered(APP);
        let _ = service.poll();
        // The press no longer covers the run, so it is not run as code alone either: the person
        // is told to press it again.
        let ended = answer.poll_ready();
        let PendingPoll::Ready(Err(tilo_actions::ApiError::Refused { code, reason })) = ended else {
            panic!("the lapsed press is refused: {ended:?}");
        };
        assert_eq!(code, "press-lapsed", "the refusal names the lapsed press");
        assert!(
            reason.contains("Press it again"),
            "the person is told to press it again: {reason}"
        );
        assert!(sent.borrow().is_empty(), "nothing ran and nothing asked");
        assert_eq!(plays(&service, &field), 0, "nothing ran on the lapsed press");
    }

    phase a_destructive_press_that_outlived_its_bound_is_refused;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        service.set_clock(|| "2026-12-06T00:00:00Z".to_owned());
        let _ = service.poll();
        // The press reads the record, then calls the destructive action, and waits on that read.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "reset", &serde_json::Map::new())
        })
        .expect("the press is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a press that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        // The store answers more than the press's bound later: the wait outlived the press.
        service.set_clock(|| "2026-12-06T00:31:00Z".to_owned());
        service.store_answered(APP);
        let _ = service.poll();
        // The destructive action must not run unasked because its press lapsed.
        let ended = answer.poll_ready();
        let PendingPoll::Ready(Err(tilo_actions::ApiError::Refused { code, .. })) = ended else {
            panic!("the lapsed destructive press is refused: {ended:?}");
        };
        assert_eq!(code, "press-lapsed", "the refusal names the lapsed press");
        assert!(sent.borrow().is_empty(), "nothing ran and nothing asked");
        assert!(!wiped(&service), "the destructive action did not run unasked");
    }

    phase an_approved_retry_within_its_bound_runs;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        service.set_clock(|| "2026-12-06T00:00:00Z".to_owned());
        let _ = service.poll();
        // The approved call reads the record and waits on the store.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((Some(approved()), false), || {
            service.invoke(&root, "wipe", &serde_json::Map::new())
        })
        .expect("the approved call is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("an approved call that read what the store has not answered waits: {started:?}");
        };
        holding.1.set(false);
        // The store answers within the bound: the retry is the run the person approved.
        service.set_clock(|| "2026-12-06T00:01:00Z".to_owned());
        service.store_answered(APP);
        let _ = service.poll();
        assert!(
            matches!(answer.poll_ready(), PendingPoll::Ready(Ok(_))),
            "the approved run completes"
        );
        assert!(sent.borrow().is_empty(), "nothing asked the person again");
        assert!(wiped(&service), "the approved destructive action ran");
    }

    phase an_approved_retry_past_its_bound_is_refused;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        service.set_clock(|| "2026-12-06T00:00:00Z".to_owned());
        let _ = service.poll();
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((Some(approved()), false), || {
            service.invoke(&root, "wipe", &serde_json::Map::new())
        })
        .expect("the approved call is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("an approved call that read what the store has not answered waits: {started:?}");
        };
        holding.1.set(false);
        // The store answers more than the bound later: the approve no longer covers the run.
        service.set_clock(|| "2026-12-06T00:31:00Z".to_owned());
        service.store_answered(APP);
        let _ = service.poll();
        let ended = answer.poll_ready();
        let PendingPoll::Ready(Err(tilo_actions::ApiError::Refused { code, .. })) = ended else {
            panic!("the lapsed approve is refused: {ended:?}");
        };
        assert_eq!(code, "press-lapsed", "the refusal names the lapsed yes");
        assert!(sent.borrow().is_empty(), "nothing ran and nothing asked");
        assert!(!wiped(&service), "the destructive action did not run unasked");
    }

    phase an_unadmitted_invocation_does_not_take_the_press;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        holding.1.set(true);
        // The person's press of a destructive action reads what the store has not answered yet,
        // and waits with their press kept for it.
        let pressed = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "wipe", &serde_json::Map::new())
        })
        .expect("the press is taken");
        let tilo_service::Started::Later(mut pressed_answer) = pressed else {
            panic!("the press waits for the store: {pressed:?}");
        };
        // A call nobody admitted waits on the same store.
        let unadmitted = tilolang_tilo::page::unadmitted(|| {
            service.invoke(&root, "wipe", &serde_json::Map::new())
        })
        .expect("the call is taken");
        let tilo_service::Started::Later(mut plain_answer) = unadmitted else {
            panic!("the call waits for the store: {unadmitted:?}");
        };
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // The press kept its own press: a destructive action confirms on it.
        assert!(
            matches!(pressed_answer.poll_ready(), PendingPoll::Waiting),
            "the pressed destructive action waits for the person's yes"
        );
        // The call nobody admitted did not take it: it runs, where the press would have asked.
        assert!(
            matches!(plain_answer.poll_ready(), PendingPoll::Ready(Ok(_))),
            "the unadmitted call ran, and did not ask as the press would"
        );
        assert_eq!(
            sent.borrow().len(),
            1,
            "only the invocation that kept the press asked"
        );
        assert!(wiped(&service), "the unadmitted call ran");
    }

    phase a_destructive_press_that_waited_on_the_store_asks_before_it_runs;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        // The press reads the record, which the workspace's store has not answered yet: its run
        // is taken back and waits for the answer.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "wipe", &serde_json::Map::new())
        })
        .expect("the press is taken");
        assert!(
            sent.borrow().is_empty(),
            "the first pass asked nobody: it stopped on the store"
        );
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a press that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // The store answering is no one's yes: the run again asks, as the press would have.
        assert!(
            matches!(answer.poll_ready(), PendingPoll::Waiting),
            "the destructive action waits for the person's yes"
        );
        assert_eq!(sent.borrow().len(), 1, "the person is asked to confirm it");
        assert!(
            !wiped(&service),
            "the destructive action did not run without the person's yes"
        );
    }

    phase a_press_that_reads_the_store_then_calls_a_destructive_action_asks_before_it_runs;
    {
        let (mut service, sent, root, _field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        // The press reads the record, which the store has not answered yet, before it reaches
        // the destructive action its code calls: its run is taken back and waits.
        holding.1.set(true);
        let started = tilolang_tilo::page::answering((None, true), || {
            service.invoke(&root, "reset", &serde_json::Map::new())
        })
        .expect("the press is taken");
        assert!(
            sent.borrow().is_empty(),
            "the first pass asked nobody: it stopped on the store"
        );
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a press that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // Run again as the press, the destructive call it reaches confirms on that press.
        assert!(
            matches!(answer.poll_ready(), PendingPoll::Waiting),
            "the destructive call waits for the person's yes"
        );
        assert_eq!(sent.borrow().len(), 1, "the person is asked to confirm it");
        assert!(
            !wiped(&service),
            "the destructive action did not run without the person's yes"
        );
    }

    phase an_unadmitted_call_that_waited_on_the_store_asks_before_it_runs;
    {
        let (mut service, sent, root, field) = player();
        let holding = Rc::new(crate::kept_in_workspace::Holding(
            crate::kept_in_workspace::Store::ada_alone(),
            std::cell::Cell::new(false),
        ));
        let store: Rc<dyn tilo_service::WorkspaceStore> = holding.clone();
        service
            .keep_in_workspace(&store)
            .expect("the workspace takes the player's resources");
        let _ = service.poll();
        holding.1.set(true);
        let started = tilolang_tilo::page::unadmitted(|| {
            service.invoke(&root, "publish", &serde_json::Map::new())
        })
        .expect("the call is taken");
        assert!(
            sent.borrow().is_empty(),
            "the first pass asked nobody: it stopped on the store"
        );
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a call that read what the store has not answered waits for it: {started:?}");
        };
        holding.1.set(false);
        service.store_answered(APP);
        let _ = service.poll();
        // Made again outside the scope that kept it unadmitted, the call would run as one the
        // dispatch answered; it asks instead, as the first pass would have.
        assert!(
            matches!(answer.poll_ready(), PendingPoll::Waiting),
            "the call waits for the person's yes"
        );
        let asked: Vec<String> = sent
            .borrow()
            .iter()
            .map(|(request, _)| request.target.address.action.clone())
            .collect();
        assert_eq!(
            asked,
            ["publish"],
            "the call that asks went out through the dispatch"
        );
        assert_eq!(
            plays(&service, &field),
            0,
            "nothing ran without the person's yes"
        );
    }

    phase a_call_the_dispatch_refuses_ends_in_its_words;
    {
        let (mut service, sent, root, field) = player();
        let started = service
            .invoke(&root, "play", &serde_json::Map::new())
            .expect("the call is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a call that asks is answered once the dispatch decided it: {started:?}");
        };
        let (request, ended) = sent.borrow_mut().pop().expect("the ask went to the dispatch");
        assert_eq!(request.target.address.action, "fetch", "what the code asked for");
        assert!(matches!(answer.poll_ready(), PendingPoll::Waiting));
        ended(ReceiptStatus::Rejected {
            error: ActionCallError::Refused {
                reason: "Player may not reach the stream service".to_owned(),
            },
        });
        service.poll();
        let PendingPoll::Ready(Err(error)) = answer.poll_ready() else {
            panic!("the refusal ends the invocation");
        };
        assert!(
            error.to_string().contains("Player may not reach the stream service"),
            "the person reads the dispatch's words: {error}"
        );
        assert_eq!(plays(&service, &field), 0, "what the refused run wrote is taken back");
    }

    phase a_question_the_person_declines_ends_the_call;
    {
        let (mut service, sent, root, field) = player();
        let started = service
            .invoke(&root, "play", &serde_json::Map::new())
            .expect("the call is taken");
        let tilo_service::Started::Later(mut answer) = started else {
            panic!("a call that asks is answered once the person answered: {started:?}");
        };
        let (_, ended) = sent.borrow_mut().pop().expect("the ask went to the dispatch");
        ended(ReceiptStatus::Cancelled {
            message: Some("declined".to_owned()),
        });
        service.poll();
        let PendingPoll::Ready(Err(error)) = answer.poll_ready() else {
            panic!("the decline ends the invocation");
        };
        assert!(error.to_string().contains("declined"), "{error}");
        assert_eq!(plays(&service, &field), 0, "nothing of the declined run stays");
    }
}
