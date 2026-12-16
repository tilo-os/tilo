//! What a board gives a surface that draws people here: everyone's word
//! merged into one row each, their pointer where the surface shows it, and
//! one schedule for what this device says.

use collab_types::presence::{Availability, CallPresence, DESKTOP_APP, Payload, PresenceKey};

use super::*;

const WORKSPACE: &str = "6f1b4a7e-0b2f-4d3a-9a1e-2c3d4e5f6a7b";
const OTHER: &str = "0a2c4e6f-8b1d-4f3a-9c5e-7d9b1f3a5c7e";

fn board() -> Board {
    Board::new(WORKSPACE, [0xf0; 32])
}

fn said(payload: Payload) -> Presence {
    Presence::desktop(WORKSPACE, payload)
}

fn pointed(workspace: &str, tab: u64, x: f32, y: f32) -> Presence {
    Presence::pointing(workspace, tab, x, y)
}

tilo_test_env::scenario! {
    fn a_board_merges_each_members_word_into_one_row;

    phase a_members_parts_merge_into_one_row_and_one_call;
    {
        let mut board = board();
        board.hear([1; 32], &said(Payload::Person { name: "Ada".into() }), 0.0);
        board.hear([1; 32], &said(Payload::Arrived), 1.0);
        board.hear(
            [1; 32],
            &said(Payload::Availability {
                state: "focusing".into(),
                call: Some(
                    CallPresence {
                        channel: "c_voice".into(),
                        name: "voice".into(),
                        bridge: None,
                    }
                    .encode(),
                ),
                camera: true,
                screen: false,
            }),
            2.0,
        );
        board.hear(
            [1; 32],
            &said(Payload::Status {
                text: "  Wiring the live session  ".into(),
                automatic: true,
            }),
            3.0,
        );
        board.certify([1; 32], "aa".repeat(32), "Framework");
        let member = board.present([1; 32]).expect("they are here");
        assert_eq!(member.label(), "Ada");
        assert_eq!(
            member.status,
            Some(Status {
                text: "Wiring the live session".into(),
                automatic: true,
            }),
            "what the device read off their steps stays told apart from their own words"
        );
        assert_eq!(member.availability, Availability::Focusing);
        assert_eq!(member.device, "Framework");
        let calls = board.calls();
        assert_eq!(calls.len(), 1, "one channel, one call");
        assert_eq!(calls[0].name, "voice");
        assert_eq!(calls[0].people[0].label, "Ada");
        assert!(calls[0].people[0].camera && !calls[0].people[0].screen);
    }

    phase only_a_change_draws_and_only_this_workspace_counts;
    {
        let mut board = board();
        let frame = said(Payload::Status {
            text: "Reviewing".into(),
            automatic: false,
        });
        assert!(board.hear([1; 32], &frame, 0.0));
        let drawn = board.revision();
        assert!(!board.hear([1; 32], &frame, 1.0), "the same word again");
        assert_eq!(board.revision(), drawn, "nothing to draw again");
        assert!(
            !board.hear([0xf0; 32], &frame, 2.0),
            "this device is nobody else"
        );
        board.hear([2; 32], &Presence::desktop(OTHER, Payload::Arrived), 3.0);
        assert!(
            board.present([2; 32]).is_none(),
            "another workspace's word is no member here"
        );
    }

    phase a_member_is_drawn_from_the_word_the_board_merged;
    {
        let mut board = board();
        board.hear([1; 32], &said(Payload::Person { name: "Ada".into() }), 0.0);
        board.hear(
            [1; 32],
            &said(Payload::Status {
                text: "Reading".into(),
                automatic: false,
            }),
            0.0,
        );
        board.hear([1; 32], &pointed(WORKSPACE, 7, 12.0, 24.0), 1_000.0);
        board.certify([1; 32], "aa".repeat(32), "Framework");
        let member = board.present([1; 32]).expect("they are here");
        let shown = shown(member, 1_500.0);
        assert_eq!(shown.publisher, hex::encode([1; 32]));
        assert_eq!(shown.label, "Ada");
        assert_eq!(shown.activity.as_deref(), Some("Reading"));
        assert_eq!(shown.device, "Framework");
        assert_eq!(shown.user, Some("aa".repeat(32)));
        assert!(!shown.agent, "a person is not an agent");
        let pointer = shown.pointer.as_ref().expect("their pointer");
        assert_eq!(pointer.tab, "7");
        assert!((pointer.at[0] - 12.0).abs() < 1.0 && (pointer.at[1] - 24.0).abs() < 1.0);
        assert!(
            (pointer.age_ms - 500.0).abs() < f64::EPSILON,
            "how long ago they said it: {}",
            pointer.age_ms
        );
        // A page hands this record to its JavaScript whole: the names it reads
        // are the ones here.
        let json = serde_json::to_value(&shown).expect("a member is JSON");
        assert_eq!(json["pointer"]["ageMs"], 500.0);
        assert_eq!(json["pointer"]["tab"], "7");
        assert_eq!(json["activity"], "Reading");
    }

    phase this_devices_own_row_is_what_this_device_said_here;
    {
        let mut board = board();
        let own = Own {
            label: "Quinten".into(),
            device: "Framework".into(),
            user: Some("bb".repeat(32)),
            availability: Availability::Focusing,
            ..Own::default()
        };
        board.seed(own.clone());
        assert_eq!(
            board.own(),
            &own,
            "a page says who it is before its first word"
        );
        assert!(
            board.due(0.0).is_none(),
            "knowing who it is says nothing itself"
        );
        let shown = own_shown(board.own(), [0xf0; 32]);
        assert_eq!(shown.publisher, hex::encode([0xf0; 32]));
        assert_eq!(shown.label, "Quinten");
        assert_eq!(shown.device, "Framework");
        assert_eq!(shown.availability, "focusing");
        assert!(shown.pointer.is_none());
    }
}

tilo_test_env::scenario! {
    fn a_board_draws_a_pointer_where_it_was_last_said;

    phase a_pointer_is_said_in_the_pixels_of_its_tile_and_a_rest_draws_nothing;
    {
        let mut board = board();
        board.hear([1; 32], &pointed(WORKSPACE, 3, 12.0, 34.0), 1_000.0);
        let member = board
            .present([1; 32])
            .expect("a pointer says they are here");
        assert!(member.here);
        assert_eq!(member.pointer(1_000.0), Some((3, 12.0, 34.0)));
        let over = Tile::new(3, 100.0, 50.0, 400.0, 300.0);
        assert_eq!(
            board.pointers(3, 1_000.0),
            vec![([1; 32], 12.0, 34.0)],
            "the pointer is said in the pixels of the tile it is over, for the surface to place \
         where that tile stands"
        );
        assert_eq!(over.point((12.0, 34.0)), (112.0, 84.0));
        assert!(
            board.pointers(4, 1_000.0).is_empty(),
            "a pointer is only over the tab it is over"
        );
        let drawn = board.revision();
        board.hear([1; 32], &pointed(WORKSPACE, 3, 12.0, 34.0), 1_000.5);
        assert_eq!(board.revision(), drawn, "a resting pointer draws nothing");
        assert_eq!(
            board
                .present([1; 32])
                .expect("still here")
                .pointer_heard_at(),
            Some(1_000.5),
            "a resting pointer said again is still there"
        );
        board.hear([1; 32], &Presence::pointer_left(WORKSPACE, 3), 2_000.0);
        assert!(
            board.pointers(3, 2_000.0).is_empty(),
            "and leaving is drawn"
        );
    }

    phase a_pointer_that_stopped_is_drawn_where_it_was_said_last;
    {
        let mut board = board();
        board.hear([1; 32], &pointed(WORKSPACE, 3, 12.0, 34.0), 1_000.0);
        board.hear([1; 32], &pointed(WORKSPACE, 3, 40.0, 55.0), 1_094.0);
        let moved = board.revision();
        // They stopped there: their device says the same place again.
        board.hear([1; 32], &pointed(WORKSPACE, 3, 40.0, 55.0), 1_300.0);
        assert_ne!(board.revision(), moved, "the pointer stopping is drawn");
        assert_eq!(
            board.pointers(3, 2_000.0),
            vec![([1; 32], 40.0, 55.0)],
            "drawn where they put it, not where its last motion would have carried it"
        );
        let rested = board.revision();
        board.hear([1; 32], &pointed(WORKSPACE, 3, 40.0, 55.0), 4_300.0);
        assert_eq!(board.revision(), rested, "a rest said again draws nothing");
        assert_eq!(board.pointers(3, 5_000.0), vec![([1; 32], 40.0, 55.0)]);
    }

    phase the_caret_a_burst_left_at_stands_whatever_order_its_frames_land_in;
    {
        use collab_types::presence::{ShellPresence, ShellSelection};
        let at = |sent_at_ms: u64, head: &str| {
            said(Payload::Shell(Box::new(ShellPresence {
                seq: 0,
                sent_at_ms,
                label: "Ada".into(),
                agent: false,
                colour: "#38b8f6".into(),
                activity: None,
                place: None,
                size: [1440, 852],
                windows: Vec::new(),
                selection: Some(ShellSelection {
                    anchor: head.into(),
                    head: head.into(),
                    composing: 0,
                }),
                chat: None,
                reaction: None,
            })))
        };
        let caret = |board: &Board| {
            board
                .present([1; 32])
                .and_then(|member| member.shell.as_deref())
                .and_then(|shell| shell.selection.as_ref())
                .map(|selection| selection.head.clone())
        };
        let mut board = board();
        // Three moves of one quick burst; the last one lands before the middle one.
        assert!(board.hear([1; 32], &at(100, "a"), 0.0));
        assert!(board.hear([1; 32], &at(300, "c"), 1.0));
        assert!(
            !board.hear([1; 32], &at(200, "b"), 2.0),
            "a move said before the one taken changes nothing"
        );
        assert_eq!(caret(&board).as_deref(), Some("c"));
        // The same view said again, for loss repair or as a keepalive, still stands.
        board.hear([1; 32], &at(300, "c"), 3.0);
        assert_eq!(caret(&board).as_deref(), Some("c"));
        assert!(board.hear([1; 32], &at(400, "d"), 4.0));
        assert_eq!(caret(&board).as_deref(), Some("d"));
    }
}

tilo_test_env::scenario! {
    fn a_board_says_what_changed_on_this_device_and_nothing_else;

    phase this_device_says_its_whole_self_at_once_and_nothing_unchanged;
    {
        let mut board = board();
        let own = Own {
            label: "Quinten".into(),
            status: Some(Status {
                text: "Wiring the live session".into(),
                automatic: false,
            }),
            ..Own::default()
        };
        board.say(&own);
        let first = board.flush(0.0);
        let payloads: Vec<&Payload> = first.iter().map(|(_, frame)| &frame.payload).collect();
        assert!(
            payloads
                .iter()
                .any(|payload| matches!(payload, Payload::Person { name } if name == "Quinten"))
        );
        assert!(
            payloads
                .iter()
                .any(|payload| matches!(payload, Payload::Arrived))
        );
        assert!(
            payloads
                .iter()
                .any(|payload| matches!(payload, Payload::Availability { .. }))
        );
        for (_, frame) in &first {
            assert_eq!(frame.app, DESKTOP_APP);
            assert_eq!(
                frame.key,
                PresenceKey::Workspace {
                    id: WORKSPACE.into()
                }
            );
        }
        assert!(board.due(REPEATS_MS[0]).is_some(), "the loss repairs");
        assert!(board.due(REPEATS_MS[1]).is_some());
        board.say(&own);
        assert!(
            board.due(KEEPALIVE_MS - 1.0).is_none(),
            "an unchanged word leaves nothing"
        );
        assert!(
            board.due(KEEPALIVE_MS + REPEATS_MS[1]).is_some(),
            "a quiet device restates itself"
        );
    }

    phase a_device_nobody_is_at_says_nothing_and_one_left_by_its_person_says_it_left;
    // A device with no word, a server that only keeps the workspace, says nothing, not even a
    // keepalive, so nobody lists it as here. One whose person goes says it left, and then nothing.
    {
        let mut server = board();
        let mut reader = Board::new(WORKSPACE, [1; 32]);
        server.quiet();
        assert!(server.flush(0.0).is_empty(), "a device nobody is at says nothing");
        assert!(server.due(KEEPALIVE_MS * 3.0).is_none(), "nor restates anything");

        let mut laptop = board();
        laptop.say(&Own {
            label: "Ada".into(),
            ..Own::default()
        });
        for (_, frame) in laptop.flush(0.0) {
            reader.hear([0xf0; 32], &frame, 0.0);
        }
        assert!(reader.here().any(|member| member.publisher == [0xf0; 32]));
        laptop.quiet();
        let later: Vec<Presence> = [300.0, 400.0, 800.0, KEEPALIVE_MS * 3.0, KEEPALIVE_MS * 6.0]
            .into_iter()
            .filter_map(|at| laptop.due(at))
            .flatten()
            .map(|(_, frame)| frame)
            .collect();
        assert!(!later.is_empty(), "the device says it left");
        assert!(
            later
                .iter()
                .all(|frame| matches!(frame.payload, Payload::Left)),
            "a device left by its person says only that it left, and restates nothing: {later:?}"
        );
        for frame in &later {
            reader.hear([0xf0; 32], frame, 1.0);
        }
        assert!(
            reader.here().all(|member| member.publisher != [0xf0; 32]),
            "a device whose person left is not here"
        );
    }

    phase a_wave_is_a_new_wave_each_time_and_an_apps_word_lives_under_its_key;
    {
        let mut board = board();
        let wave = |seq| {
            said(Payload::Wave {
                seq,
                target: "ada".into(),
            })
        };
        assert!(board.hear([1; 32], &wave(1), 0.0));
        assert!(!board.hear([1; 32], &wave(1), 1.0), "the same wave again");
        assert!(board.hear([1; 32], &wave(2), 2.0), "a new wave");
        // A wave from a build that stamps when it waved keeps that time on the member the bar
        // reads, so a greeting still arriving late is told from one waved now.
        let timed = said(Payload::WaveAt {
            seq: 3,
            target: "ada".into(),
            sent_ms: 1_700_000_000_000,
        });
        assert!(board.hear([1; 32], &timed, 4.0), "a wave that knows when");
        assert_eq!(
            board
                .present([1; 32])
                .and_then(|member| member.wave.as_ref())
                .map(|wave| wave.sent_ms),
            Some(1_700_000_000_000)
        );
        let key = PresenceKey::Tab { id: "draft".into() };
        let draft = Presence {
            app: "notes".into(),
            cluster: WORKSPACE.into(),
            key: key.clone(),
            payload: Payload::Composing { composing: true },
            on_behalf: None,
            member: None,
        };
        assert!(board.hear([1; 32], &draft, 3.0));
        assert_eq!(
            board.present([1; 32]).and_then(|member| member.app(&key)),
            Some(&Payload::Composing { composing: true })
        );
        let left = Presence {
            payload: Payload::Left,
            ..draft
        };
        assert!(board.hear([1; 32], &left, 4.0));
        assert_eq!(
            board.present([1; 32]).and_then(|member| member.app(&key)),
            None
        );
        assert!(board.depart([1; 32]));
        assert!(!board.depart([1; 32]), "gone once");
    }

    phase a_shell_says_itself_whole_and_only_when_it_changed;
    {
        use collab_types::presence::{ShellPresence, ShellWindow};
        let view = |label: &str| {
            Box::new(ShellPresence {
                seq: 0,
                sent_at_ms: 0,
                label: label.into(),
                agent: false,
                colour: "#38b8f6".into(),
                activity: None,
                place: Some("2".into()),
                size: [1440, 852],
                windows: vec![ShellWindow {
                    app: "so.tilo.notes".into(),
                    document: [7; 8],
                    rect: [0, 0, 5000, 5000],
                    focused: true,
                }],
                selection: None,
                chat: None,
                reaction: None,
            })
        };
        let mut board = board();
        board.say(&Own {
            label: "Quinten".into(),
            shell: Some(view("Quinten")),
            ..Own::default()
        });
        let first = board.flush(0.0);
        assert!(
            first.iter().any(
                |(_, frame)| matches!(&frame.payload, Payload::Shell(shell) if shell.label == "Quinten")
            ),
            "the shell leaves with the first word"
        );
        // A repeat of the same view says nothing, whatever its clock.
        let mut same = view("Quinten");
        same.sent_at_ms = 99;
        board.say(&Own {
            label: "Quinten".into(),
            shell: Some(same),
            ..Own::default()
        });
        assert!(board.due(MIN_INTERVAL_MS).is_none(), "an unchanged view");
        // A different view is one frame with a sequence of its own.
        board.say(&Own {
            label: "Quinten".into(),
            shell: Some(view("Quinten W.")),
            ..Own::default()
        });
        let said = board.due(1_000.0).expect("the new view leaves");
        let shell = said
            .iter()
            .find_map(|(_, frame)| match &frame.payload {
                Payload::Shell(shell) => Some(shell.clone()),
                _ => None,
            })
            .expect("a shell frame");
        assert_eq!(shell.label, "Quinten W.");
        assert!(shell.seq > 1, "a higher sequence than the first view");
    }

    phase stopping_following_is_said_so_nobody_keeps_showing_it;
    {
        let mut board = board();
        board.say(&Own {
            following: Some("ada".into()),
            ..Own::default()
        });
        let _ = board.flush(0.0);
        board.say(&Own::default());
        let said = board.due(1_000.0).expect("stopping leaves");
        assert!(
            said.iter().any(|(_, frame)| matches!(
                &frame.payload,
                Payload::Following { target } if target.is_none()
            )),
            "a member who stops following says so"
        );
    }

    phase a_status_taken_back_is_said_and_its_reader_forgets_it;
    {
        let mut speaker = board();
        let doing = Own {
            label: "Ada".into(),
            status: Some(Status {
                text: "Editing ‘Plan’ in Notes".into(),
                automatic: true,
            }),
            ..Own::default()
        };
        speaker.say(&doing);
        let mut reader = board();
        for (_, frame) in speaker.flush(0.0) {
            reader.hear([1; 32], &frame, 1.0);
        }
        assert_eq!(
            reader.present([1; 32]).and_then(|member| member.activity()),
            Some(("Editing ‘Plan’ in Notes", true))
        );
        speaker.say(&Own {
            status: None,
            ..doing
        });
        let burst = speaker.flush(2.0);
        assert!(
            burst.iter().any(
                |(_, frame)| matches!(&frame.payload, Payload::Status { text, .. } if text.is_empty())
            ),
            "clearing is a frame of its own"
        );
        for (_, frame) in burst {
            reader.hear([1; 32], &frame, 3.0);
        }
        assert_eq!(
            reader.present([1; 32]).and_then(|member| member.activity()),
            None
        );
    }
}

tilo_test_env::scenario! {
    fn a_board_forgets_a_member_only_when_their_presence_ends;

    phase a_member_who_comes_back_is_a_stay_of_its_own;
    {
        let mut board = board();
        board.hear([1; 32], &said(Payload::Arrived), 0.0);
        let first = board.present([1; 32]).expect("here").epoch;
        assert!(board.here().any(|member| member.publisher == [1; 32]));
        board.hear([1; 32], &said(Payload::Arrived), 1.0);
        assert_eq!(
            board.present([1; 32]).expect("here").epoch,
            first,
            "a restated arrival is the same stay"
        );
        board.hear([1; 32], &said(Payload::Left), 2.0);
        assert!(!board.here().any(|member| member.publisher == [1; 32]));
        board.hear([1; 32], &said(Payload::Arrived), 3.0);
        assert!(
            board.present([1; 32]).expect("here").epoch > first,
            "coming back begins a new stay, never the one before"
        );
    }

    phase a_member_whose_presence_ended_is_taken_down_at_once;
    // The live session says a member's presence ended with their session (an empty body,
    // `live_session::Heard::left`): the board takes them down at once, without waiting
    // out their silence, and a later word of theirs is a new stay.
    {
        let mut board = board();
        let arrived = said(Payload::Arrived).encode().expect("a frame");
        assert!(board.heard([1; 32], &arrived, 0.0));
        assert!(
            board.heard([1; 32], &[], 1.0),
            "the end of their presence is a change"
        );
        assert!(board.present([1; 32]).is_none(), "they are gone at once");
        assert!(!board.heard([1; 32], &[], 2.0), "and gone only once");
        assert!(board.heard([1; 32], &arrived, 3.0));
        assert!(
            board.here().any(|member| member.publisher == [1; 32]),
            "back again"
        );
    }

    phase a_member_who_goes_quiet_is_forgotten_and_one_who_keeps_talking_is_not;
    {
        let mut board = board();
        board.say(&Own {
            label: "Me".into(),
            ..Own::default()
        });
        board.due(0.0);
        for member in [[1; 32], [2; 32]] {
            board.hear(member, &said(Payload::Arrived), 0.0);
        }
        // Only the second keeps saying itself, as every device here does on its
        // keepalive; the first closed without a word.
        let mut now = 0.0;
        for _ in 0..4 {
            now += KEEPALIVE_MS;
            board.hear([2; 32], &said(Payload::Arrived), now);
            board.due(now);
        }
        assert!(now >= SILENT_MS, "longer than a member may stay quiet");
        let here: Vec<Device> = board.here().map(|member| member.publisher).collect();
        assert_eq!(
            here,
            vec![[2; 32]],
            "the quiet member is gone, the other stays"
        );
        assert!(board.present([1; 32]).is_none(), "nothing of it is kept");
        let revision = board.revision();
        assert!(
            !board.forget_silent(now),
            "forgetting again changes nothing"
        );
        assert_eq!(board.revision(), revision);
    }

    phase a_device_that_could_not_listen_forgets_nobody_for_it;
    // A page busy with one slow frame hears nobody meanwhile: what the others said waits for it. The
    // time it could not listen is not their silence, so nobody leaves its roster for it; a member
    // that stays quiet while it listens again still does.
    {
        let mut board = board();
        board.say(&Own {
            label: "Me".into(),
            ..Own::default()
        });
        board.due(0.0);
        for member in [[1; 32], [2; 32]] {
            board.hear(member, &said(Payload::Arrived), 0.0);
        }
        // One frame took longer than a member may stay quiet.
        let mut now = SILENT_MS + 1_000.0;
        board.due(now);
        let here: Vec<Device> = board.here().map(|member| member.publisher).collect();
        assert_eq!(here, vec![[1; 32], [2; 32]], "both are still here");
        // What the second said while the page drew arrives; the first has gone quiet.
        board.hear([2; 32], &said(Payload::Arrived), now);
        for _ in 0..4 {
            now += KEEPALIVE_MS;
            board.hear([2; 32], &said(Payload::Arrived), now);
            board.due(now);
        }
        let here: Vec<Device> = board.here().map(|member| member.publisher).collect();
        assert_eq!(
            here,
            vec![[2; 32]],
            "the one quiet while it listened is gone"
        );
    }

    phase a_member_only_the_roster_named_is_not_forgotten_for_silence;
    {
        let mut board = board();
        board.certify([1; 32], "ada".into(), "laptop");
        assert!(!board.forget_silent(SILENT_MS * 10.0));
        assert!(board.present([1; 32]).is_some());
    }
}

tilo_test_env::scenario! {
    fn a_board_speaks_for_the_agents_this_device_runs;

    phase the_host_speaks_for_each_run_it_executes_and_nobody_else_does;
    // The workspace's host speaks for the runs it executes: each is a member of
    // its own, an agent named as the host says, spoken by the host. The same
    // word from a device that is neither the host nor here is not heard, and the
    // runs leave with the host or when the governance pins another host.
    {
        use collab_types::presence::{ShellPresence, stand_in};
        let (host, member) = ([3; 32], [4; 32]);
        let run = "agent-session:9";
        let face = Presence::desktop(
            WORKSPACE,
            Payload::Shell(Box::new(ShellPresence {
                seq: 1,
                sent_at_ms: 1,
                label: "Visa backend".into(),
                agent: true,
                colour: "#81a8ff".into(),
                activity: Some("New note".into()),
                place: None,
                size: [0, 0],
                windows: Vec::new(),
                selection: None,
                chat: None,
                reaction: None,
            })),
        )
        .spoken_for(run, "claude-code");
        let mut board = board();
        assert!(
            !board.hear(host, &face, 1.0),
            "no host is pinned here yet: nobody speaks for a run"
        );
        board.set_host(Some(host));
        board.certify(host, "aa".repeat(32), "home-server");
        assert!(
            !board.hear(member, &face, 2.0),
            "a device that is not here speaks for no run"
        );
        assert!(board.hear(host, &face, 3.0));
        let shown = board
            .present(stand_in(host, run))
            .expect("the run is a member");
        assert!(shown.here && shown.agent());
        assert_eq!(shown.label(), "Visa backend");
        assert_eq!(shown.spoken_by, Some(host));
        assert_eq!(shown.device, "home-server", "said on the host's device");
        assert!(
            !board.present(host).is_some_and(|host| host.here),
            "the host itself said nothing"
        );
        let row = super::shown(shown, 3.0);
        assert_eq!(row.spoken_by, Some(hex::encode(host)));
        assert_eq!(row.activity.as_deref(), Some("New note"));
        // The host's runs are nobody's person it can tell: its certificate names who runs the
        // host, not whose agents it executes. The run is still the agent it is, never the run's
        // own id.
        assert!(
            row.member
                .as_ref()
                .is_none_or(|member| member
                    .as_agent()
                    .is_some_and(|(id, _)| id == "claude-code")),
            "the run is the agent it is, never the run's own id: {:?}",
            row.member
        );

        // Another run is another member; both leave with the host.
        assert!(board.hear(host, &face.clone().spoken_for("agent-session:10", "claude-code"), 4.0));
        assert_eq!(board.here().count(), 2);
        board.depart(host);
        assert_eq!(board.here().count(), 0);

        // A host the governance no longer pins speaks for none of them.
        assert!(board.hear(host, &face, 5.0));
        assert!(board.set_host(Some(member)));
        assert!(board.present(stand_in(host, run)).is_none());
    }

    phase an_agents_line_never_rolls_back_to_the_step_before;
    // The line beside an agent's face names the step it is on, never the one
    // before: a view sent again, or one that arrives after a newer view, is the
    // one already taken and is not taken again.
    {
        use collab_types::presence::{ShellPresence, stand_in};
        let (host, run) = ([3; 32], "agent-session:4");
        let saying = |seq: u32, line: &str| {
            Presence::desktop(
                WORKSPACE,
                Payload::Shell(Box::new(ShellPresence {
                    seq,
                    sent_at_ms: u64::from(seq),
                    label: "Claude Code".into(),
                    agent: true,
                    colour: "#81a8ff".into(),
                    activity: Some(line.into()),
                    place: None,
                    size: [0, 0],
                    windows: Vec::new(),
                    selection: None,
                    chat: None,
                    reaction: None,
                })),
            )
            .spoken_for(run, "claude-code")
        };
        let mut board = board();
        board.set_host(Some(host));
        let line = |board: &Board| {
            super::shown(
                board
                    .present(stand_in(host, run))
                    .expect("the run is a member"),
                1.0,
            )
            .activity
        };

        // Each step the run takes is said once, with a higher sequence.
        assert!(board.hear(host, &saying(1, "Looking at the apps"), 1.0));
        assert_eq!(line(&board).as_deref(), Some("Looking at the apps"));
        assert!(board.hear(host, &saying(2, "Editing Notes"), 2.0));
        assert_eq!(line(&board).as_deref(), Some("Editing Notes"));

        // The view of the step before, sent again or arrived late, changes
        // nothing: the line stays on the step the run is on.
        assert!(
            !board.hear(host, &saying(1, "Looking at the apps"), 3.0),
            "the step before is not news"
        );
        assert_eq!(line(&board).as_deref(), Some("Editing Notes"));

        // The next step, in turn, is.
        assert!(board.hear(host, &saying(3, "Reading Notes"), 4.0));
        assert_eq!(line(&board).as_deref(), Some("Reading Notes"));
    }

    phase a_device_speaks_for_the_agents_it_admitted;
    // An agent its person admitted at this device's entry is a member of its own
    // here, spoken for by this device: listed beside everyone else, said on the
    // track under its run, and taken down as it leaves. A board that hears the
    // device lists the agent under that device alone.
    {
        use collab_types::presence::{ShellPresence, stand_in};
        let own = [0xf0; 32];
        let face = |line: &str| ShellPresence {
            seq: 0,
            sent_at_ms: 1,
            label: "Helper".into(),
            agent: true,
            colour: "#81a8ff".into(),
            activity: Some(line.into()),
            place: None,
            size: [0, 0],
            windows: Vec::new(),
            selection: None,
            chat: None,
            reaction: None,
        };
        let mut board = board();
        board.say(&Own {
            label: "Ada".into(),
            device: "laptop".into(),
            ..Own::default()
        });
        // Another member's board hears this device arrive.
        let mut theirs = Board::new(WORKSPACE, [7; 32]);
        for (_, frame) in board.flush(0.0) {
            theirs.hear(own, &frame, 1.0);
        }

        assert!(board.speak_for(&[("helper".into(), "claude-code".into(), face("Waiting"))]));
        let agent = board
            .present(stand_in(own, "helper"))
            .expect("the agent is here");
        assert!(agent.here && agent.agent());
        assert_eq!(agent.spoken_by, Some(own));
        assert_eq!(agent.device, "laptop", "it lists as this device");
        assert!(
            !board.speak_for(&[("helper".into(), "claude-code".into(), face("Waiting"))]),
            "the same face again is no news"
        );
        assert!(board.speak_for(&[("helper".into(), "claude-code".into(), face("Editing Notes"))]));
        let said = board.flush(10.0);
        let for_run: Vec<&Presence> = said
            .iter()
            .map(|(_, frame)| frame)
            .filter(|frame| frame.on_behalf.as_deref() == Some("helper"))
            .collect();
        assert!(
            for_run
                .iter()
                .any(|frame| frame.payload == Payload::Arrived),
            "a restatement says the agent is here: {for_run:?}"
        );

        // That board hears the agent, under this device.
        for (_, frame) in &said {
            theirs.hear(own, frame, 11.0);
        }
        let heard = theirs
            .present(stand_in(own, "helper"))
            .expect("heard there");
        assert!(heard.here && heard.agent());
        assert_eq!(heard.spoken_by, Some(own));
        assert_eq!(
            super::shown(heard, 11.0).activity.as_deref(),
            Some("Editing Notes")
        );

        // It leaves here, and there.
        assert!(board.speak_for(&[]));
        assert!(board.present(stand_in(own, "helper")).is_none());
        let left = board.flush(20.0);
        for (_, frame) in &left {
            theirs.hear(own, frame, 21.0);
        }
        assert!(
            !theirs
                .present(stand_in(own, "helper"))
                .is_some_and(|agent| agent.here),
            "the agent left with its run"
        );

        // It comes back as a new run under the same name, as a second
        // `tilo mcp` does after `tilo agent check` ran: its steps count from
        // the first again, below where the stay before ended, but are said
        // later, and that board takes them rather than keeping the line the
        // run left on.
        let later = |line: &str| ShellPresence {
            sent_at_ms: 2,
            ..face(line)
        };
        assert!(board.speak_for(&[("helper".into(), "claude-code".into(), later("Looking at the apps"))]));
        for (_, frame) in &board.flush(30.0) {
            theirs.hear(own, frame, 31.0);
        }
        let back = theirs
            .present(stand_in(own, "helper"))
            .expect("heard there again");
        assert!(back.here, "the run is here again");
        assert_eq!(
            super::shown(back, 31.0).activity.as_deref(),
            Some("Looking at the apps"),
            "the new run's step, not the one the run before left on"
        );

        // A view of the stay before, arriving late, is not taken over it.
        let mut stale = face("Editing Notes");
        stale.seq = 9;
        assert!(!theirs.hear(
            own,
            &Presence::desktop(WORKSPACE, Payload::Shell(Box::new(stale))).spoken_for("helper", "claude-code"),
            32.0,
        ));
        assert_eq!(
            super::shown(theirs.present(stand_in(own, "helper")).expect("still here"), 32.0)
                .activity
                .as_deref(),
            Some("Looking at the apps")
        );
    }
}

tilo_test_env::scenario! {
    fn a_board_hears_a_persons_device_speak_for_its_runs;

    phase a_run_a_persons_device_speaks_for_is_that_persons_agent;
    // A person's device speaks for the agents it runs, and they work for that person: elsewhere the
    // run is that person's agent, whether the device's person was known before the run arrived
    // or only after.
    {
        use collab_types::presence::{ShellPresence, stand_in};
        let face = said(Payload::Shell(Box::new(ShellPresence {
            seq: 1,
            sent_at_ms: 1,
            label: "Fieldwork".into(),
            agent: true,
            colour: String::new(),
            activity: None,
            place: None,
            size: [0, 0],
            windows: Vec::new(),
            selection: None,
            chat: None,
            reaction: None,
        })));
        let member = |board: &Board, device: [u8; 32], run: &str, at: f64| {
            super::shown(board.present(stand_in(device, run)).expect("the run is here"), at).member
        };
        let mut board = board();
        let (laptop, phone) = ([5; 32], [6; 32]);
        board.hear(laptop, &said(Payload::Arrived), 1.0);
        board.certify(laptop, "ada".into(), "laptop");
        assert!(board.hear(laptop, &face.clone().spoken_for("run-1", "fieldwork"), 2.0));
        assert_eq!(
            member(&board, laptop, "run-1", 2.0),
            Some(collab_types::MemberId::agent("fieldwork", "ada")),
            "the run is the agent of the person at the device that speaks for it"
        );

        board.hear(phone, &said(Payload::Arrived), 3.0);
        assert!(board.hear(phone, &face.spoken_for("run-2", "fieldwork"), 4.0));
        assert_eq!(member(&board, phone, "run-2", 4.0), None, "whose it is is not known yet");
        assert!(board.certify(phone, "bea".into(), "phone"));
        assert_eq!(
            member(&board, phone, "run-2", 5.0),
            Some(collab_types::MemberId::agent("fieldwork", "bea")),
            "the run is theirs once their device is"
        );
    }
}

tilo_test_env::scenario! {
    fn a_bridge_speaks_for_the_people_it_carries;

    phase each_carried_person_is_a_member_of_the_call_of_their_own;
    {
        use collab_types::presence::{Bridged, stand_in};
        let host = [3; 32];
        let member = BridgedMember {
            session: "discord:7001".into(),
            name: "Dana".into(),
            bridged: Bridged {
                service: "discord".into(),
                account: "7001".into(),
                name: "Dana".into(),
                avatar: None,
                linked: None,
            },
            call: Some(Call {
                call: CallPresence {
                    channel: "c_voice".into(),
                    name: "voice".into(),
                    bridge: None,
                },
                camera: false,
                screen: false,
                muted: false,
                deafened: false,
            }),
            words: Vec::new(),
        };
        let call = Call {
            call: CallPresence {
                channel: "c_voice".into(),
                name: "voice".into(),
                bridge: Some("discord".into()),
            },
            camera: false,
            screen: false,
            muted: false,
            deafened: false,
        };
        let mut bridge = Board::new(WORKSPACE, host);
        bridge.say(&Own {
            label: "Discord".into(),
            device: "home-server".into(),
            user: Some("aa".repeat(32)),
            call: Some(call),
            bridged: vec![member],
            ..Own::default()
        });
        let frames = bridge.flush(0.0);

        let mut theirs = board();
        theirs.set_host(Some(host));
        for (_, frame) in &frames {
            theirs.hear(host, frame, 1.0);
        }
        let listed = theirs.calls();
        assert_eq!(listed.len(), 1, "one call: {listed:?}");
        let channel = listed.first().expect("one call");
        let dana = channel
            .people
            .iter()
            .find(|caller| caller.bridged.is_some())
            .expect("the carried person is a participant of their own");
        assert_eq!(dana.label, "Dana");
        assert_eq!(dana.id, hex::encode(stand_in(host, "discord:7001")));
        assert_eq!(
            dana.bridged.as_ref().map(|there| there.account.as_str()),
            Some("7001")
        );
        assert!(
            dana.user.is_none(),
            "the carried person is never the bridge's own person"
        );
        let speaking_for = channel
            .people
            .iter()
            .find(|caller| caller.bridge.is_some())
            .expect("the bridge is in the call too");
        assert_eq!(speaking_for.bridge.as_deref(), Some("discord"));
        assert_eq!(
            speaking_for.id,
            hex::encode(host),
            "the bridge says itself on its own device"
        );

        // One no longer carried leaves the call.
        bridge.say(&Own {
            label: "Discord".into(),
            device: "home-server".into(),
            user: Some("aa".repeat(32)),
            ..Own::default()
        });
        for (_, frame) in &bridge.flush(2.0) {
            theirs.hear(host, frame, 3.0);
        }
        assert!(
            theirs
                .present(stand_in(host, "discord:7001"))
                .is_none_or(|member| !member.here),
            "the person no longer carried has left"
        );
        assert!(
            theirs.calls().is_empty(),
            "the bridge is in no call and carries nobody"
        );
    }

    phase an_apps_persona_is_the_apps_never_a_person;
    // A bridge on Ada's laptop says Dana, whom it carries in from Discord, types in a
    // conversation. Bo's device hears her as the bridge's persona in the bridge's app, never as
    // Ada, whose device said it; a device that is not here speaks as nobody.
    {
        use collab_types::presence::{Bridged, Persona, stand_in};
        let channel = PresenceKey::resource("so.tilo.chat", "channel-1", "TextChannel");
        let dana = Persona {
            service: "discord".into(),
            account: "3001".into(),
            name: "Dana".into(),
        };
        let (app, laptop) = ("so.tilo.discord", [7; 32]);
        let typing = |words: Vec<(String, PresenceKey, Payload)>| Own {
            label: "Ada".into(),
            user: Some("ada".into()),
            bridged: vec![BridgedMember {
                session: dana.session(app),
                name: dana.name.clone(),
                bridged: Bridged {
                    service: dana.service.clone(),
                    account: dana.account.clone(),
                    name: dana.name.clone(),
                    avatar: None,
                    linked: None,
                },
                call: None,
                words,
            }],
            ..Own::default()
        };
        let word = (app.to_owned(), channel.clone(), Payload::Composing { composing: true });
        let mut ada = Board::new(WORKSPACE, laptop);
        ada.say(&typing(vec![word]));
        let (mut bo, mut stranger) = (board(), board());
        for (_, frame) in ada.flush(0.0) {
            bo.hear(laptop, &frame, 1.0);
            if frame.on_behalf.is_some() {
                stranger.hear(laptop, &frame, 1.0);
            }
        }
        bo.certify(laptop, "ada".into(), "laptop");
        assert_eq!(
            bo.app_words(),
            vec![(
                collab_types::MemberId::bot("so.tilo.discord/discord:3001"),
                Some(dana.clone()),
                app.to_owned(),
                channel,
                Payload::Composing { composing: true },
            )],
            "Dana types, as the bridge's persona"
        );
        let stand = bo.present(stand_in(laptop, &dana.session(app))).expect("she is here");
        assert_eq!((stand.user.as_deref(), stand.label()), (None, "Dana"), "never Ada");
        assert!(stranger.app_words().is_empty(), "a device that is not here speaks as nobody");

        // Dana stops typing: her word leaves, though she is still carried in.
        ada.say(&typing(Vec::new()));
        for (_, frame) in ada.flush(3.0) {
            bo.hear(laptop, &frame, 4.0);
        }
        assert!(bo.app_words().is_empty(), "nobody types once she stopped");
    }
}

/// What a device says of its call (the channel, its microphone and hearing, its leave) is the
/// board's own and never an app's word: an app is handed none of it, so an app the device lets
/// take no part in calls learns nothing of one, not even who left.
#[test]
fn a_call_word_is_handed_to_no_app() {
    let mut board = board();
    board.hear([1; 32], &said(Payload::Arrived), 0.0);
    board.certify([1; 32], "aa".repeat(32), "Framework");
    let in_call = |muted: bool| Payload::Availability {
        state: "available".into(),
        call: Some(
            Call {
                call: CallPresence {
                    channel: "c_voice".into(),
                    name: "voice".into(),
                    bridge: None,
                },
                camera: false,
                screen: false,
                muted,
                deafened: muted,
            }
            .encode(),
        ),
        camera: false,
        screen: false,
    };
    board.hear([1; 32], &said(in_call(false)), 1.0);
    board.hear([1; 32], &said(in_call(true)), 2.0);
    assert_eq!(board.calls().len(), 1, "the board hears the call");
    assert!(board.app_words().is_empty(), "no app is handed it");
    board.hear(
        [1; 32],
        &said(Payload::Availability {
            state: "available".into(),
            call: None,
            camera: false,
            screen: false,
        }),
        3.0,
    );
    board.hear([1; 32], &said(Payload::Left), 4.0);
    assert!(board.calls().is_empty(), "the call is left");
    assert!(board.app_words().is_empty(), "nor is its leave");
}
