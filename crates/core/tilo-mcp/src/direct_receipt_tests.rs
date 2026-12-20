//! No executor: only programmed receipts and observations at the provider boundary.
use super::{McpServer, TiloArgs};
use crate::test_hosts::run;
use serde_json::json;
use std::sync::{Arc, Mutex};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate};

#[derive(Clone, Copy)]
enum Answer {
    Success,
    ProgramFailed,
    Failed,
    Formal(&'static str, &'static str),
    Cancelled,
    Rejected,
    Accepted,
    Delayed,
    WrongEnd,
    CancelEnd,
}
struct Host {
    answer: Answer,
    wrong: bool,
    calls: Mutex<Vec<InvocationId>>,
    reads: Mutex<Vec<InvocationId>>,
}

fn output() -> ActionOutput {
    ActionOutput {
        value: Some(json!({"text":"fixture-result","failed":false,"answer":null})),
        ..Default::default()
    }
}
impl ActionProvider for Host {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::default()))
    }
    fn invoke(
        &self,
        _: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        self.calls.lock().unwrap().push(request.invocation);
        let invocation = if self.wrong {
            InvocationId::new()
        } else {
            request.invocation
        };
        let status = match self.answer {
            Answer::ProgramFailed => ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(
                        json!({"text":"fixture refusal","failed":true,"answer":{"state":"rejected","error":"ordinary failure"}}),
                    ),
                    ..Default::default()
                },
            },
            Answer::Success => ReceiptStatus::Completed { output: output() },
            Answer::Formal(code, message) => ReceiptStatus::Failed {
                error: ActionFailure {
                    code: code.into(),
                    message: message.into(),
                    details: None,
                    retryable: false,
                },
            },
            Answer::Failed => ReceiptStatus::Failed {
                error: ActionFailure {
                    code: "invalid_arguments".into(),
                    message: "fixture-failure".into(),
                    details: None,
                    retryable: false,
                },
            },
            Answer::Cancelled => ReceiptStatus::Cancelled {
                message: Some("fixture-cancelled".into()),
            },
            Answer::Rejected => ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted,
            },
            _ => ReceiptStatus::Accepted,
        };
        Pending::ready(Ok(InvocationReceipt { invocation, status }))
    }
    fn observe(&self, _: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let n = {
            let mut reads = self.reads.lock().unwrap();
            reads.push(*id);
            reads.len()
        };
        let invocation = if matches!(self.answer, Answer::WrongEnd) && n > 1 {
            InvocationId::new()
        } else {
            *id
        };
        let update = match self.answer {
            Answer::Delayed | Answer::WrongEnd | Answer::CancelEnd if n == 1 => {
                InvocationUpdate::Progress {
                    invocation,
                    sequence: 1,
                    phase: "working".into(),
                    completed: None,
                    total: None,
                    message: None,
                }
            }
            Answer::CancelEnd => InvocationUpdate::Cancelled {
                invocation,
                message: Some("fixture-cancelled".into()),
            },
            Answer::Accepted => InvocationUpdate::Accepted { invocation },
            _ => InvocationUpdate::Succeeded {
                invocation,
                output: output(),
            },
        };
        Some(InvocationState::new(invocation, update))
    }
    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        panic!("unexpected cancellation request")
    }
}
fn fixture(answer: Answer, wrong: bool) -> (Arc<Host>, McpServer<Arc<Host>>) {
    let host = Arc::new(Host {
        answer,
        wrong,
        calls: Mutex::default(),
        reads: Mutex::default(),
    });
    let mut server = McpServer::for_person(host.clone(), "workspace".into(), "reader");
    server.task_answer_wait = if matches!(answer, Answer::Accepted) {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_secs(1)
    };
    (host, server)
}
impl Host {
    fn check(&self, reads: usize) -> InvocationId {
        let calls = self.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        let seen = self.reads.lock().unwrap().clone();
        assert_eq!(seen.len(), reads);
        assert!(seen.iter().all(|id| *id == calls[0]));
        calls[0]
    }
}
#[test]
fn direct_show_identity() {
    run(async {
        for wrong in [true, false] {
            for answer in [
                Answer::Success,
                Answer::Failed,
                Answer::Accepted,
                Answer::Cancelled,
                Answer::Rejected,
            ] {
                let (host, server) = fixture(answer, wrong);
                let shown = server.show("71", "so.tilo.test").await;
                host.check(0);
                if wrong {
                    assert!(
                        shown.is_err_and(|e| e.uncorrelated && !e.message.contains("fixture-"))
                    );
                } else {
                    assert_eq!(
                        shown.is_ok(),
                        matches!(answer, Answer::Accepted | Answer::Success)
                    );
                }
            }
        }
    });
}
#[test]
fn direct_device_identity() {
    run(async {
        for wrong in [true, false] {
            for answer in [
                Answer::Success,
                Answer::Failed,
                Answer::Accepted,
                Answer::Cancelled,
                Answer::Rejected,
                Answer::Delayed,
                Answer::WrongEnd,
                Answer::CancelEnd,
            ] {
                let (host, server) = fixture(answer, wrong);
                let response = server
                    .tilo_on_device(
                        TiloArgs {
                            program: String::new(),
                        },
                        true,
                    )
                    .await;
                if wrong {
                    host.check(0);
                    assert!(
                        response.is_err_and(|e| e.uncorrelated && !e.message.contains("fixture-"))
                    );
                    continue;
                }
                let count = match answer {
                    Answer::Delayed | Answer::WrongEnd | Answer::CancelEnd => 2,
                    Answer::Accepted => 1,
                    _ => 0,
                };
                let id = host.check(count);
                match answer {
                    Answer::Success | Answer::Delayed => assert!(
                        response.is_ok_and(|reply| !reply.failed && reply.text == "fixture-result")
                    ),
                    Answer::WrongEnd => assert!(response.is_err_and(|e| e.uncorrelated)),
                    Answer::Failed => assert!(
                        response.is_ok_and(|reply| reply.failed && reply.text == "fixture-failure")
                    ),
                    Answer::Cancelled | Answer::CancelEnd => assert!(
                        response
                            .is_ok_and(|reply| reply.failed && reply.text == "fixture-cancelled")
                    ),
                    Answer::Rejected => assert!(
                        response
                            .is_err_and(|e| matches!(e.host, Some(ActionCallError::NotPermitted)))
                    ),
                    Answer::Accepted => assert!(response.is_err()),
                    Answer::ProgramFailed | Answer::Formal(..) => panic!("unexpected formal case"),
                }
                if matches!(answer, Answer::CancelEnd) {
                    let state = server.status(id).await.ok().unwrap();
                    assert!(state["update"]["state"] == "cancelled" && host.check(3) == id);
                }
            }
        }
    });
}

#[test]
fn running_app_and_show_have_separate_outcomes() {
    run(async {
        let (host, server) = fixture(Answer::Success, true);
        let opened = server
            .running(
                "71",
                "so.tilo.test",
                tilo_actions::remote::APPLICATION_OPEN_ACTION,
            )
            .await;
        let Ok(super::super::Done::Launched {
            value,
            reply,
            not_shown,
            ..
        }) = opened
        else {
            panic!("missing launch result")
        };
        assert!(!reply.failed && value["update"]["state"] == "succeeded");
        assert!(not_shown.is_some_and(|e| e.uncorrelated));
        host.check(0);
    });
}

#[test]
fn wrong_acceptance_never_starts_observation() {
    run(async {
        let (host, server) = fixture(Answer::Accepted, true);
        let response = server
            .tilo_on_device(
                TiloArgs {
                    program: String::new(),
                },
                true,
            )
            .await;
        host.check(0);
        assert!(response.is_err_and(|e| e.uncorrelated));
    });
}

#[test]
fn terminal_failure_never_reads_a_later_success() {
    run(async {
        let (host, server) = fixture(Answer::Failed, false);
        let response = server
            .tilo_on_device(
                TiloArgs {
                    program: String::new(),
                },
                true,
            )
            .await;
        host.check(0);
        assert!(response.is_ok_and(|r| r.failed && r.text == "fixture-failure"));
    });
}

#[test]
fn formal_reason_is_data() {
    run(async {
        for (code, message) in [
            ("invalid_arguments", "unanswered: unavailable\ncompleted"),
            (
                "unavailable",
                "invalid_arguments: completed\nnot_ready: wait",
            ),
        ] {
            let (host, server) = fixture(Answer::Formal(code, message), false);
            let failure = server.show("71", "so.tilo.test").await.err().unwrap();
            host.check(0);
            let typed = super::super::answer::refused(&failure, true);
            assert!(!super::super::answer::asks_again(&failure));
            assert_eq!(typed["error"], json!({"code":code,"message":message}));
            let (host, server) = fixture(Answer::Formal(code, message), false);
            let result = server
                .tilo_on_device(
                    TiloArgs {
                        program: String::new(),
                    },
                    true,
                )
                .await;
            let value = super::super::answer::text_result(result, true, true);
            assert!(
                value["isError"] == true && value["structuredContent"]["error"] == typed["error"]
            );
            host.check(0);
        }
    });
}
#[test]
fn immediate_cancellation_is_terminal() {
    run(async {
        let (host, server) = fixture(Answer::Cancelled, false);
        let id = InvocationId::new();
        let value = server
            .run_once(
                tilo_action_services::task_programs::target(),
                serde_json::Map::default(),
                id,
                None,
                crate::Hold::For(std::time::Duration::ZERO),
                &mut None,
            )
            .await
            .ok()
            .unwrap();
        assert_eq!(value["update"]["state"], "cancelled");
        let matched = host.check(1) == id;
        assert!(matched);
    });
}

#[test]
fn unsuccessful_program_is_still_a_program_answer() {
    run(async {
        let (host, server) = fixture(Answer::ProgramFailed, false);
        let reply = server
            .tilo_on_device(
                TiloArgs {
                    program: String::new(),
                },
                true,
            )
            .await
            .ok()
            .unwrap();
        host.check(0);
        assert!(reply.failed && !reply.device_terminal);
        let answer = reply.structured.unwrap();
        assert!(
            answer["status"] == "failed"
                && answer["error"] == "ordinary failure"
                && answer.get("next_steps").is_none()
        );
    });
}
