//! Force the read order where the task was fetched before the worker
//! settled and its receipt is read just after the write.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use collab_types::store::Indexed;
use collab_types::store::wire::{Command, Reply};
use serde_json::{Value, json};
use tilo_actions::{ActionAddress, ActionContext, ActionInvoker, Actor, MemberId};
use tilo_app_host::agents::{Outcome, triggered};
use tilo_workspace_service::agent_shortcuts::{TASK, TASKS};
use tilo_workspace_service::tl_records::Record;
use tilolang_workspace::records::{Opened, Port, ResourceStore, built_in};

use super::Host;

/// Hold only the earlier task. All other reads go to the actual
/// workspace, including the just-finished attempt and the results listing.
struct DuringSettlement {
    current: Record,
    task: String,
    fields: Indexed,
    content: Value,
}

impl DuringSettlement {
    async fn capture(host: &Host, task: &str) -> Self {
        Self {
            current: host
                .workspaces
                .record_to_read(&host.workspace, TASKS, &host.person),
            task: task.to_owned(),
            fields: host
                .workspaces
                .store_held(&host.workspace, TASK, task)
                .await
                .unwrap(),
            content: Value::Object(host.content(task).await),
        }
    }
}

impl Port for DuringSettlement {
    fn command(&self, command: Command) -> Result<Reply, String> {
        match &command {
            Command::Get { kind, id } if kind == TASK && id == &self.task => {
                Ok(Reply::Resource(Some(self.fields.clone())))
            }
            Command::Content { kind, id } if kind == TASK && id == &self.task => {
                Ok(Reply::Content(Some(self.content.clone())))
            }
            _ => self.current.command(command),
        }
    }
}

fn check_read(host: &Host, task: &str, port: DuringSettlement) {
    let mut opened = Opened::open(
        ResourceStore::new(Rc::new(port)),
        &built_in(TASKS).unwrap().unwrap(),
        Actor::Member(MemberId::person(host.person.clone())),
        host.workspaces.policy_now(&host.workspace).map(Arc::new),
    )
    .unwrap();
    let root = opened.host().root_of(TASKS).unwrap();
    let tasks = tilolang_workspace::naming::resource_id(TASKS, &root.id_string());
    let mut read = |resource: &str, action: &str, args: Value| {
        let output = opened
            .invoke_published(
                &ActionAddress::new(resource, action),
                args.as_object().unwrap(),
                &ActionInvoker::person(host.person.clone()),
                &ActionContext::default(),
            )
            .unwrap();
        serde_json::from_str::<Value>(output.value.unwrap().as_str().unwrap()).unwrap()
    };
    let status = read(
        &triggered::published(TASKS, task),
        "assignment_status",
        json!({}),
    );
    assert_eq!(status["run"], "review");
    assert_eq!(status["state"], "working");
    assert_eq!(status["worked_ms"], 0);
    assert!(status["finding"].is_null());
    assert_eq!(
        read(&tasks, "recent_assignments", json!({"results_only":true})),
        json!([])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_receipt_waits_for_its_own_tasks_accounting() {
    let host = Host::new().await;
    let task = host.hand_off().await;
    let generation = host.generation(&task).await;
    let offered = DuringSettlement::capture(&host, &task).await;
    let session = host
        .worker(&task, "scout")
        .await
        .take(Some(&generation), Some("review"), &mut String::new())
        .await
        .unwrap();
    let working = DuringSettlement::capture(&host, &task).await;
    let outcome = session
        .finish(
            Outcome::Answered("One finding".into()),
            1,
            Duration::from_millis(10),
        )
        .await;
    assert!(matches!(outcome, Outcome::Answered(_)), "{outcome:?}");
    let status = host.assignment_status(&task).await;
    assert_eq!(status["state"], "in_review");
    assert_eq!(status["worked_ms"], 10);
    assert_eq!(status["finding"], "One finding");
    tokio::task::block_in_place(|| {
        check_read(&host, &task, working);
        check_read(&host, &task, offered);
    });
    assert_eq!(host.assignment_status(&task).await, status);
    host.end().await;
}
