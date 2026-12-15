//! This session's presence tracks, as a member's client says on them: the workspace's live
//! peer network, which every device of the workspace says its word on.

use std::sync::Arc;

use crate::{Cmd, Device, Link, Outbox, Presence, SayPresence, presence::OwnPresence, topic_of};
use iroh_base::{EndpointAddr, EndpointId};
use tilo_desktop_model::WorkspaceId;
use tilo_user_identity::DeviceCert;

/// Where a client's presence frames go on `peer`'s session: the live session of the workspace each
/// frame names, or nothing where this session holds none — presence is ephemeral, and the next
/// change says where its sender is.
#[must_use]
pub fn saying(peer: &Link) -> Arc<dyn SayPresence> {
    Arc::new(Saying { peer: peer.clone() })
}

/// The device `cert` makes on the peer network: its own device key and label, belonging to the person its
/// root signed for.
#[must_use]
pub fn device(cert: &DeviceCert) -> Option<Device> {
    let publisher = EndpointId::from_bytes(&cert.device_public_key).ok()?;
    Some(Device {
        publisher,
        endpoint: EndpointAddr::new(publisher),
        person: Some(cert.user_public_key),
        name: cert.device_label.clone(),
    })
}

/// A program's presence in the workspace `workspace` (its UUID), which `peer` already took part in:
/// it says as `label` of the person `cert` belongs to, and nothing of itself until its word is set.
/// What an agent and `tilo mcp` say on, so every member's board draws them beside the people.
#[must_use]
pub fn enter(peer: &Link, cert: &DeviceCert, label: &str, workspace: &str) -> Option<Presence> {
    let workspace_id = WorkspaceId::parse(workspace)?;
    let presence = Presence::over(
        Some(crate::Saying::Frames(saying(peer))),
        &device(cert)?,
        OwnPresence {
            label: label.to_owned(),
            user: Some(hex::encode(cert.user_public_key)),
            ..OwnPresence::default()
        },
    );
    let topic = topic_of(workspace_id);
    presence.taking_part(&[(topic, workspace.to_owned())], Some(topic));
    Some(presence)
}

struct Saying {
    peer: Link,
}

impl std::fmt::Debug for Saying {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("live session")
    }
}

impl SayPresence for Saying {
    fn say(
        &self,
        workspace: WorkspaceId,
        frames: &[(u32, collab_types::presence::Presence)],
    ) -> Result<(), String> {
        // The peer network numbers the objects it carries itself; the numbers are the board's count.
        let frames = frames.iter().map(|(_, frame)| frame.clone()).collect();
        Ok(self.peer.send(Cmd::Presence(topic_of(workspace), frames))?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tilo_live::presence::{Call, Own, Point};
    use tilo_lock::MutexRecover as _;
    use tilo_server_protocol::live::LiveResource;

    const WORKSPACE: &str = "6b3f9a10-0000-4000-8000-00000000000c";

    /// The publisher `seed` names.
    fn publisher(seed: u8) -> [u8; 32] {
        iroh_base::SecretKey::from_bytes(&[seed; 32])
            .public()
            .as_bytes()
            .to_owned()
    }

    fn presence(seed: u8, saying: Option<crate::Saying>) -> Presence {
        let publisher = EndpointId::from_bytes(&publisher(seed)).expect("a publisher");
        Presence::over(
            saying,
            &Device {
                publisher,
                endpoint: EndpointAddr::new(publisher),
                person: Some([3; 32]),
                name: "writer".into(),
            },
            OwnPresence {
                label: "Writer helper".into(),
                user: Some(hex::encode([3; 32])),
                ..OwnPresence::default()
            },
        )
    }

    /// The agent's own word, heard by the person's board: the same presence a person's devices
    /// speak, from a device that says it is an agent.
    #[test]
    fn an_agents_word_is_heard_as_an_agents_view_of_itself() {
        let agent = presence(7, None);
        let topic = topic_of(WorkspaceId::parse(WORKSPACE).expect("a workspace"));
        agent.taking_part(&[(topic, WORKSPACE.to_owned())], Some(topic));
        let focus = LiveResource {
            app: "so.tilo.notes".into(),
            record: "file:/workspace/Notes/brief.md".into(),
        };
        let view = crate::presence::view(
            0,
            tilo_clock::unix_now_ms(),
            "Writer helper",
            [0x7c, 0x3a, 0xed],
            Some("New note".into()),
            Some(&focus),
            None,
        );
        agent.set_where(None, Some(Box::new(view)));
        let said = agent.take_said();
        assert!(!said.is_empty(), "the board said nothing");

        let person = presence(9, None);
        person.taking_part(&[(topic, WORKSPACE.to_owned())], Some(topic));
        let from = EndpointId::from_bytes(&publisher(7)).expect("a publisher");
        for frame in &said {
            person.heard_presence(WORKSPACE, from, frame);
        }
        let heard = person
            .members(WORKSPACE)
            .into_iter()
            .find(|member| member.publisher == hex::encode(publisher(7)))
            .expect("the agent's view reached the person's board");
        assert_eq!(heard.label, "Writer helper");
        assert!(heard.agent, "an agent says it is one");
        assert_eq!(heard.activity.as_deref(), Some("New note"));
        assert_eq!(
            heard.focus.as_ref().map(|focus| focus.document.clone()),
            Some(hex::encode(focus.short_digest()))
        );
    }

    #[derive(Debug, Default)]
    struct Daemon {
        generation: AtomicU64,
        words: Mutex<Vec<(WorkspaceId, Option<Own>)>>,
        calls: Mutex<Vec<(WorkspaceId, Option<Call>)>>,
    }

    impl crate::TellWord for Daemon {
        fn generation(&self) -> u64 {
            self.generation.load(Ordering::Relaxed)
        }

        fn tell(
            &self,
            workspace: WorkspaceId,
            word: Option<Own>,
            _: Vec<(String, String, collab_types::presence::ShellPresence)>,
        ) {
            self.words.lock_recover().push((workspace, word));
        }

        fn join(&self, workspace: WorkspaceId, call: Option<Call>) {
            self.calls.lock_recover().push((workspace, call));
        }
    }

    impl Daemon {
        fn take_words(&self) -> Vec<(WorkspaceId, Option<Own>)> {
            let mut words = std::mem::take(&mut *self.words.lock_recover());
            words.sort_by_key(|(workspace, _)| *workspace);
            words
        }
    }

    #[test]
    fn an_idle_desktop_restores_presence_once_per_workspace_when_its_daemon_restarts() {
        let daemon = Arc::new(Daemon::default());
        let desktop = presence(7, Some(crate::Saying::Word(daemon.clone())));
        let [home, studio] = [1, 2].map(WorkspaceId::from_u128);
        let both = [home, studio].map(|id| (topic_of(id), id.to_string()));
        let point = |workspace, tab| {
            desktop.taking_part(&both, Some(topic_of(workspace)));
            daemon.words.lock_recover().clear();
            let pointer = Point {
                tab,
                x: 8.0,
                y: 32.0,
            };
            desktop.set_where(Some(pointer), None);
            let words = daemon.take_words();
            let [(id, Some(word))] = words.as_slice() else {
                panic!("one pointer move should reach its workspace: {words:?}");
            };
            assert_eq!((*id, word.pointer), (workspace, Some(pointer)));
            word.clone()
        };
        let at_home = point(home, 11);
        let at_studio = point(studio, 42);
        let call = Call::decode("review", false, false).expect("a voice channel");
        assert!(desktop.in_call(Some(call.clone())));
        desktop.wave(&hex::encode(publisher(9)));
        assert!(daemon.take_words().iter().any(|(id, word)| {
            *id == studio
                && word
                    .as_ref()
                    .is_some_and(|w| w.call.is_some() && w.wave.is_some())
        }));

        // No input follows the restart. Each workspace gets its own last view
        // without a second wave or a claim that the new daemon joined the call.
        daemon.generation.store(1, Ordering::Relaxed);
        desktop.taking_part(&both, Some(topic_of(studio)));
        assert_eq!(
            daemon.take_words(),
            [(home, Some(at_home)), (studio, Some(at_studio.clone()))]
        );
        desktop.taking_part(&both, Some(topic_of(studio)));
        assert!(daemon.take_words().is_empty());

        // The person left Home while disconnected. Its departure goes through
        // without first telling the replacement daemon that the person is there.
        daemon.generation.store(2, Ordering::Relaxed);
        let remaining = [(topic_of(studio), studio.to_string())];
        let mut left = Vec::new();
        desktop.hold(
            &remaining,
            Some(topic_of(studio)),
            |_, _| panic!("the desktop already holds Studio"),
            |topic| left.push(topic),
        );
        assert_eq!(left, [topic_of(home)]);
        assert_eq!(
            daemon.take_words(),
            [(home, None), (studio, Some(at_studio))]
        );
        desktop.taking_part(&remaining, Some(topic_of(studio)));
        assert!(daemon.take_words().is_empty());
        assert!(desktop.set_where(None, None));
        let next = daemon.take_words();
        assert!(matches!(next.as_slice(), [(id, Some(word))]
            if *id == studio && word.wave.is_none() && word.call.is_none()));
        assert_eq!(*daemon.calls.lock_recover(), [(studio, Some(call))]);
    }
}
