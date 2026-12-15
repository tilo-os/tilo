//! The collaboration a workspace brings: what its members put on the shell, the calls they are in,
//! the invitations they redeemed, whose view this device follows, and where this person is on the
//! shell for everyone here to read.

use crate::sync::layout::live_record_as;
use collab_types::presence::{ShellPresence, ShellWindow};
use tilo_live::presence::{Point, Tile, anchor};
use tilo_session_core::desktop::navigation;
use ui::PresenceVisibility;

use crate::Session;

impl Session {
    /// Keep the workspaces this session takes part in current with the desktop's, and hand the
    /// desktop who is here.
    pub(crate) fn follow_collaboration(&self) {
        // What became of the invitations redeemed is the directory's to say, and the shell's to
        // show: a workspace this device joined arrives on the shell whether or not this session
        // takes part in the peer network.
        self.shared.follow_enrollments();
        self.shared.report_still_reaching();
        tilo_startup_metrics::launch_present_phase("enrollments");
        // What the workspaces' live sessions heard — presence, a call's voice, a shared window's
        // picture — is taken before what reads it this pass, on a session whose peer network is
        // its daemon's.
        if let Some(sync) = &self.shared.sync {
            sync.follow_live();
        }
        let Some(sync) = &self.shared.sync else {
            return;
        };
        self.shared.handle.read(|tree| sync.follow_desktop(tree));
        tilo_startup_metrics::launch_present_phase("live desktop");
        sync.follow();
        tilo_startup_metrics::launch_present_phase("live sync");
        // This device's call, as everyone in the workspace reads it, and
        // theirs as this session's apps show them: a join or leave reaches a
        // channel's roster on the pass it happened on.
        if let Some(app_wire) = &self.app_wire {
            let name = app_wire.follow_calls(sync, || {
                self.shared
                    .launch
                    .as_ref()
                    .map(|apps| apps.published_rows())
                    .unwrap_or_default()
            });
            // The card of that call, over the windows while the person looks elsewhere.
            self.follow_call_card(app_wire, &name);
            tilo_startup_metrics::launch_present_phase("calls");
            // Where everyone else here types, in this device's windows on the same record.
            let workspaces = self.shared.handle.read(|tree| {
                tree.workspaces
                    .iter()
                    .map(tilo_desktop_model::Workspace::id)
                    .filter(|id| !id.is_nil())
                    .map(|id| id.to_string())
                    .collect()
            });
            app_wire.carets.follow(sync, workspaces);
            // What the workspaces' agents did, drawn in this device's windows on the record each
            // acted in.
            app_wire.carets.narrate(sync.take_narrated());
            tilo_startup_metrics::launch_present_phase("carets");
            self.name_who_is_here(sync);
            tilo_startup_metrics::launch_present_phase("members");
        }
        // Whose view this device follows: their window here comes forward each time the place they
        // work in moves, and their app where no window here shows it. The apps of the workspace
        // are told whom this person follows, so a window shows where that person works.
        if let Some((workspace, member)) = self.shared.follow_people()
            && let Some(follow) = self
                .app_wire
                .as_ref()
                .and_then(crate::app_wire::AppWire::follow_dispatcher)
        {
            follow.set(&workspace, member);
        }
        // Where this person is on this session, so a page here draws their pointer, follows them to the
        // record they work in and shows a mini view of their screen.
        self.say_where_i_am(sync);
        tilo_startup_metrics::launch_present_phase("where I am");
        // The agents the person admitted at this device are here with them.
        self.say_agents_here(sync);
    }

    /// The people of the workspace in front, as its governance names them, those it removed among
    /// them, and whoever is here named and coloured as the bar and People draw them: the
    /// workspace's history names them the same way.
    fn name_who_is_here(&self, sync: &crate::sync::Client) {
        if let Some((workspace, _)) = sync.front_members() {
            let listed = self
                .shared
                .view
                .as_ref()
                .and_then(|view| view.members(&workspace).ok())
                .unwrap_or_default();
            let mut people: Vec<collab_types::Member> = listed.members;
            for (id, name, (r, g, b)) in sync.here().borrow().persons() {
                let person = collab_types::Person::new(id, name);
                let colour = tilo_ui_base::tokens::PresenceHue::nearest_to_srgb(r, g, b)
                    .unwrap_or(person.colour);
                let here = collab_types::Member::of_person(&person.wearing(colour), None);
                match people.iter_mut().find(|member| member.id == here.id) {
                    Some(member) => {
                        if !here.name.trim().is_empty() {
                            member.name = here.name;
                        }
                        member.colour = here.colour;
                    }
                    None => people.push(here),
                }
            }
            // History names the same people, the workspace's agents as its record of them
            // names them, paused and taken-out ones too, whose changes are still theirs, and a
            // change a person's device signed (the workspace's own governance) as that
            // person's: under the device key, or the actor a host writes as.
            let mut members = people.clone();
            members.extend(
                self.shared
                    .agents
                    .roster()
                    .named(&workspace)
                    .into_iter()
                    .map(|named| collab_types::Member::of_software(named.member, named.name)),
            );
            let writers = listed
                .devices
                .into_iter()
                .map(|(member, devices)| {
                    let writers = devices
                        .iter()
                        .flat_map(|device| {
                            [
                                hex::encode(device),
                                tilo_peer_state::workspace_host_actor(device).to_hex_string(),
                            ]
                        })
                        .collect();
                    (member, writers)
                })
                .collect();
            self.shared
                .activity
                .set_people(&workspace, crate::activity::Members { members, writers });
        }
    }

    /// Say where this person is on this session, in the workspace in front: the pointer over the tile
    /// it is on, and their shell — its face, its screen and the window they work in, each window
    /// named by its app and its record's short digest only. Said again only when one of them moved,
    /// so a shell at rest publishes nothing.
    fn say_where_i_am(&self, sync: &crate::sync::Client) {
        let shown = self.shared.handle.shown_tiles();
        let area = self.shared.handle.shown_strip().map(|(_, area, _)| area);
        let (place, focused) = self.shared.handle.read(|tree| {
            (
                tree.active_strip_id().map(|strip| strip.0.to_string()),
                navigation::active_route(tree).map(|route| route.tab),
            )
        });
        let tiles: Vec<Tile> = shown
            .iter()
            .map(|&(tab, rect)| Tile::new(tab, rect.x0, rect.y0, rect.width(), rect.height()))
            .collect();
        // A page has its own live view. A workspace pointer over its generic
        // placeholder would reveal the person's activity even on a private page.
        let pointer = anchor(&tiles, self.compositor.pointer_location())
            .filter(|(tab, ..)| {
                self.shared.handle.read(|tree| {
                    tree.tab(*tab).is_some_and(|window| {
                        tilo_desktop_model::window_share::page_app(&window.tile).is_none()
                    })
                })
            })
            .map(|(tab, x, y)| Point { tab, x, y });
        let own = sync.own();
        let (label, identity) = crate::people::own_face(Some(&own), &self.shared.person);
        // The colour this shell says the person wears is the hue of the root every device knows
        // them by, so the face here is the face every other device draws of them.
        let identity = crate::people::rooted(Some(sync), &identity);
        let (r, g, b) = crate::people::own_rgb(&identity);
        let carets = self.app_wire.as_ref().map(|app_wire| &app_wire.carets);
        let said = |app: &str| carets.and_then(|carets| carets.said_in(app));
        let shell = self.shared.handle.read(|tree| {
            shell(
                tree,
                &self.shared.notes,
                &shown,
                area,
                &Focus {
                    place: place.clone(),
                    focused,
                    label: label.clone(),
                    colour: format!("#{r:02x}{g:02x}{b:02x}"),
                    said: &said,
                },
            )
        });
        // What the people in the workspace in front see of this person is their own choice: their
        // face and where they are, their face alone, or nothing of them at all.
        let sight = self
            .shared
            .handle
            .read(|tree| {
                tree.active_workspace().map(|workspace| {
                    crate::presence_privacy::visibility(&workspace.id().to_string())
                })
            })
            .unwrap_or(PresenceVisibility::WhereIAm);
        let (pointer, shell) = match sight {
            PresenceVisibility::WhereIAm => (pointer, shell),
            PresenceVisibility::ThatImHere => (None, shell.map(crate::presence_privacy::face_only)),
            PresenceVisibility::Nothing => (None, None),
        };
        sync.set_where(pointer, shell);
    }

    /// Speak for the agent sessions the person admitted at this device and the workspace agents it
    /// started, each in the workspace it works in: one presence per session, listed beside everyone
    /// else for everyone there, in its agent's colour, saying what it is doing while it works and
    /// the window of the app it does it in.
    fn say_agents_here(&self, sync: &crate::sync::Client) {
        use tilo_ui_base::step::lines;
        let present = self.shared.agent_sessions.here();
        let sessions: Vec<(String, String, String, ShellPresence)> =
            self.shared.handle.read(|tree| {
                present
                    .into_iter()
                    .map(|present| {
                        let (line, focus) = match &present.doing {
                            // The window of the app it acts in, and what that window is called: the
                            // note, the sheet, the meeting. What it does is said on that record, as
                            // the agent's own mark in that window says it.
                            Some(doing) => {
                                let window = doing.app.as_deref().and_then(|app| {
                                    app_window(tree, &self.shared.notes, &present.workspace, app)
                                });
                                let step = tilo_actions::Step::new(
                                    doing.step.unwrap_or(tilo_actions::StepKind::Work),
                                    window.as_ref().map(|(_, title)| title.as_str()),
                                )
                                .in_app(doing.app.as_deref());
                                (Some(lines::step(&step)), window.map(|(record, _)| record))
                            }
                            // At work on a turn before its first step; idle, it says nothing, and its
                            // face shows it is here and not at work.
                            None => (
                                present.working.then(|| {
                                    lines::step(&tilo_actions::Step::new(
                                        tilo_actions::StepKind::Work,
                                        None,
                                    ))
                                }),
                                None,
                            ),
                        };
                        // The colour the agent wears wherever it shows: its member's, the same for each
                        // of its sessions — the one rule and the one key every surface asks.
                        let (r, g, b) = tilo_ui_base::presence::member_color(
                            &tilo_ui_base::permissions::MemberId::agent(
                                &present.agent,
                                self.shared.person.as_str(),
                            ),
                        );
                        let face = tilo_session_client::presence::view(
                            0,
                            tilo_process_services::time::unix_now_ms(),
                            &present.name,
                            [r, g, b],
                            line,
                            focus.as_ref(),
                            None,
                        );
                        (present.workspace, present.session.0, present.agent, face)
                    })
                    .collect()
            });
        sync.speak_for(&sessions);
    }
}

/// The window of `app` in `workspace` an agent at work there is placed in, by the record it shows,
/// and what the window is called (the note's title, the sheet's name): where an agent at work in
/// that app is, and the record it says it works in.
fn app_window(
    tree: &tilo_desktop_model::Layout,
    notes: &crate::continuations::Continuations,
    workspace: &str,
    app: &str,
) -> Option<(tilo_server_protocol::live::LiveResource, String)> {
    let records = notes.records();
    let held = tree
        .workspaces
        .iter()
        .find(|held| held.id().to_string() == workspace)?;
    held.tabs().find_map(|tab| {
        let record = live_record_as(
            tree,
            tab.id,
            records.get(&tab.id)?,
            notes.app_of(tab.id).as_deref(),
        )?;
        (record.app == app).then(|| (record, tab.title.trim().to_owned()))
    })
}

/// What the shell says about the person and the screen it is of, beside the shell itself.
struct Focus<'a> {
    /// The strip they work in, as the workspace names it.
    place: Option<String>,
    /// The window in front, when a window is.
    focused: Option<tilo_desktop_model::TabId>,
    /// What they are called here.
    label: String,
    /// Their colour here, as `#rrggbb`.
    colour: String,
    /// Where they type in a window of the app named, as their presence says it.
    said: &'a dyn Fn(&str) -> Option<collab_types::presence::ShellSelection>,
}

/// Where this person is on this session, as presence says it to the others: their screen's size and
/// the windows on it, each by its app and its record's short digest only, and which of them they
/// work in — the layout of `area`, the screen's content, by the rule native shells and pages both
/// place by. `None` while the shell shows no screen to place anything on.
fn shell(
    tree: &tilo_desktop_model::Layout,
    notes: &crate::continuations::Continuations,
    shown: &[(tilo_desktop_model::TabId, ui::kurbo::Rect)],
    area: Option<ui::kurbo::Rect>,
    focus: &Focus<'_>,
) -> Option<Box<ShellPresence>> {
    let records = notes.records();
    let layout = crate::sync::layout::placed(
        area,
        shown,
        |tab| {
            let record =
                live_record_as(tree, tab, records.get(&tab)?, notes.app_of(tab).as_deref());
            record.map(|record| (record.app, record.record))
        },
        focus.focused,
    )?;
    Some(Box::new(ShellPresence {
        // The board numbers each view it says: this one only says what changed.
        seq: 0,
        sent_at_ms: tilo_process_services::time::unix_now_ms(),
        label: focus.label.clone(),
        agent: false,
        colour: focus.colour.clone(),
        activity: None,
        place: focus.place.clone(),
        size: [layout.size[0].into(), layout.size[1].into()],
        windows: layout
            .windows
            .iter()
            .map(|window| ShellWindow {
                app: window.app.clone(),
                document: window.record,
                rect: window.rect,
                focused: window.focused,
            })
            .collect(),
        // Where they type, in the window they work in.
        selection: layout
            .windows
            .iter()
            .find(|window| window.focused)
            .and_then(|window| (focus.said)(&window.app)),
        chat: None,
        reaction: None,
    }))
}

#[cfg(test)]
mod tests {
    use collab_types::PeerPresencePayload;
    use collab_types::presence::{Payload, Presence};
    use tilo_desktop_model::{
        GroupId, Layout, Strip, StripId, Tab, TabId, TileContent, WindowGroup, WindowWidth,
        Workspace, WorkspaceId,
    };
    use tilo_server_protocol::live::LiveResource;
    use tilo_session_core::presence::{Follow, Place, Step, Target};
    use ui::kurbo::Rect;

    use super::{Focus, shell};
    use crate::sync::{Client, OwnPresence};

    const WORKSPACE: &str = "0b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5c";
    /// The tab of the Notes window, and the record it shows.
    const NOTES: u64 = 7;
    const RECORD: &str = "notes-1";
    const NOTES_APP: &str = "so.tilo.notes";

    fn device(seed: u8) -> iroh::EndpointId {
        iroh::SecretKey::from_bytes(&[seed; 32]).public()
    }

    /// A shell showing one workspace, with one window called Notes showing [`RECORD`].
    fn layout() -> Layout {
        let workspace = WorkspaceId::parse(WORKSPACE).expect("a workspace id");
        let mut workspace = Workspace::new(workspace, "Shell");
        let mut strip = Strip::new(StripId::from(1), "Main");
        strip.window_groups.push(WindowGroup {
            id: GroupId::from(1_u64),
            tabs: vec![Tab {
                id: TabId::from(NOTES),
                title: "Notes".to_owned(),
                tile: TileContent::LocalApp {
                    app_id: NOTES_APP.to_owned(),
                    label: "Notes".to_owned(),
                    note: String::new(),
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            }],
            active_tab: TabId::from(NOTES),
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        });
        workspace.strips.push(strip);
        Layout {
            workspaces: vec![workspace.clone()],
            active: workspace.id(),
            ..Layout::default()
        }
    }

    /// The window `tab` stands at on the screen's content area, as the shell laid it out.
    fn placed(tab: u64) -> (u64, Rect) {
        (tab, Rect::new(32.0, 80.0, 1248.0, 788.0))
    }

    fn own(label: &str) -> OwnPresence {
        OwnPresence {
            label: label.to_owned(),
            ..OwnPresence::default()
        }
    }

    /// One presence the other device said in the workspace.
    fn said(from: u8, payload: PeerPresencePayload) -> (iroh::EndpointId, Presence) {
        let payload = match payload {
            PeerPresencePayload::Arrived => Payload::Arrived,
            PeerPresencePayload::Person { name } => Payload::Person { name },
            PeerPresencePayload::Shell(shell) => Payload::Shell(shell),
            other => panic!("the tests say no {other:?} as a shell"),
        };
        let _ = from;
        (device(from), Presence::desktop(WORKSPACE, payload))
    }

    /// The shell this session says it is: what it shows, where the person works on it and what they
    /// are called here.
    fn said_shell() -> Box<collab_types::presence::ShellPresence> {
        let tree = layout();
        let notes = named(&[(NOTES, RECORD)]);
        shell(
            &tree,
            &notes,
            &[placed(NOTES)],
            Some(Rect::new(0.0, 36.0, 1280.0, 800.0)),
            &Focus {
                place: Some("1".to_owned()),
                focused: Some(NOTES),
                label: "Quinten".to_owned(),
                colour: "#3b82f6".to_owned(),
                said: &|_| None,
            },
        )
        .expect("the shell has a screen to place its windows on")
    }

    /// The shell's windows as their apps named them, with no app said: read from the tree.
    fn named(held: &[(u64, &str)]) -> crate::continuations::Continuations {
        let notes = crate::continuations::Continuations::default();
        for (tab, record) in held {
            notes.note(*tab, NOTES_APP, WORKSPACE, record);
        }
        notes
    }

    tilo_test_env::scenario! {
        fn a_shell_says_its_place_by_the_record_its_window_shows;

        phase a_page_names_no_private_address_in_presence;
        {
            let mut tree = layout();
            let tab = tree.workspaces[0].strips[0].window_groups[0].tabs.first_mut().unwrap();
            let app = "so.tilo.browser";
            tab.tile = TileContent::Foreign { app_id: app.to_owned(), surface_id: 2 };
            tab.title = "https://example.org/receipt".to_owned();
            let notes = crate::continuations::Continuations::default();
            assert!(notes.note(NOTES, app, WORKSPACE, "local-page"));
            assert!(super::app_window(&tree, &notes, WORKSPACE, app).is_none());
            assert!(crate::sync::layout::bindings_of(&tree, &notes.windows()).is_empty());
        }

        phase an_agents_place_names_the_record_its_window_shows;
        // An agent's place is the window of the app it acts in, named as that window is: a page here
        // following it opens the record and reads the same title beside its face.
        {
            let tree = layout();
            let notes = named(&[(NOTES, RECORD)]);
            let (record, title) = super::app_window(&tree, &notes, WORKSPACE, NOTES_APP)
                .expect("the Notes window is there");
            assert_eq!(record.app, NOTES_APP);
            assert_eq!(record.record, RECORD);
            assert_eq!(title, "Notes", "what the window is called");
            assert_eq!(
                super::app_window(&tree, &notes, WORKSPACE, "so.tilo.sheets"),
                None,
                "no window of an app that shows none"
            );
            // Without the window's record, nothing names where it works: never a wrong window.
            assert_eq!(
                super::app_window(
                    &tree,
                    &crate::continuations::Continuations::default(),
                    WORKSPACE,
                    NOTES_APP
                ),
                None
            );
        }

        phase a_shell_says_where_this_person_works_and_a_page_follows_them_to_it;
        // A shell says where this person is: the app and the record the window they work in shows, so
        // a page here draws them in it. A page showing the same record names that window as theirs,
        // and following them brings it forward.
        {
            let shell = said_shell();
            let [window] = shell.windows.as_slice() else {
                panic!("one window on the shell: {:?}", shell.windows);
            };
            assert_eq!(window.app, NOTES_APP);
            assert_eq!(
                window.document,
                LiveResource {
                    app: NOTES_APP.to_owned(),
                    record: RECORD.to_owned(),
                }
                .short_digest(),
                "the record's short digest, as presence names it"
            );
            assert!(window.focused, "the window they work in");
            assert!(shell.size[0] > 0 && shell.size[1] > 0, "its screen");
            assert_eq!(shell.label, "Quinten", "their name here");
            assert_eq!(shell.colour, "#3b82f6", "their colour here");
            assert!(!shell.agent, "a person, not an agent");

            // The page shows the same record in the same window, and hears them say where they are.
            let (page, _said) = Client::offline(device(0xaa), own("Ben"));
            page.follow_desktop(&layout());
            for greeting in [
                PeerPresencePayload::Person {
                    name: "Quinten".to_owned(),
                },
                PeerPresencePayload::Arrived,
            ] {
                let (from, presence) = said(0xf0, greeting);
                page.heard_presence(WORKSPACE, from, &presence);
            }
            let (from, presence) = said(0xf0, PeerPresencePayload::Shell(shell));
            page.heard_presence(WORKSPACE, from, &presence);
            let notes = named(&[(NOTES, RECORD)]);
            let people = page.people(&layout(), &notes, &|_: &str| Some("Notes".to_owned()));
            let them = people
                .iter()
                .find(|person| person.id == device(0xf0).to_string())
                .expect("they are here");
            assert_eq!(
                them.tab,
                Some(NOTES),
                "the window their record shows is theirs"
            );
            let mut follow = Follow::default();
            follow.follow(Some(them.id.clone()));
            let places: Vec<Place<'_>> = people
                .iter()
                .map(|person| Place {
                    id: &person.id,
                    tab: person.tab,
                    app: None,
                })
                .collect();
            assert_eq!(follow.step(&places), Step::Bring(Target::Window(NOTES)));
            assert_eq!(follow.step(&places), Step::Rest, "brought forward once");
        }
    }
}
