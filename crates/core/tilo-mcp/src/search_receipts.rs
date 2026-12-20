//! Exercise both consumers with one Notes catalogue and a scripted search response.
use super::super::tests::Notes;
use crate::{McpServer, test_hosts::run};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_actions::{ActionFailure, InvocationId};
use tilo_workspace_records::search::{self, Answers};

#[derive(Clone, Copy, Debug)]
enum Case {
    Hit,
    StaleOnly,
    Mixed,
    Empty,
    Denied,
    Unavailable,
    Failed,
    Cancelled,
    Accepted,
    Unsupported,
    Missing,
}
struct Host {
    notes: Notes,
    case: Case,
    wrong: bool,
    called: Arc<AtomicBool>,
}
impl ActionProvider for Host {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        assert!(
            !self.wrong || !self.called.load(Ordering::Relaxed),
            "unexpected lookup after mismatch"
        );
        self.notes.query(caller, query)
    }
    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        assert!(search::is_find(&request.target));
        assert!(
            !self.called.swap(true, Ordering::Relaxed),
            "search resubmitted"
        );
        let invocation = if self.wrong {
            InvocationId::new()
        } else {
            request.invocation
        };
        let status = match self.case {
            Case::StaleOnly | Case::Mixed => {
                let only_stale = matches!(self.case, Case::StaleOnly);
                return self.notes.find(caller, "Groceries").map(move |hits| {
                    let (mut hits, live): (Vec<_>, Vec<_>) = hits?
                        .into_iter()
                        .partition(|hit| hit.resource == "notes.page:gone");
                    assert!(!hits.is_empty() && !live.is_empty());
                    if !only_stale {
                        hits.extend(live);
                    }
                    Ok(InvocationReceipt {
                        invocation,
                        status: ReceiptStatus::Completed {
                            output: search::answered(hits)?,
                        },
                    })
                });
            }
            Case::Hit | Case::Empty => {
                // The numbered reference denotes the same fixture row as the word query.
                let needle = if matches!(self.case, Case::Hit) {
                    "Todo"
                } else {
                    "absentword"
                };
                let empty = matches!(self.case, Case::Empty);
                return self.notes.find(caller, needle).map(move |hits| {
                    let hits = hits?;
                    assert_eq!(hits.is_empty(), empty);
                    Ok(InvocationReceipt {
                        invocation,
                        status: ReceiptStatus::Completed {
                            output: search::answered(hits)?,
                        },
                    })
                });
            }
            Case::Denied => ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted,
            },
            Case::Unavailable => ReceiptStatus::Rejected {
                error: ActionCallError::Unavailable {
                    reason: "fixture-marker".into(),
                },
            },
            Case::Failed => ReceiptStatus::Failed {
                error: ActionFailure {
                    code: "invalid_arguments".into(),
                    message: "fixture-marker".into(),
                    details: None,
                    retryable: false,
                },
            },
            Case::Cancelled => ReceiptStatus::Cancelled {
                message: Some("fixture-marker".into()),
            },
            Case::Accepted => ReceiptStatus::Accepted,
            Case::Unsupported => ReceiptStatus::Rejected {
                error: ActionCallError::UnknownAction,
            },
            Case::Missing => return Pending::ready(Err(ActionCallError::UnknownAction)),
        };
        Pending::ready(Ok(InvocationReceipt { invocation, status }))
    }
    fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
        panic!("unexpected observation")
    }
    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        panic!("unexpected cancellation")
    }
}

async fn compare(reference: bool, wrong: bool) {
    let mut unexpected = Vec::new();
    for case in [
        Case::Hit,
        Case::Empty,
        Case::Denied,
        Case::Unavailable,
        Case::Failed,
        Case::Cancelled,
        Case::Accepted,
        Case::Unsupported,
        Case::Missing,
    ] {
        if wrong && matches!(case, Case::Missing) {
            continue;
        }
        let called = Arc::new(AtomicBool::new(false));
        let host = Host {
            notes: Notes::new(true),
            case,
            wrong,
            called: called.clone(),
        };
        let server = McpServer::for_person(host, "workspace".into(), "reader");
        let result = if reference {
            server
                .expand_reference("#1")
                .await
                .map(|path| path == "notes/Notebook/Todo")
        } else {
            server
                .agent_reply("tilo_find", json!({"query":"Todo"}), true)
                .await
                .map(|reply| {
                    let value = reply.structured.unwrap();
                    !reply.failed
                        && if matches!(case, Case::Empty) {
                            value["hits"] == json!([])
                        } else {
                            value["hits"][0]["path"] == "notes/Notebook/Todo"
                        }
                })
        };
        assert!(called.load(Ordering::Relaxed));
        let valid = if wrong {
            result.is_err_and(|e| {
                e.uncorrelated && e.host.is_none()
                    && e.message == "unavailable: The response did not match this action. Its outcome is unknown."
            })
        } else {
            match case {
                Case::Empty if reference => result.is_err_and(|e| e.message.contains("no resource")),
                Case::Hit | Case::Empty | Case::StaleOnly | Case::Mixed => matches!(result, Ok(true)),
                Case::Denied => result.is_err_and(|e| matches!(e.host, Some(ActionCallError::NotPermitted))),
                Case::Unavailable => result.is_err_and(|e| {
                    matches!(e.host, Some(ActionCallError::Unavailable { reason }) if reason == "fixture-marker")
                }),
                Case::Failed | Case::Cancelled | Case::Accepted => result.is_err_and(|e| {
                    matches!(e.host, Some(ActionCallError::Unavailable { reason }) if reason == "the search did not answer")
                }),
                Case::Unsupported | Case::Missing => result.is_err_and(|e| e.message.contains("keeps no search")),
            }
        };
        if !valid {
            unexpected.push(case);
        }
    }
    assert!(unexpected.is_empty(), "unexpected cases: {unexpected:?}");
}
#[test]
fn matching_find() {
    run(compare(false, false));
}
#[test]
fn matching_reference() {
    run(compare(true, false));
}
#[test]
fn mismatched_find() {
    run(compare(false, true));
}
#[test]
fn mismatched_reference() {
    run(compare(true, true));
}

#[test]
fn displayable_results() {
    run(async {
        let query = "Groceries \"today\"";
        let mut empty = None;
        for case in [Case::Empty, Case::StaleOnly, Case::Mixed] {
            let called = Arc::new(AtomicBool::new(false));
            let host = Host {
                notes: Notes::new(true),
                case,
                wrong: false,
                called: called.clone(),
            };
            let server = McpServer::for_person(host, "workspace".into(), "reader");
            let reply = server
                .agent_reply("tilo_find", json!({"query":query}), true)
                .await
                .ok()
                .unwrap();
            assert!(called.load(Ordering::Relaxed) && !reply.failed);
            let body = reply.structured.unwrap();
            if matches!(case, Case::Mixed) {
                assert!(
                    reply.text.contains("notes/Notebook/Groceries")
                        && body["hits"][0]["path"] == "notes/Notebook/Groceries"
                );
                for marker in ["Groceries (old)", "notes.page:gone", "Recent edits"] {
                    assert!(!reply.text.contains(marker) && !body.to_string().contains(marker));
                }
            } else {
                assert_eq!(body, json!({"query":query,"hits":[]}));
                if let Some(original) = &empty {
                    assert_eq!(&reply.text, original);
                } else {
                    empty = Some(reply.text);
                }
            }
        }
        assert!(empty.unwrap().starts_with(&format!(
            "No matches to show for {} in this scope.",
            json!(query)
        )));
    });
}
