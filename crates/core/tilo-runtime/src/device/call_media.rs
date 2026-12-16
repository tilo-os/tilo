//! An app's own place in a workspace's call, on the connection its launcher handed it.
//!
//! A sandboxed app holds no microphone, camera or live session: its views say what its person
//! did — join the call a voice channel holds, mute, share a camera or a screen, which pictures
//! the view draws — and read the call's status back. The device's call service holds the
//! capture, asks the person for each the first time, and joins the call on the live session the
//! daemon holds; the app reaches it over the one connection its launcher placed for it
//! ([`super::local::Frames::of_an_app`]), and every command is bound to that connection's app,
//! its workspace and its grants by the caller's context, checked again before each.
//!
//! A command is answered on the same connection once the call service has it: a watch and a
//! picture collection are held there — by the page that shows the view, within its own limits,
//! or by this device up to [`WATCH_DEADLINE`] and [`PICTURES_DEADLINE`] — and must never hold
//! the app's other frames, so each runs apart from the line's reader. Which call a command
//! reaches is the device's to say, by the instance that asked it ([`ReachOf`]). A connection
//! that ends fences what it asked, so a crashed view joins nothing and captures nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tilo_action_line::frame_line;
use tilo_action_line_serve::{CallLanes, Take};
use tilo_actions::remote::native_media::{self, Request, Snapshot, WATCH_DEADLINE};
use tilo_actions::remote::{ActionCallError, RemoteActionMessage};
use tilo_app_host::collab_app_broker::{CallMediaConnection, CallReach};

use super::services::Daemon;
use super::workspaces::block_on_owned;
use crate::seats::AppAt;

/// Where the lane writes what it answers the app later: the connection's own writer.
pub(crate) type Out = Arc<dyn Fn(String) + Send + Sync>;

/// Which call a command of the connection's process reaches, by the instance it names (none for
/// a connection that runs no instance), as the device that handed the instances over says.
pub(crate) type ReachOf = Arc<dyn Fn(Option<u64>) -> CallReach + Send + Sync>;

/// How many commands of one app's call run at once. An app holds one watch and one picture
/// collection outstanding; anything past this is refused rather than held.
const MAX_INFLIGHT: usize = 16;

/// The call lane an app's connection carries: the commands of the call its views take part in,
/// and the answers written back once the device's call service has them.
pub(crate) struct CallMediaLane {
    connection: CallMediaConnection,
    reach_of: ReachOf,
    out: Out,
    inflight: Arc<AtomicUsize>,
}

/// One command in flight: the lane's count falls when this is dropped, after the answer is
/// written or when the thread ends without writing one.
struct InFlight(Arc<AtomicUsize>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl CallMediaLane {
    #[must_use]
    pub(crate) fn new((connection, reach_of): (CallMediaConnection, ReachOf), out: Out) -> Self {
        Self {
            connection,
            reach_of,
            out,
            inflight: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// The app's process ended, or its connection did: nothing it joined stays, and nothing it
    /// captures runs.
    pub(crate) fn disconnect(&self) {
        self.connection.disconnect();
    }

    /// One command of the call `reach` names, as the call service answers it. A page's command is
    /// the page's own to give up: its per-request limit is the only one, so the view always hears
    /// the page's account. Every other command is this device's, and `held` bounds it.
    pub(crate) async fn answer(
        connection: CallMediaConnection,
        reach: CallReach,
        request: Request,
    ) -> Result<Snapshot, String> {
        if matches!(reach, CallReach::Page(_)) {
            return connection.command_reaching(reach, request).await;
        }
        let held = held(&request);
        match tokio::time::timeout(held, connection.command_reaching(reach, request)).await {
            Ok(result) => result,
            Err(_) => Err("the call service did not answer in time".to_owned()),
        }
    }

    /// One command of the app's call, answered on the connection once the call service has it.
    fn take_command(&self, correlation: u64, instance: Option<u64>, request: Request) -> Take {
        if !request.dispatch_valid() {
            return Take::Answer(frame_line(RemoteActionMessage::CallMediaResult {
                correlation,
                result: Err(ActionCallError::InvalidRequest {
                    reason: "invalid call command".to_owned(),
                }),
            }));
        }
        if self.inflight.fetch_add(1, Ordering::AcqRel) >= MAX_INFLIGHT {
            self.inflight.fetch_sub(1, Ordering::AcqRel);
            return Take::Answer(frame_line(RemoteActionMessage::CallMediaResult {
                correlation,
                result: Err(ActionCallError::Unavailable {
                    reason: "the call of this connection has too many commands waiting".to_owned(),
                }),
            }));
        }
        let connection = self.connection.clone();
        let reach = (self.reach_of)(instance);
        let out = Arc::clone(&self.out);
        let inflight = Arc::clone(&self.inflight);
        let started = std::thread::Builder::new()
            .name("tilo-call-media".into())
            .spawn(move || {
                let _in_flight = InFlight(inflight);
                let result = block_on_owned(Self::answer(connection, reach, request));
                out(answer_line(correlation, result));
            });
        if started.is_err() {
            self.inflight.fetch_sub(1, Ordering::AcqRel);
            return Take::Answer(frame_line(RemoteActionMessage::CallMediaResult {
                correlation,
                result: Err(ActionCallError::Unavailable {
                    reason: "the call service could not be reached".to_owned(),
                }),
            }));
        }
        Take::Silent
    }
}

impl Drop for CallMediaLane {
    fn drop(&mut self) {
        self.disconnect();
    }
}

impl CallLanes for CallMediaLane {
    fn take(&self, message: &RemoteActionMessage) -> Take {
        match message {
            RemoteActionMessage::CallMediaRequest {
                correlation,
                request,
            } => self.take_command(*correlation, None, request.clone()),
            RemoteActionMessage::InstanceCallMediaRequest {
                correlation,
                instance,
                request,
            } => self.take_command(*correlation, Some(*instance), request.clone()),
            _ => Take::NotCall,
        }
    }
}

/// How long the device keeps one command before it answers regardless: a watch and a picture
/// collection are held for their own holds, every other command for the service's answer.
fn held(request: &Request) -> Duration {
    match request.command {
        native_media::Command::Watch { .. } => WATCH_DEADLINE,
        native_media::Command::Pictures { .. } => native_media::PICTURES_DEADLINE,
        _ => native_media::REPLY_TIMEOUT,
    }
}

/// The line one command's answer is written as. An answer past the frame bound is answered with
/// the refusal that says so rather than a line the app cannot read.
pub(crate) fn answer_line(correlation: u64, result: Result<Snapshot, String>) -> String {
    let message = RemoteActionMessage::CallMediaResult {
        correlation,
        result: result.map_err(|reason| ActionCallError::Unavailable { reason }),
    };
    let frame = tilo_actions::remote::RemoteActionFrame::new(message);
    match frame.encode() {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => frame_line(RemoteActionMessage::CallMediaResult {
            correlation,
            result: Err(ActionCallError::Unavailable {
                reason: "the call's status is too large to carry".to_owned(),
            }),
        }),
    }
}

/// The device's call service as the app connection `daemon` serves for `at` reaches it, bound
/// to that app process, and which call each of its instances reaches: `None` for a daemon that
/// serves no calls, and for an app whose signed manifest declares no `calls`, whose commands are
/// both refused as on a device with no calls.
pub(crate) fn connection_for(
    daemon: &Arc<Daemon>,
    at: &AppAt,
) -> Option<(CallMediaConnection, ReachOf)> {
    if !daemon.app_declares(&at.app, tilo_app_package::manifest::CALLS) {
        return None;
    }
    let broker = daemon.app_action_broker()?;
    let held = Arc::downgrade(daemon);
    let (app, workspace, pid) = (at.app.clone(), at.workspace.clone(), at.pid);
    let current: Arc<dyn Fn() -> Result<(), String> + Send + Sync> = Arc::new(move || {
        let daemon = held
            .upgrade()
            .ok_or_else(|| "this computer's daemon is stopping".to_string())?;
        daemon
            .app_of(pid)
            .filter(|(named, in_workspace)| *named == app && *in_workspace == workspace)
            .ok_or_else(|| "the app's process ended".to_string())?;
        // An update that takes `calls` out of the app's manifest takes its lane with it, on a
        // connection already open too.
        if daemon.app_declares(&app, tilo_app_package::manifest::CALLS) {
            Ok(())
        } else {
            Err(native_media::NO_CALL_MEDIA_LANE.to_owned())
        }
    });
    let resolving = Arc::downgrade(daemon);
    let reach_of: ReachOf = Arc::new(move |instance| {
        resolving.upgrade().map_or(CallReach::Nothing, |daemon| {
            daemon.call_reach(pid, instance)
        })
    });
    let connection = broker
        .state()
        .call_media(u64::from(pid), &at.app, &at.workspace, current)?;
    Some((connection, reach_of))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    use std::io::Write as _;
    use tilo_actions::remote::native_media::{Command, Input, Roster, Shown};

    use tilo_action_line::LineClient;
    use tilo_action_line_serve::serve_lines_with;
    use tilo_actions::remote::{Caller, HostedContentPuts};
    use tilo_app_host::collab_app_broker::{
        CallMediaFuture, CallMediaServices, MediaRequestContext,
    };

    use super::*;

    const ADA: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";

    /// This device's call as the test holds it: who is joined, what the person sends, and the
    /// watch a command can be held on until the test lets it go.
    #[derive(Default)]
    struct Fake {
        state: Mutex<State>,
        live: AtomicBool,
        disconnects: std::sync::atomic::AtomicU32,
        holds: Mutex<std::collections::VecDeque<tokio::sync::oneshot::Receiver<()>>>,
        /// Told each time a command takes a hold: the watch is inside the service and holds its
        /// slot.
        taken: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    }

    #[derive(Default)]
    struct State {
        joined: Option<String>,
        muted: bool,
        camera: bool,
        commands: Vec<Command>,
    }

    fn snapshot(state: &State) -> Snapshot {
        let mut snapshot = Snapshot::unavailable();
        snapshot.input_id = Some("mic-a".to_owned());
        snapshot.inputs = vec![Input {
            id: "mic-a".to_owned(),
            label: "Built-in".to_owned(),
        }];
        snapshot.rosters = state
            .joined
            .as_ref()
            .map(|channel| {
                vec![Roster {
                    channel_id: channel.clone(),
                    people: vec![ADA.to_owned()],
                    cameras: Vec::new(),
                    screens: Vec::new(),
                    muted: Vec::new(),
                    deafened: Vec::new(),
                    bridges: Vec::new(),
                    bridged: Vec::new(),
                }]
            })
            .unwrap_or_default();
        // The other member's frames reach this device's call: the status says they speak.
        snapshot.speaking = state.joined.iter().map(|_| ADA.to_owned()).collect();
        snapshot.state = if state.joined.is_some() {
            native_media::State::Live
        } else {
            native_media::State::Idle
        };
        snapshot.muted = state.muted || state.joined.is_none();
        snapshot.capture_active = state.joined.is_some() && !state.muted;
        snapshot.camera = state.camera;
        snapshot.revision = 1;
        snapshot
    }

    impl Fake {
        #[expect(
            clippy::significant_drop_tightening,
            reason = "the fake's one state is read and written together"
        )]
        fn apply(&self, request: &Request) -> Snapshot {
            let mut state = self.state.lock().expect("the fake call");
            match &request.command {
                Command::Join { channel_id } => {
                    state.joined = Some(channel_id.clone());
                    state.muted = false;
                }
                Command::Leave => {
                    state.joined = None;
                    state.muted = true;
                }
                Command::SetMuted { muted } => state.muted = *muted,
                Command::SetCamera { on } => state.camera = *on,
                Command::Watch { .. }
                | Command::Pictures { .. }
                | Command::Show { .. }
                | Command::Status
                | Command::SetDeafened { .. }
                | Command::SelectInput { .. }
                | Command::SelectCamera { .. }
                | Command::SetScreen { .. }
                | Command::SetVolume { .. } => {}
            }
            state.commands.push(request.command.clone());
            snapshot(&state)
        }
    }

    impl CallMediaServices for Fake {
        fn command(&self, context: MediaRequestContext, request: Request) -> CallMediaFuture {
            let hold = self.holds.lock().expect("the fake holds").pop_front();
            let signal = self.taken.lock().expect("the fake signal");
            if hold.is_some()
                && let Some(taken) = signal.as_ref()
            {
                let _ = taken.send(());
            }
            drop(signal);
            let revalidated = context.revalidate();
            // A watch is held until the test lets it go, as the real service holds one for the
            // change it waits on.
            if let Some(hold) = hold {
                let status = snapshot(&self.state.lock().expect("the fake call"));
                Box::pin(async move {
                    revalidated?;
                    let _ = hold.await;
                    Ok(status)
                })
            } else {
                let result = revalidated.map(|()| self.apply(&request));
                Box::pin(std::future::ready(result))
            }
        }

        fn disconnect(&self, _peer_id: u64) {
            self.disconnects
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let mut state = self.state.lock().expect("the fake call");
            state.joined = None;
        }
    }

    /// The app end of a line served by a lane over `connection`, whose answers the lane writes
    /// on the same connection, as the daemon's does, and the lane itself, so a test can see the
    /// commands it holds.
    fn lane_line(
        connection: tilo_app_host::collab_app_broker::CallMediaConnection,
    ) -> (LineClient, std::thread::JoinHandle<()>, Arc<CallMediaLane>) {
        let idle = LineClient::over(std::io::empty(), std::io::sink()).expect("an idle provider");
        let (near, far) = tilo_socket::pair().expect("a line between the app and the device");
        let writing = std::sync::Arc::new(std::sync::Mutex::new(
            far.try_clone().expect("the lane's writer"),
        ));
        let out: Out = Arc::new(move |line: String| {
            if let Ok(mut writer) = writing.lock() {
                let _ = writeln!(writer, "{line}");
            }
        });
        let reach_of: ReachOf = Arc::new(|_| CallReach::Window);
        let lane = Arc::new(CallMediaLane::new((connection, reach_of), out));
        let serving_lane = Arc::clone(&lane);
        let reader = std::io::BufReader::new(far.try_clone().expect("the serving end"));
        let serving = std::thread::spawn(move || {
            serve_lines_with(
                |_| Ok((idle.clone(), Caller::local_system())),
                &HostedContentPuts::default(),
                None,
                reader,
                far,
                None,
                Some(serving_lane.as_ref()),
            );
        });
        (
            LineClient::of_stream(near).expect("the app end"),
            serving,
            lane,
        )
    }

    fn lane(fake: &Arc<Fake>) -> tilo_app_host::collab_app_broker::CallMediaConnection {
        let live = Arc::clone(fake);
        let context = MediaRequestContext::daemon_line(
            7,
            "test.app".to_owned(),
            "workspace".to_owned(),
            Arc::new(move || {
                if live.live.load(Ordering::Acquire) {
                    Ok(())
                } else {
                    Err("the app's process ended".to_owned())
                }
            }),
        );
        let service: Arc<dyn CallMediaServices> = fake.clone();
        tilo_app_host::collab_app_broker::CallMediaConnection::new(service, context)
    }

    fn command(calls: &LineClient, intent: u64, command: Command) -> Result<Snapshot, String> {
        calls
            .call_media(Request {
                version: 1,
                intent,
                command,
            })
            .map_err(|error| error.to_string())
    }

    /// One app's call over a line the device serves: it joins the call, hears who speaks there,
    /// mutes, leaves; a held watch does not hold its other commands; once its process is gone
    /// it is refused with why, and a dropped connection leaves the call.
    #[test]
    fn an_app_joins_hears_mutes_and_leaves_on_its_line() {
        let fake = Arc::new(Fake {
            live: AtomicBool::new(true),
            ..Fake::default()
        });
        let (client, serving, _) = lane_line(lane(&fake));

        // Join the workspace's call: the status says who is in it and who speaks.
        let joined = command(
            &client,
            1,
            Command::Join {
                channel_id: "voice:standup".to_owned(),
            },
        )
        .expect("the call takes the join");
        assert_eq!(joined.state, native_media::State::Live);
        assert_eq!(joined.rosters[0].people, vec![ADA.to_owned()]);
        assert_eq!(
            joined.speaking,
            vec![ADA.to_owned()],
            "the other member's frames are heard by this device's call"
        );
        assert!(!joined.muted && joined.capture_active);

        // What the view draws is said, and a microphone chosen, while the call is live.
        let shown = command(
            &client,
            0,
            Command::Show {
                pictures: vec![Shown {
                    person: ADA.to_owned(),
                    source: native_media::PictureSource::Camera,
                    layer: native_media::PictureLayer::Mid,
                }],
            },
        )
        .expect("the call is told which pictures are drawn");
        assert_eq!(shown.state, native_media::State::Live);

        // Mute: the call stops hearing this person.
        command(&client, 3, Command::SetMuted { muted: true }).expect("the call mutes");
        let muted = command(&client, 0, Command::Status).expect("the status is read");
        assert!(muted.muted && !muted.capture_active);
        assert!(
            fake.state
                .lock()
                .expect("the fake call")
                .commands
                .contains(&Command::SetMuted { muted: true }),
            "the device's call heard the mute"
        );

        // Leave: the call is over here.
        let left = command(&client, 5, Command::Leave).expect("the call is left");
        assert_eq!(left.state, native_media::State::Idle);
        assert!(fake.state.lock().expect("the fake call").joined.is_none());

        // The app's process ended: its commands are refused with why.
        fake.live.store(false, Ordering::Release);
        let refused = command(&client, 0, Command::Status).expect_err("a dead process is refused");
        assert!(refused.contains("process ended"), "{refused}");

        // A dropped connection leaves the call and fences capture.
        drop(client);
        serving.join().expect("the lane's serving ends");
        assert_eq!(
            fake.disconnects.load(Ordering::Acquire),
            1,
            "the connection that ended fenced the process"
        );
    }

    /// A held watch answers on the same connection without holding the app's next command: a
    /// view that waits for who joins next still reads the call's status now.
    #[test]
    fn a_held_watch_does_not_hold_the_next_command() {
        let fake = Arc::new(Fake {
            live: AtomicBool::new(true),
            ..Fake::default()
        });
        let (client, serving, _) = lane_line(lane(&fake));
        command(
            &client,
            1,
            Command::Join {
                channel_id: "voice:standup".to_owned(),
            },
        )
        .expect("the call takes the join");

        // A watch whose answer waits on a second command having been asked and answered.
        let (release, held) = tokio::sync::oneshot::channel();
        fake.holds.lock().expect("the fake holds").push_back(held);
        let (taken, watching) = std::sync::mpsc::channel();
        *fake.taken.lock().expect("the fake signal") = Some(taken);
        let watch = client.call_media_ask(
            1,
            Request {
                version: 1,
                intent: 0,
                command: Command::Watch { revision: 1 },
            },
        );
        assert!(watch.is_ok(), "the watch is taken");
        watching
            .recv()
            .expect("the watch reaches the call service and is held there");

        let status = command(&client, 0, Command::Status).expect("the status is read meanwhile");
        assert_eq!(status.state, native_media::State::Live);

        let _ = release.send(());
        let mut answered = Vec::new();
        for _ in 0..500 {
            answered.extend(client.call_media_answers());
            if !answered.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let (_, result) = answered.pop().expect("the held watch is answered");
        assert_eq!(
            result.expect("the watch's status").state,
            native_media::State::Live
        );
        drop(client);
        serving.join().expect("the lane's serving ends");
    }

    /// Waits until the lane has given back every slot it took. An answer is written a moment
    /// before the answering thread drops its slot, so a client that has its answers may still
    /// find the lane full; yielding to that thread waits on the event without a guessed time.
    fn slots_all_returned(lane: &CallMediaLane) {
        for _ in 0..1_000_000 {
            if lane.inflight.load(Ordering::Acquire) == 0 {
                return;
            }
            std::thread::yield_now();
        }
        assert_eq!(
            lane.inflight.load(Ordering::Acquire),
            0,
            "every command's slot is given back"
        );
    }

    /// A lane frees a command's slot once its answer is written: a call view's watches and steps
    /// keep reaching the call long past the number that may run at once. The bound still refuses
    /// what is asked while that many are held.
    #[test]
    fn a_lane_frees_every_slot_it_takes() {
        let fake = Arc::new(Fake {
            live: AtomicBool::new(true),
            ..Fake::default()
        });
        let (client, serving, lane) = lane_line(lane(&fake));

        // More commands than may run at once, each answered before the next is asked.
        for _ in 0..(MAX_INFLIGHT + 4) {
            command(&client, 0, Command::Status).expect("the status is read");
        }
        slots_all_returned(&lane);

        // As many watches as may run at once fill the lane; the next command is refused rather
        // than held behind them. Each watch says when the call service holds it, so the fill is
        // observed rather than assumed.
        let (taken, holds_taken) = std::sync::mpsc::channel();
        *fake.taken.lock().expect("the fake signal") = Some(taken);
        std::thread::scope(|scope| {
            let mut releasing = Vec::new();
            let mut watches = Vec::new();
            for _ in 0..MAX_INFLIGHT {
                let (release, held) = tokio::sync::oneshot::channel();
                fake.holds.lock().expect("the fake holds").push_back(held);
                releasing.push(release);
                let client = client.clone();
                watches
                    .push(scope.spawn(move || command(&client, 0, Command::Watch { revision: 1 })));
            }
            for _ in 0..MAX_INFLIGHT {
                holds_taken
                    .recv_timeout(Duration::from_secs(30))
                    .expect("every watch reaches the call and holds its slot");
            }
            let refused = command(&client, 0, Command::Status)
                .expect_err("the lane holds as many as it may at once");
            assert!(refused.contains("too many commands waiting"), "{refused}");

            // Each answer frees its slot.
            for release in releasing {
                let _ = release.send(());
            }
            for watch in watches {
                watch
                    .join()
                    .expect("the watch's thread ends")
                    .expect("the watch is answered");
            }
        });
        slots_all_returned(&lane);
        command(&client, 0, Command::Status).expect("the lane takes commands again");
        drop(client);
        serving.join().expect("the lane's serving ends");
    }
}
