//! Exercise the desktop through its real daemon socket protocol. A pipe left
//! unanswered stalls admission, and dropping the daemon end refuses the open.

use super::*;
use crate::workspace_view::{ShellAsks, WorkspaceView};
use runtime_collab::wire::shell::{WorkspaceReading, resource};
use tilo_live::link::{self, Toward};
use tilo_live::live_session::{Join, LiveSession};
use tilo_live::relay::{Admission, Denied, Peer, Relay, RelayAuthority};
use tilo_session_client::engine::ServiceAnswer;
use tokio::io::DuplexStream;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::timeout;

const DEVICE: [u8; 32] = [3; 32];
const PROMPT: Duration = Duration::from_millis(100);

struct NoAsks;

impl ShellAsks for NoAsks {
    fn account(
        &self,
        _: &str,
        _: &str,
        _: serde_json::Map<String, serde_json::Value>,
    ) -> ServiceAnswer {
        panic!("opening the desktop's links should not change the account")
    }

    fn invoke(&self, _: Option<String>, _: tilo_actions::remote::InvokeRequest) -> ServiceAnswer {
        panic!("opening a link should not invoke an action")
    }
}

struct Desktop {
    live: Live,
    incoming: mpsc::UnboundedReceiver<DuplexStream>,
    generation: watch::Sender<u64>,
    wake: Arc<Notify>,
    polls: Arc<AtomicU64>,
    worker: tokio::task::JoinHandle<()>,
}

impl Desktop {
    fn holding(workspaces: &[WorkspaceId]) -> Self {
        let wake = Arc::new(Notify::new());
        let waking = Arc::clone(&wake);
        let live = Live::new(DEVICE, Arc::new(move || waking.notify_one()));
        let view = Arc::new(WorkspaceView::new([1; 32], DEVICE, Arc::new(NoAsks)));
        for workspace in workspaces {
            let reading = WorkspaceReading {
                id: workspace.to_string(),
                ..WorkspaceReading::default()
            };
            let value = serde_json::to_string(&reading).unwrap();
            view.apply(&resource(&reading.id), Some(&value)).unwrap();
        }
        live.follow_workspaces(view);
        let (send, incoming) = mpsc::unbounded_channel();
        let links: Links = Arc::new(move || {
            let (near, far) = tokio::io::duplex(1 << 16);
            send.send(far).unwrap();
            let (read, write) = tokio::io::split(near);
            Box::pin(async move {
                Ok((
                    Box::new(read) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
                    Box::new(write) as Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
                ))
            })
        });
        assert!(live.shared.links.set(links).is_ok());
        let (generation, linking) = watch::channel(0);
        let shared = Arc::clone(&live.shared);
        let polls = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&polls);
        let worker = tokio::spawn(async move {
            let mut following = std::pin::pin!(follow_links(&shared, linking));
            std::future::poll_fn(|context| {
                count.fetch_add(1, Ordering::Relaxed);
                following.as_mut().poll(context)
            })
            .await;
        });
        Self {
            live,
            incoming,
            generation,
            wake,
            polls,
            worker,
        }
    }

    async fn request(&mut self) -> (WorkspaceId, DuplexStream) {
        let mut pipe = self.incoming.recv().await.unwrap();
        let Toward::Call { workspace } = link::read_route(&mut pipe).await.unwrap() else {
            panic!("only workspace routes belong to the desktop's live links");
        };
        (WorkspaceId::parse(&workspace).unwrap(), pipe)
    }

    async fn stop(self) {
        drop(self.generation);
        timeout(PROMPT, self.worker).await.unwrap().unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_relink_interrupts_a_stalled_open_and_another_workspaces_backoff() {
    let both = [1, 2].map(WorkspaceId::from_u128);
    let mut desktop = Desktop::holding(&both);
    let (blocked, stalled) = timeout(PROMPT, desktop.request()).await.unwrap();
    let (refused, pipe) = timeout(PROMPT, desktop.request()).await.unwrap();
    assert_ne!(blocked, refused);
    drop(pipe);

    // Let the transport exhaust its short burst of attempts. The unavailable
    // workspace then rests, even when the same view is announced again.
    let quiet = Duration::from_millis(500);
    let mut retries = 0_u32;
    while let Ok((workspace, pipe)) = timeout(quiet, desktop.request()).await {
        assert_eq!(workspace, refused);
        retries = retries.saturating_add(1);
        assert!(retries < 10, "the workspace never backed off");
        drop(pipe);
    }
    assert!(retries > 0);
    desktop.live.workspace_arrived();
    assert!(timeout(PROMPT, desktop.request()).await.is_err());

    desktop.generation.send_replace(1);
    let (one, first) = timeout(PROMPT, desktop.request()).await.unwrap();
    let (two, second) = timeout(PROMPT, desktop.request()).await.unwrap();
    assert_eq!(BTreeSet::from([one, two]), BTreeSet::from(both));
    drop(stalled);
    // Ending the session must also interrupt both unanswered admissions.
    desktop.stop().await;
    drop((first, second));
}

/// A local workspace needs no remote admission.
struct Local;

impl RelayAuthority for Local {
    fn admit<'a>(&'a self, _: Peer, _: &'a [u8]) -> Admission<'a> {
        Box::pin(std::future::ready(Err(Denied)))
    }
}

#[tokio::test(start_paused = true)]
async fn an_idle_desktop_reopens_an_ended_link_and_stops_when_the_workspace_leaves() {
    let workspace = WorkspaceId::from_u128(1);
    let mut desktop = Desktop::holding(&[workspace]);
    let (asked, pipe) = timeout(PROMPT, desktop.request()).await.unwrap();
    assert_eq!(asked, workspace);
    let relay = Relay::new(Arc::new(Local));
    let keys =
        key_group::KeyGroup::create(workspace, key_group::MemberKey::generate("owner").unwrap())
            .unwrap()
            .content_keys()
            .unwrap();
    let session = LiveSession::local(
        &relay,
        &Join {
            scope: tilo_live::scope::Scope::workspace(workspace.to_string()),
            device: DEVICE,
            keys: keys.into(),
            roster: tilo_live::roster::Roster::new([DEVICE]),
            publish: true,
            presence: true,
        },
    )
    .unwrap();
    let (read, write) = tokio::io::split(pipe);
    let socket = link::Session::new(read, write, link::End::Listener);
    let serving = tokio::spawn(tilo_live::link_call::serve(
        socket.clone(),
        Arc::new(session),
    ));
    timeout(PROMPT, desktop.wake.notified()).await.unwrap();
    assert!(desktop.live.live_sessions().contains_key(&workspace));
    assert!(timeout(PROMPT, desktop.request()).await.is_err());
    let asleep = desktop.polls.load(Ordering::Relaxed);
    assert!(
        timeout(Duration::from_secs(60), desktop.request())
            .await
            .is_err()
    );
    assert_eq!(desktop.polls.load(Ordering::Relaxed), asleep);

    socket.close(0, "the daemon ended the link");
    let (again, opening) = timeout(PROMPT, desktop.request()).await.unwrap();
    assert_eq!(again, workspace);
    assert!(desktop.live.live_sessions().is_empty());
    let view = desktop.live.shared.view.get().unwrap();
    view.apply(&resource(&workspace.to_string()), None).unwrap();
    drop(opening);
    assert!(
        timeout(Duration::from_secs(60), desktop.request())
            .await
            .is_err()
    );
    desktop.stop().await;
    timeout(PROMPT, serving).await.unwrap().unwrap().unwrap();
}
