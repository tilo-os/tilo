//! Exercise the real signed action and dispatch claim under the same section lock.
use super::*;
use crate::fixtures::{asking, caller, hosted, hosting_device, signed_from, test_host};
use person_device_context::{AnalysisHold, CLEAR, DISTILL, STATUS, SYNC};
use serde_json::json;
use std::sync::atomic::{AtomicU8, Ordering};
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::workspaces::fixtures::remember_admitted;

#[derive(Default)]
struct Primary(AtomicU8);

impl ReviewConsent for Primary {
    fn profile_activation<'a>(
        &'a self,
        _: &'a str,
        _: &'a [u8; 32],
    ) -> analysis::AnalysisFuture<'a, String> {
        Box::pin(async move {
            match self.0.load(Ordering::Relaxed) {
                0 => Err(AnalysisHold::Unavailable),
                op => Ok(op.to_string()),
            }
        })
    }

    fn current<'a>(
        &'a self,
        _: &'a str,
        _: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<ReviewEligibility>> + Send + 'a>> {
        Box::pin(async { None })
    }
}

struct Scan {
    services: PersonServices,
    workspace: String,
    mac: DeviceCert,
    phone: DeviceCert,
    primary: Arc<Primary>,
}

impl Scan {
    async fn call(
        &self,
        sender: &DeviceCert,
        verb: &str,
        body: Value,
    ) -> Result<Value, ActionCallError> {
        let device = caller(sender)
            .in_workspace(&self.workspace)
            .in_new_execution();
        let mut req = asking("", body);
        req.target = person_device_context::target(verb);
        let request = signed_from(&req, &self.workspace, (sender, &device));
        assert!(request.signed.is_some());
        self.services
            .device_context_invoke(
                collab_types::WorkspaceId::parse(&self.workspace),
                &device,
                CallerAuth::Device(Some(sender)),
                &request,
            )
            .await
    }

    async fn update(&self, sender: &DeviceCert, zone: &str) {
        self.call(sender, SYNC, json!({"deviceId":"iphone-main","deviceName":"Phone","platform":"ios",
          "enabledSources":["profile"],"sections":{"profile":{"computerName":"Phone","timezone":zone}}})).await.unwrap();
    }

    fn state(&self) -> DeviceContextStore {
        self.services
            .load_device_context_store(&self.mac.user_public_key)
            .unwrap()
    }

    async fn pending(&self) -> PendingDeviceDistillation {
        self.services
            .person_pending_device_distillation(&self.mac.user_public_key, Some(&self.workspace))
            .await
            .unwrap()
    }

    async fn start(&self, work: &PendingDeviceDistillation) -> bool {
        let deadline = tilo_clock::now()
            .checked_add(std::time::Duration::from_secs(30))
            .unwrap();
        work.dispatch
            .as_ref()
            .unwrap()
            .start(&self.services, Some(&self.workspace), deadline)
            .await
            .unwrap()
    }

    async fn finish(&self, work: &PendingDeviceDistillation) {
        self.services
            .record_device_context_review(
                &self.mac.user_public_key,
                (&work.device_id, &work.record_hash),
                work.dispatch.as_ref(),
                "Phone reviewed",
                0,
                DeviceContextRuntime::now_ms(),
            )
            .await
            .unwrap();
    }

    async fn seal(&self) -> Value {
        self.call(
            &self.mac,
            SYNC,
            serde_json::to_value(a_synced_device("old")).unwrap(),
        )
        .await
        .unwrap();
        self.call(&self.mac, CLEAR, json!({})).await.unwrap();
        self.update(&self.phone, "Europe/Berlin").await;
        let first = self.pending().await;
        assert!(self.start(&first).await);
        self.finish(&first).await;
        self.call(&self.mac, DISTILL, json!({"holdIntro":true}))
            .await
            .unwrap();
        let revision =
            self.call(&self.mac, STATUS, json!({})).await.unwrap()["scanRevision"].clone();
        assert_eq!(revision.as_str().unwrap().len(), 64);
        let mut part = json!({"deviceId":"studio-mac","deviceName":"Studio","platform":"macos",
            "scanRevision":revision,"enabledSources":["messages","notes"],"clearDisabled":true,
            "transfer":{"id":"studio-scan","index":0,"count":2},
            "contentHash":"uploading","sections":{"messages":[]}});
        self.call(&self.mac, SYNC, part.clone()).await.unwrap();
        part["transfer"]["index"] = json!(1);
        part["clearDisabled"] = json!(false);
        part["contentHash"] = json!("complete");
        part["sections"] = json!({"notes":[{"title":"Studio","excerpt":"Meet at Birch Lodge."}]});
        part
    }

    async fn denied(&self, sender: &DeviceCert, part: &Value) {
        let before = self.state();
        let result = self.call(sender, SYNC, part.clone()).await;
        assert!(
            matches!(result, Err(ActionCallError::Refused { .. })),
            "unexpected publication {result:?}"
        );
        assert_eq!(self.state(), before);
    }
}

async fn paired(host: &crate::fixtures::TestHost, mac: DeviceCert) -> Scan {
    let services = PersonServices::of(host.workspaces());
    let (workspace, _, _) = hosted(host.workspaces()).await;
    let (key, phone) = hosting_device();
    remember_admitted(&phone, &key);
    host.workspaces()
        .enter(&workspace, (&phone, &key))
        .await
        .unwrap();
    let primary = Arc::new(Primary(AtomicU8::new(1)));
    let route: Arc<dyn ReviewConsent> = primary.clone();
    services.bind_review_consent(Arc::downgrade(&route));
    Scan {
        services,
        workspace,
        mac,
        phone,
        primary,
    }
}

#[tokio::test]
async fn a_sent_phone_review_keeps_its_generation_until_its_late_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (key, mac) = hosting_device();
    remember_admitted(&mac, &key);
    let host = test_host(dir.path(), &key, &mac).await;
    let scan = paired(&host, mac).await;
    let last = scan.seal().await;
    scan.update(&scan.phone, "Europe/Paris").await;
    let work = scan.pending().await;
    let contender = scan.pending().await;
    assert!(scan.start(&work).await);
    assert!(!scan.start(&contender).await);
    // The presentation can lag the durable handoff.
    scan.services.set_device_distillation_progress(
        &scan.mac.user_public_key,
        Some("queued"),
        None,
        false,
    );
    let status = scan.call(&scan.mac, STATUS, json!({})).await.unwrap();
    assert_eq!(status["distillationStage"], "queued");
    assert!(status.get("retryId").is_none());
    scan.denied(&scan.mac, &last).await;
    assert!(
        scan.services
            .is_current_device_distillation(&scan.mac.user_public_key, &work)
    );
    scan.finish(&work).await;
    scan.call(&scan.mac, SYNC, last.clone()).await.unwrap();
    let done = scan.state();
    assert!(!done.devices["iphone-main"].distillation_pending);
    scan.call(&scan.mac, SYNC, last).await.unwrap();
    assert_eq!(scan.state(), done);
}

#[tokio::test]
async fn only_the_same_owner_and_transfer_can_pass_an_unclaimed_phone_update() {
    let dir = tempfile::tempdir().unwrap();
    let (key, mac) = hosting_device();
    remember_admitted(&mac, &key);
    let host = test_host(dir.path(), &key, &mac).await;
    let scan = paired(&host, mac).await;
    let last = scan.seal().await;
    scan.update(&scan.phone, "Europe/Paris").await;
    let old = scan.pending().await;
    let mut other = last.clone();
    other["transfer"]["id"] = json!("another");
    scan.denied(&scan.mac, &other).await;
    scan.denied(&scan.phone, &last).await;
    for op in [0, 2] {
        scan.primary.0.store(op, Ordering::Relaxed);
        scan.denied(&scan.mac, &last).await;
    }
    scan.primary.0.store(1, Ordering::Relaxed);
    scan.call(&scan.mac, SYNC, last.clone()).await.unwrap();
    assert!(!scan.start(&old).await);
    let done = scan.state();
    let mac = done.attempt(&done.devices["studio-mac"]).unwrap();
    assert!(mac.profile);
    assert_eq!(mac.profile_sender, Some(scan.mac.device_public_key));
    let phone = done.attempt(&done.devices["iphone-main"]).unwrap();
    assert_eq!(phone.state, initial::State::Fresh);
    assert!(!phone.profile);
    scan.call(&scan.mac, SYNC, last).await.unwrap();
    assert_eq!(scan.state(), done);
    for id in ["studio-mac", "iphone-main"] {
        let work = scan.pending().await;
        assert_eq!(work.device_id, id);
        let contender = scan.pending().await;
        assert!(scan.start(&work).await);
        assert!(!scan.start(&contender).await);
        scan.finish(&work).await;
    }
    assert!(
        scan.services
            .person_pending_device_distillation(&scan.mac.user_public_key, Some(&scan.workspace))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_phone_label_cannot_substitute_a_new_writer() {
    let dir = tempfile::tempdir().unwrap();
    let (key, mac) = hosting_device();
    remember_admitted(&mac, &key);
    let host = test_host(dir.path(), &key, &mac).await;
    let scan = paired(&host, mac).await;
    let last = scan.seal().await;
    let (key, other) = hosting_device();
    remember_admitted(&other, &key);
    host.workspaces()
        .enter(&scan.workspace, (&other, &key))
        .await
        .unwrap();
    scan.update(&other, "Europe/Paris").await;
    scan.denied(&scan.mac, &last).await;
}

#[tokio::test]
async fn withdrawing_a_sealed_source_stops_an_otherwise_eligible_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let (key, mac) = hosting_device();
    remember_admitted(&mac, &key);
    let host = test_host(dir.path(), &key, &mac).await;
    let scan = paired(&host, mac).await;
    let last = scan.seal().await;
    scan.update(&scan.phone, "Europe/Paris").await;
    scan.call(
        &scan.mac,
        CLEAR,
        json!({"deviceId":"studio-mac","source":"notes"}),
    )
    .await
    .unwrap();
    scan.denied(&scan.mac, &last).await;
}
