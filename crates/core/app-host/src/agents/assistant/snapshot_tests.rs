//! Synthetic owner, assistant, workspace settings, spend ledger and model.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a fixture failing is its test failing"
)]

use serde_json::json;
use tilo_person_services::model_answers::protocol::ModelError;
use tilo_person_services::model_answers::scripted::{Linking, Reply, ScriptedProvider};
use tilo_person_services::model_answers::{DestinationPolicy, ProviderProtocol};
use tilo_workspace_agent::{WorkspaceAgents, workspace_agents};
use tilo_workspace_service::workspaces::fixtures::TestHost;

use super::*;
use crate::agents::device_turn_tests::scout_on_a_device;

const ANSWER: &str = r#"{"result":{"state":"Visible"}}"#;
const EVIDENCE: &str = "a reviewed synthetic observation";
const PROVIDER: Linking<'static> = Linking {
    name: "Synthetic provider",
    protocol: ProviderProtocol::OpenAiCompatible,
    endpoint: "https://models.example.test:445/private/tenant?hidden=1",
    key: Some("fictional-provider-key"),
    models: &["text-model", "picture-model"],
};

struct Fixture {
    host: TestHost,
    _dir: tempfile::TempDir,
    workspace: WorkspaceId,
    person: [u8; 32],
    services: PersonServices,
    provider: String,
    scripted: Arc<ScriptedProvider>,
}

impl Fixture {
    async fn new<const N: usize>(replies: [Reply; N]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (host, id, person) = scout_on_a_device(dir.path()).await;
        let services = PersonServices::of(host.workspaces());
        let scripted = ScriptedProvider::answering(replies);
        services.answer_models_with(scripted.clone());
        let provider = services.link_model_for(&id, &PROVIDER, true).await.unwrap();
        services
            .set_vision_for(&id, &provider, "picture-model", true)
            .unwrap();
        Self {
            host,
            _dir: dir,
            workspace: WorkspaceId::parse(&id).unwrap(),
            person: crate::agents::assistant::person_of(&person).unwrap(),
            services,
            provider,
            scripted,
        }
    }

    fn choose(&self, name: &str) {
        self.services
            .choose_model_for(
                &self.workspace.to_string(),
                Interaction::Task,
                &self.provider,
                name,
            )
            .unwrap();
    }

    async fn options(&self) -> Result<pi::SnapshotOptions, ActionCallError> {
        snapshot_options(self.host.workspaces(), self.workspace, &self.person).await
    }

    async fn run(
        &self,
        route: &str,
        image: Option<&pi::SnapshotImage>,
        stop: Arc<AtomicBool>,
    ) -> Result<Value, ActionCallError> {
        let transform = transform::Transform::freeform(
            "Describe an observation",
            Some(json!({
                "type":"object", "properties":{"state":{"type":"string"}},
                "additionalProperties":false, "required":["state"]
            })),
        )
        .unwrap();
        assess_snapshot(
            self.host.workspaces(),
            self.workspace,
            &self.person,
            route,
            transform::Call {
                transform,
                input: Some(EVIDENCE.to_owned()),
            },
            image,
            stop,
        )
        .await
    }

    async fn change(&self, action: tilo_resource::Invoke<WorkspaceAgents>) {
        self.host
            .workspaces()
            .author_agents(&self.workspace.to_string(), |doc| {
                let mut agents =
                    tilo_resource::Replica::<WorkspaceAgents>::from_doc(std::mem::take(doc))
                        .in_app("so.tilo.model", "Model")
                        .as_author(&hex::encode(self.person))
                        .in_app(tilo_workspace_agent::OWNER, "Workspace");
                agents.apply(action).map_err(|error| error.to_string())?;
                std::mem::swap(doc, agents.doc_mut());
                Ok(())
            })
            .await
            .unwrap();
    }
}

fn picture() -> pi::SnapshotImage {
    let image = tilo_image_codec::DecodedImage {
        rgba: vec![0, 32, 64, 255, 245, 128, 3, 255],
        width: 2,
        height: 1,
    };
    let jpeg =
        tilo_image_codec::encode_now(&image, tilo_image_codec::Encoding::Jpeg { quality: 80 })
            .unwrap();
    pi::SnapshotImage {
        id: "crop".into(),
        jpeg: STANDARD.encode(jpeg),
        width: 2,
        height: 1,
        original_width: 80,
        original_height: 40,
        x: 40,
        y: 20,
        crop_width: 40,
        crop_height: 20,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reviewed_pixels_share_the_user_message_and_charge_the_selected_assistant() {
    let f = Fixture::new([Reply::text(ANSWER), Reply::text(ANSWER).costing(37)]).await;
    let first = f.options().await.unwrap();
    assert_eq!(first.model, "text-model");
    assert_eq!(first.destination, "https://models.example.test:445");
    assert!(!first.vision);
    assert_eq!(first.route.len(), 64);
    assert_eq!(first.route, f.options().await.unwrap().route);
    let image = picture();
    assert_eq!(
        f.run(&first.route, Some(&image), Arc::default()).await,
        Err(refused(NO_VISION))
    );
    assert!(f.scripted.asked().is_empty());
    f.run(&first.route, None, Arc::default()).await.unwrap();

    // The assistant uses a task model different from the default for transforms.
    f.choose("picture-model");
    let current = f.options().await.unwrap();
    assert!(current.vision);
    assert_ne!(current.route, first.route);
    assert_eq!(
        f.run(&first.route, Some(&image), Arc::default()).await,
        Err(refused(pi::SNAPSHOT_ROUTE_CHANGED))
    );
    assert_eq!(
        f.run(&current.route, Some(&image), Arc::default())
            .await
            .unwrap(),
        json!({"state":"Visible"})
    );
    let asked = f.scripted.asked();
    let [text, visual] = asked.as_slice() else {
        panic!("two approved model calls")
    };
    assert!(text.protected && visual.protected);
    assert_eq!(text.model, "text-model");
    assert_eq!(visual.model, "picture-model");
    assert_eq!(visual.key.as_deref(), PROVIDER.key);
    for call in [text, visual] {
        let request = &call.request;
        assert!(request.tools.is_empty());
        assert_eq!(request.tool_choice, ToolChoice::None);
        assert!((1..=2048).contains(&request.max_output_tokens));
        let [system, user] = request.messages.as_slice() else {
            panic!("only system and evidence")
        };
        assert_eq!(system.role, Role::System);
        assert_eq!(user.role, Role::User);
        assert!(
            matches!(user.content.first(), Some(Content::Text { text }) if text.contains(EVIDENCE))
        );
        assert!(
            !serde_json::to_string(request)
                .unwrap()
                .contains(&current.route)
        );
    }
    assert_eq!(text.request.messages.last().unwrap().content.len(), 1);
    assert!(
        matches!(visual.request.messages.last().unwrap().content.as_slice(),
        [Content::Text { .. }, Content::Image { media_type, base64 }]
            if media_type == "image/jpeg" && base64 == &image.jpeg)
    );
    let assistant = crate::agents::assistant::assistant_of(
        f.host.workspaces(),
        &f.workspace.to_string(),
        &f.person,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(assistant.spent_on(&today()), 37);
    assert_eq!(f.options().await.unwrap().route, current.route);
}

#[tokio::test]
async fn malformed_pixels_and_false_crop_metadata_are_never_sent() {
    let f = Fixture::new([]).await;
    f.choose("picture-model");
    let review = f.options().await.unwrap();
    let good = picture();
    let mut cut = STANDARD.decode(&good.jpeg).unwrap();
    cut.truncate(cut.len().saturating_sub(3));
    for image in [
        pi::SnapshotImage {
            jpeg: "*".into(),
            ..good.clone()
        },
        pi::SnapshotImage {
            jpeg: STANDARD.encode([0xff, 0xd8, 0, 0xff, 0xd9]),
            ..good.clone()
        },
        pi::SnapshotImage {
            jpeg: STANDARD.encode(cut),
            ..good.clone()
        },
        pi::SnapshotImage {
            jpeg: STANDARD.encode(vec![0; 192 * 1024 + 1]),
            ..good.clone()
        },
        pi::SnapshotImage {
            width: 3,
            ..good.clone()
        },
        pi::SnapshotImage {
            height: 0,
            ..good.clone()
        },
        pi::SnapshotImage {
            width: 1281,
            crop_width: 1281,
            original_width: 2048,
            ..good.clone()
        },
        pi::SnapshotImage {
            x: u32::MAX,
            ..good.clone()
        },
        pi::SnapshotImage {
            y: 21,
            ..good.clone()
        },
        pi::SnapshotImage {
            crop_width: 0,
            ..good
        },
    ] {
        assert_eq!(
            f.run(&review.route, Some(&image), Arc::default()).await,
            Err(refused(BAD_IMAGE))
        );
    }
    assert!(f.scripted.asked().is_empty());
}

#[tokio::test]
async fn a_policy_denial_a_missing_agent_choice_and_an_exhausted_day_each_stop_delivery() {
    let f = Fixture::new([]).await;
    let first = f.options().await.unwrap();
    assert!(
        snapshot_options(f.host.workspaces(), f.workspace, &[99; 32])
            .await
            .is_err()
    );
    f.services
        .set_workspace_destinations(f.workspace, DestinationPolicy::NoneOutsideServer)
        .unwrap();
    assert!(f.options().await.is_err());
    assert!(f.run(&first.route, None, Arc::default()).await.is_err());
    f.services
        .set_workspace_destinations(f.workspace, DestinationPolicy::Any)
        .unwrap();
    let set_model = |name: &str| {
        WorkspaceAgents::SET_AGENT_MODEL.with(workspace_agents::SetAgentModel {
            agent: tilo_resource::Id::from_raw("scout"),
            model: Some(name.to_owned()),
        })
    };
    f.change(set_model("absent-provider/text-model")).await;
    assert!(f.options().await.is_err());
    f.change(set_model(&format!("{}/picture-model", f.provider)))
        .await;
    assert!(f.options().await.unwrap().vision);
    f.change(
        WorkspaceAgents::SET_AGENT_SPEND_LIMIT.with(workspace_agents::SetAgentSpendLimit {
            agent: tilo_resource::Id::from_raw("scout"),
            limit_micros: Some(0),
        }),
    )
    .await;
    assert!(f.options().await.is_err());
    assert!(f.run(&first.route, None, Arc::default()).await.is_err());
    assert!(f.scripted.asked().is_empty());
}

#[tokio::test]
async fn refusals_and_invalid_answers_cannot_leak_evidence_or_request_repairs() {
    let f = Fixture::new([
        Reply::text(r#"{"result":{"private_sentinel":1}}"#).costing(5),
        Reply::failing(ModelError {
            kind: ErrorKind::Refused,
            message: "private_sentinel".into(),
        }),
        Reply::tool_call("id", "write", json!({"body":"private_sentinel"})),
    ])
    .await;
    let review = f.options().await.unwrap();
    for expected in [INVALID, "The model declined the assessment.", INVALID] {
        assert_eq!(
            f.run(&review.route, None, Arc::default()).await,
            Err(refused(expected))
        );
    }
    assert_eq!(f.scripted.asked().len(), 3);
    let assistant = crate::agents::assistant::assistant_of(
        f.host.workspaces(),
        &f.workspace.to_string(),
        &f.person,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(assistant.spent_on(&today()), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_stops_a_private_model_call_and_releases_its_reservation() {
    let f = Fixture::new([Reply::never()]).await;
    f.change(
        WorkspaceAgents::SET_AGENT_SPEND_LIMIT.with(workspace_agents::SetAgentSpendLimit {
            agent: tilo_resource::Id::from_raw("scout"),
            limit_micros: Some(1000),
        }),
    )
    .await;
    let day = selected(f.host.workspaces(), f.workspace, &f.person, true)
        .await
        .unwrap();
    let review = &day.options;
    let stop = Arc::new(AtomicBool::new(true));
    assert_eq!(
        f.run(&review.route, None, stop.clone()).await,
        Err(refused(CANCELLED))
    );
    assert!(f.scripted.asked().is_empty());
    stop.store(false, Ordering::Release);
    let cancel = async {
        while f.scripted.asked().is_empty() {
            tokio::task::yield_now().await;
        }
        assert!(day.model.reserved_by(&day.spender) > 0);
        assert!(f.options().await.is_err(), "a second call cannot overspend");
        stop.store(true, Ordering::Release);
    };
    let (answer, ()) = tilo_test_env::within("a private assessment stops", async {
        tokio::join!(f.run(&review.route, None, stop.clone()), cancel)
    })
    .await;
    assert_eq!(answer, Err(refused(CANCELLED)));
    assert_eq!(f.scripted.asked().len(), 1);
    assert_eq!(day.model.reserved_by(&day.spender), 0);
    assert_eq!(f.options().await.unwrap().route, review.route);

    // A disconnected device drops the answer future instead of setting
    // the stop flag directly. The pending model call must still end.
    f.scripted.then(Reply::never());
    let stop = Arc::new(AtomicBool::new(false));
    tilo_test_env::within("dropping the answer stops the model", async {
        tokio::select! {
            _ = f.run(&review.route, None, stop.clone()) => panic!("the provider is still working"),
            () = async {
                while f.scripted.asked().len() < 2 {
                    tokio::task::yield_now().await;
                }
            } => {}
        }
        assert!(stop.load(Ordering::Acquire));
        while day.model.reserved_by(&day.spender) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
}
