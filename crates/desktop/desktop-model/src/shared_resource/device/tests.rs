use tilo_automerge::ApplyIncoming as _;

use std::collections::BTreeSet;

use super::*;
use crate::ids::StripId;
use crate::layout::{FloatCorner, FloatPlace};
use crate::width::WindowWidth;

const LAPTOP: &str = "aa";
const PC: &str = "bb";
const PERSON: &str = "ada";
/// An app that says its windows run only on the device that opened them: a
/// page lives in that device's engine.
const BROWSER_APP: &str = "so.tilo.browser";

/// What the device numbered `actor` mints: ids `actor * 1000 + n`.
const fn minted(actor: u64, n: u64) -> u64 {
    actor.saturating_mul(1000).saturating_add(n)
}

/// One of the person's devices: its own tree of the workspace and its own
/// copy of the record.
struct Device {
    key: &'static str,
    actor: u64,
    workspace: Workspace,
    doc: AutoCommit,
    /// The record each window this device runs shows, as its session notes
    /// them.
    notes: BTreeMap<u64, String>,
}

impl Device {
    fn new(key: &'static str, identity: WorkspaceId, actor: u8) -> Self {
        Self {
            key,
            actor: u64::from(actor),
            workspace: Workspace::new(identity, "Home"),
            doc: AutoCommit::new().with_actor(automerge::ActorId::from(vec![actor; 16])),
            notes: BTreeMap::new(),
        }
    }

    /// What this device's certificate calls it.
    fn name(&self) -> &'static str {
        if self.key == LAPTOP {
            "Laptop"
        } else {
            "Tower"
        }
    }

    /// The workspace as other devices are to see it: the windows that run
    /// only on this device, a legacy window and one whose app says so, are
    /// hosted on it.
    fn published(&self) -> Workspace {
        let actor = self.actor;
        published(
            self.workspace.clone(),
            &Host {
                device: self.key,
                name: self.name(),
                runs_here: &|app| app.starts_with("org.") || app == BROWSER_APP,
            },
            &|id| id / 1000 == actor,
        )
    }

    /// Write the workspace as it stands here; whether the record changed.
    fn write(&mut self) -> bool {
        let actor = self.actor;
        let mine = move |id: u64| id / 1000 == actor;
        let notes = self.notes.clone();
        let records = move |id: u64| notes.get(&id).cloned();
        let writer = Writer {
            person: Some(PERSON),
            mine: &mine,
            records: &records,
            items: Writer::NOTHING_ITEMED,
        };
        let published = self.published();
        let changed = write(&mut self.doc, self.workspace.id(), &published, &writer).unwrap();
        self.doc.commit();
        changed
    }

    /// A person's change here: applied to the tree, then written to the
    /// record.
    fn change(&mut self, edit: impl FnOnce(&mut Workspace)) {
        edit(&mut self.workspace);
        self.write();
    }

    /// Take in everything `other` wrote, and show it.
    fn hear(&mut self, other: &mut Self) {
        self.doc.merge_incoming(&mut other.doc).unwrap();
        let actor = self.actor;
        fold(
            &self.doc,
            &mut self.workspace,
            self.key,
            &Kept {
                mine: &|id| id / 1000 == actor,
                private: &|_| false,
                closed: &|_| false,
                writing: false,
            },
        );
    }

    /// Where each window is: `(strip, group, tab)`, in order.
    fn places(&self) -> Vec<(u64, u64, u64)> {
        self.workspace
            .strips
            .iter()
            .flat_map(|s| {
                s.window_groups
                    .iter()
                    .flat_map(move |g| g.tabs.iter().map(move |t| (s.id.0, g.id, t.id)))
            })
            .collect()
    }

    fn tab(&self, id: u64) -> &Tab {
        tabs_of(&self.workspace)[&id]
    }
}

fn group(id: u64, tabs: Vec<Tab>) -> WindowGroup {
    WindowGroup {
        id,
        active_tab: tabs[0].id,
        tabs,
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    }
}

fn notes(id: u64) -> Tab {
    Tab {
        id,
        title: format!("Notes {id}"),
        tile: TileContent::Foreign {
            app_id: "so.tilo.notes".into(),
            surface_id: id,
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    }
}

/// A legacy window, running on the device that opened it.
fn editor(id: u64) -> Tab {
    Tab {
        id,
        title: "Text Editor".into(),
        tile: TileContent::Foreign {
            app_id: "org.gnome.TextEditor".into(),
            surface_id: 77,
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    }
}

/// Move window `tab` into a group `to` of strip `strip` (made when absent).
fn move_tab(workspace: &mut Workspace, tab: u64, strip: u64, to: u64) {
    let mut moved = None;
    for g in workspace
        .strips
        .iter_mut()
        .flat_map(|s| &mut s.window_groups)
    {
        if let Some(i) = g.tabs.iter().position(|t| t.id == tab) {
            moved = Some(g.tabs.remove(i));
        }
    }
    for s in &mut workspace.strips {
        s.window_groups.retain(|g| !g.tabs.is_empty());
    }
    let moved = moved.unwrap();
    let strip = workspace
        .strips
        .iter_mut()
        .find(|s| s.id.0 == strip)
        .unwrap();
    match strip.window_groups.iter_mut().find(|g| g.id == to) {
        Some(g) => g.tabs.push(moved),
        None => strip.window_groups.push(group(to, vec![moved])),
    }
}

fn close(workspace: &mut Workspace, tab: u64) {
    for s in &mut workspace.strips {
        for g in &mut s.window_groups {
            g.tabs.retain(|t| t.id != tab);
        }
        s.window_groups.retain(|g| !g.tabs.is_empty());
    }
}

/// A window of an app that says its windows run only on the device that opened
/// them, live on that device.
fn browser(id: u64) -> Tab {
    Tab {
        id,
        title: "Browser".into(),
        tile: TileContent::Foreign {
            app_id: BROWSER_APP.into(),
            surface_id: 88,
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    }
}

/// The laptop's Browser window, as every other device holds it.
fn browser_on_the_laptop() -> TileContent {
    TileContent::HostedWindow {
        app_id: BROWSER_APP.into(),
        label: "Browser".into(),
        host: LAPTOP.into(),
        host_label: "Laptop".into(),
    }
}

const MAIN: u64 = minted(1, 1);
const LATER: u64 = minted(1, 2);
const NOTES_GROUP: u64 = minted(1, 10);
const EDITOR_GROUP: u64 = minted(1, 11);
const LATER_GROUP: u64 = minted(1, 12);
const NOTES: u64 = minted(1, 100);
const EDITOR: u64 = minted(1, 101);
const LATER_NOTES: u64 = minted(1, 102);
const BROWSER_GROUP: u64 = minted(1, 13);
const BROWSER: u64 = minted(1, 103);

/// The laptop opens a notes window and a legacy editor on its main strip,
/// and notes on a second strip; both devices hold that.
fn two_devices() -> (Device, Device) {
    let identity = WorkspaceId::new();
    let mut laptop = Device::new(LAPTOP, identity, 1);
    let mut pc = Device::new(PC, identity, 2);
    laptop.change(|w| {
        let mut main = Strip::new(StripId(MAIN), "Main");
        main.window_groups
            .push(group(NOTES_GROUP, vec![notes(NOTES)]));
        main.window_groups
            .push(group(EDITOR_GROUP, vec![editor(EDITOR)]));
        w.strips.push(main);
        let mut later = Strip::new(StripId(LATER), "Later");
        later
            .window_groups
            .push(group(LATER_GROUP, vec![notes(LATER_NOTES)]));
        w.strips.push(later);
    });
    pc.hear(&mut laptop);
    (laptop, pc)
}

tilo_test_env::scenario! {
    fn devices_settle_the_moves_and_closes_of_a_window;

    phase a_move_made_while_the_window_s_device_is_offline_sticks_and_applies_on_reconnect;
    {
        let (mut laptop, mut pc) = two_devices();
        assert_eq!(pc.places(), laptop.places());

        // The laptop is away. At the pc the person moves the laptop's editor
        // into a group of its own on the other strip, and closes a laptop window.
        let moved_to = minted(2, 1);
        pc.change(|w| {
            move_tab(w, EDITOR, LATER, moved_to);
            close(w, LATER_NOTES);
        });
        let at_pc = vec![(MAIN, NOTES_GROUP, NOTES), (LATER, moved_to, EDITOR)];
        assert_eq!(pc.places(), at_pc);
        // Nothing the pc folds back while the laptop stays away undoes it.
        fold(
            &pc.doc.clone(),
            &mut pc.workspace,
            PC,
            &Kept {
                mine: &|id| id / 1000 == 2,
                private: &|_| false,
                closed: &|_| false,
                writing: false,
            },
        );
        assert_eq!(pc.places(), at_pc);

        // Meanwhile the laptop, offline too, opens a window of its own.
        let opened = minted(1, 103);
        laptop.change(|w| w.strips[0].window_groups[0].tabs.push(notes(opened)));

        // Back online: each takes in what the other did.
        pc.hear(&mut laptop);
        laptop.hear(&mut pc);
        let merged = vec![
            (MAIN, NOTES_GROUP, NOTES),
            (MAIN, NOTES_GROUP, opened),
            (LATER, moved_to, EDITOR),
        ];
        assert_eq!(pc.places(), merged);
        assert_eq!(laptop.places(), merged);

        // The laptop shows its own editor live where the pc put it.
        assert!(matches!(
            laptop.tab(EDITOR).tile,
            TileContent::Foreign { surface_id: 77, .. }
        ));
        // Writing again after the merge changes nothing on either device.
        assert!(!laptop.write());
        assert!(!pc.write());
    }

    phase a_window_a_device_closed_is_not_folded_back_from_the_record;
    {
        let (mut laptop, mut pc) = two_devices();
        // The record as the laptop last wrote it, before the close: it holds the notes window.
        let before_the_close = laptop.doc.clone();
        // The laptop closes its notes window.
        laptop.change(|w| close(w, NOTES));
        pc.hear(&mut laptop);
        assert!(
            !pc.places().iter().any(|(_, _, tab)| *tab == NOTES),
            "the window went on the pc that heard the close"
        );
        // The record still held the window when this device's last write was made, so folding it into
        // the pc lays the window back: a place nothing fills.
        let mut laid_back = laptop.workspace.clone();
        fold(&before_the_close, &mut laid_back, LAPTOP, &Kept::NOTHING);
        assert!(
            laid_back.strips.iter().any(|strip| strip
                .window_groups
                .iter()
                .any(|group| group.tabs.iter().any(|tab| tab.id == NOTES))),
            "fixture: the record holds the window this device closed"
        );
        // Told what this device closed, the fold leaves it out, so the write that follows takes the
        // window's entry out of the record instead of writing it again.
        let closed: BTreeSet<u64> = [NOTES].into();
        let mut laid_out = laptop.workspace.clone();
        fold(
            &before_the_close,
            &mut laid_out,
            LAPTOP,
            &Kept {
                mine: &|id| id / 1000 == 1,
                private: &|_| false,
                closed: &|id| closed.contains(&id),
                writing: true,
            },
        );
        assert!(
            !laid_out.strips.iter().any(|strip| strip
                .window_groups
                .iter()
                .any(|group| group.tabs.iter().any(|tab| tab.id == NOTES))),
            "a window this device closed is not laid back into its pc"
        );
        assert_eq!(
            laid_out
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .count(),
            laptop
                .workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .count(),
            "the windows the pc does hold are still there"
        );
    }

    phase concurrent_moves_of_one_window_settle_in_one_place_on_every_device;
    {
        for order in [false, true] {
            let (mut laptop, mut pc) = two_devices();
            let mut phone = Device::new("cc", laptop.workspace.id(), 3);
            phone.hear(&mut laptop);

            // All offline: each moves the notes window somewhere else.
            laptop.change(|w| move_tab(w, NOTES, MAIN, minted(1, 20)));
            pc.change(|w| move_tab(w, NOTES, LATER, LATER_GROUP));
            phone.change(|w| move_tab(w, NOTES, LATER, minted(3, 30)));

            // They meet in different orders.
            if order {
                laptop.hear(&mut pc);
                laptop.hear(&mut phone);
                pc.hear(&mut phone);
                pc.hear(&mut laptop);
                phone.hear(&mut laptop);
            } else {
                phone.hear(&mut pc);
                phone.hear(&mut laptop);
                laptop.hear(&mut phone);
                pc.hear(&mut laptop);
            }
            let places = laptop.places();
            assert_eq!(pc.places(), places);
            assert_eq!(phone.places(), places);
            assert_eq!(
                places.iter().filter(|(_, _, tab)| *tab == NOTES).count(),
                1,
                "the window is in exactly one place: {places:?}"
            );
            // The others stay where they were.
            assert!(places.contains(&(MAIN, EDITOR_GROUP, EDITOR)));
            assert!(places.contains(&(LATER, LATER_GROUP, LATER_NOTES)));
        }
    }

    phase a_close_wins_over_a_concurrent_move;
    {
        let (mut laptop, mut pc) = two_devices();
        laptop.change(|w| move_tab(w, LATER_NOTES, MAIN, NOTES_GROUP));
        pc.change(|w| close(w, LATER_NOTES));
        laptop.hear(&mut pc);
        pc.hear(&mut laptop);
        assert_eq!(laptop.places(), pc.places());
        assert!(
            !laptop
                .places()
                .iter()
                .any(|(_, _, tab)| *tab == LATER_NOTES)
        );
    }

    phase a_window_runs_on_its_device_and_is_shown_there_wherever_it_is_placed;
    {
        let (mut laptop, mut pc) = two_devices();
        // Everywhere else the laptop's editor is that window running on the
        // laptop, never a copy started there.
        assert_eq!(
            pc.tab(EDITOR).tile,
            TileContent::HostedWindow {
                app_id: "org.gnome.TextEditor".into(),
                label: "Text Editor".into(),
                host: LAPTOP.into(),
                host_label: "Laptop".into(),
            }
        );
        // A Tilo app opens its own instance everywhere.
        assert!(matches!(pc.tab(NOTES).tile, TileContent::LocalApp { .. }));

        // The pc puts the editor beside the notes on the other strip; the
        // laptop shows its live surface there.
        pc.change(|w| move_tab(w, EDITOR, LATER, LATER_GROUP));
        laptop.hear(&mut pc);
        assert_eq!(
            laptop.places(),
            vec![
                (MAIN, NOTES_GROUP, NOTES),
                (LATER, LATER_GROUP, LATER_NOTES),
                (LATER, LATER_GROUP, EDITOR)
            ]
        );
        assert_eq!(laptop.tab(EDITOR).tile, editor(EDITOR).tile);
        assert_eq!(laptop.tab(NOTES).tile, notes(NOTES).tile);
    }

    phase a_window_bound_to_its_device_is_hosted_there_and_stays_its_own_whatever_another_device_writes;
    {
            let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
            // The tower holds the laptop's Browser as that window, running on the
            // laptop: not as an app's window it would open an instance of.
            assert_eq!(tower.tab(BROWSER).tile, browser_on_the_laptop());
            // A window that shows a record is still one every device opens for
            // itself.
            assert!(matches!(
                &tower.tab(NOTES).tile,
                TileContent::LocalApp { app_id, .. } if app_id == "so.tilo.notes"
            ));

            // The tower lays the laptop's Browser elsewhere and writes: the laptop
            // shows its own live window there, and the tower still holds it as the
            // laptop's.
            tower.change(|w| move_tab(w, BROWSER, LATER, LATER_GROUP));
            laptop.hear(&mut tower);
            assert_eq!(laptop.tab(BROWSER).tile, browser(BROWSER).tile);
            assert!(
                laptop.places().contains(&(LATER, LATER_GROUP, BROWSER)),
                "the window is where the other tower put it: {:?}",
                laptop.places()
            );
            assert_eq!(tower.tab(BROWSER).tile, browser_on_the_laptop());

            // Neither tower writing again changes whose window it is.
            laptop.write();
            tower.write();
            tower.hear(&mut laptop);
            laptop.hear(&mut tower);
            assert_eq!(laptop.tab(BROWSER).tile, browser(BROWSER).tile);
            assert_eq!(tower.tab(BROWSER).tile, browser_on_the_laptop());
    }

    phase a_bound_window_another_device_wrote_as_an_app_s_window_is_its_device_s_again;
    {
            let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
            // A tower that took the window for one it opens itself writes it so: the
            // record now lists an app's window under the laptop's tab.
            tower.change(|w| {
                let tab = w
                    .strips
                    .iter_mut()
                    .flat_map(|s| &mut s.window_groups)
                    .flat_map(|g| &mut g.tabs)
                    .find(|tab| tab.id == BROWSER)
                    .unwrap();
                tab.tile = TileContent::LocalApp {
                    app_id: BROWSER_APP.into(),
                    label: "Browser".into(),
                    note: String::new(),
                };
            });
            laptop.hear(&mut tower);
            // The laptop's window keeps its tab and its tile.
            assert_eq!(laptop.tab(BROWSER).tile, browser(BROWSER).tile);
            assert!(laptop.places().contains(&(MAIN, BROWSER_GROUP, BROWSER)));
            // Its next write says whose window it is again, and the other tower
            // holds it as the laptop's, with nothing of its own to open.
            assert!(laptop.write(), "the laptop publishes its window again");
            tower.hear(&mut laptop);
            assert_eq!(tower.tab(BROWSER).tile, browser_on_the_laptop());
            assert_eq!(laptop.tab(BROWSER).tile, browser(BROWSER).tile);
    }
}

/// The laptop opens a Browser window beside what [`two_devices`] hold, and the
/// tower hears of it.
fn with_a_browser_on_the_laptop() -> (Device, Device) {
    let (mut laptop, mut tower) = two_devices();
    laptop.change(|w| {
        w.strips[0]
            .window_groups
            .push(group(BROWSER_GROUP, vec![browser(BROWSER)]));
    });
    tower.hear(&mut laptop);
    (laptop, tower)
}

const COPY: TabId = minted(2, 103);

fn page_group(workspace: &mut Workspace) -> &mut WindowGroup {
    workspace
        .strips
        .iter_mut()
        .flat_map(|strip| &mut strip.window_groups)
        .find(|group| group.id == BROWSER_GROUP)
        .expect("the group with the pages")
}

fn independent_pages() -> (Device, Device) {
    let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
    tower.change(|workspace| {
        let pages = page_group(workspace);
        pages.tabs.push(browser(COPY));
        pages.activate_tab(COPY);
    });
    laptop.hear(&mut tower);
    tower.hear(&mut laptop);
    (laptop, tower)
}

#[test]
fn opening_an_independent_page_preserves_both_readers_and_explicit_selection() {
    use crate::layout::{Applying, LayoutAction};
    use crate::person_view::PersonView;

    let (mut laptop, tower) = independent_pages();
    let id = laptop.workspace.id();
    let tree = |workspace| Layout {
        active: id,
        workspaces: vec![workspace],
        ..Layout::default()
    };
    let mut here = tree(laptop.workspace.clone());
    let mut there = tree(tower.workspace);
    let permissions = here.workspaces[0].policy.clone();
    assert_eq!(page_group(&mut here.workspaces[0]).active_tab, BROWSER);
    assert_eq!(page_group(&mut there.workspaces[0]).active_tab, COPY);
    let mut remote = PersonView::of(&there, id);
    assert!(!remote.front_tab.contains_key(&BROWSER_GROUP));
    // A view kept by an older device still carries its selection. Its other settings apply.
    remote.front_tab.insert(BROWSER_GROUP, COPY);
    remote
        .widths
        .insert(BROWSER_GROUP, WindowWidth::Fraction(700));
    assert!(remote.applied_on_device(&mut here, id));
    let pages = page_group(&mut here.workspaces[0]);
    assert_eq!(pages.width, WindowWidth::Fraction(700));
    assert_eq!(pages.active_tab, BROWSER);

    // Activating the other device's tab here is still a real selection. It grants no
    // permission to watch and is not undone by the next layout or view update.
    let pressed = crate::layout::apply(
        &mut here,
        &LayoutAction::Activate { place: COPY },
        &Applying {
            by_the_person: true,
            author: PERSON,
            shows: &|_, _| None,
            records: &[],
        },
    )
    .unwrap();
    assert!(pressed.changed);
    assert_eq!(page_group(&mut here.workspaces[0]).active_tab, COPY);
    remote.front_tab.insert(BROWSER_GROUP, BROWSER);
    remote.applied_on_device(&mut here, id);
    assert_eq!(page_group(&mut here.workspaces[0]).active_tab, COPY);
    assert_eq!(here.workspaces[0].policy, permissions);
    assert!(
        !PersonView::of(&here, id)
            .front_tab
            .contains_key(&BROWSER_GROUP)
    );
    laptop.workspace = here.workspaces.remove(0);
    fold(&laptop.doc, &mut laptop.workspace, LAPTOP, &Kept::NOTHING);
    assert_eq!(page_group(&mut laptop.workspace).active_tab, COPY);
}

#[test]
fn reopening_a_group_of_pages_starts_on_the_page_that_runs_here() {
    let (laptop, _) = independent_pages();
    for (host, local) in [(LAPTOP, BROWSER), (PC, COPY)] {
        let mut reopened = Workspace::new(laptop.workspace.id(), "Home");
        let permissions = reopened.policy.clone();
        assert!(fold(&laptop.doc, &mut reopened, host, &Kept::NOTHING));
        let pages = page_group(&mut reopened);
        assert_eq!(pages.tabs.len(), 2);
        assert_eq!(pages.active_tab, local);
        assert_eq!(reopened.policy, permissions);
    }
}

const OTHER_PAGE_GROUP: u64 = minted(2, 14);

fn pages_side_by_side() -> (Layout, Layout) {
    let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
    let id = laptop.workspace.id();
    let row = StripId(MAIN);
    tower.change(|workspace| {
        workspace.strips[0]
            .window_groups
            .push(group(OTHER_PAGE_GROUP, vec![browser(COPY)]));
    });
    laptop.hear(&mut tower);
    let tree = |workspace, front| Layout {
        active: id,
        active_group: [(row, front)].into(),
        workspaces: vec![workspace],
        ..Layout::default()
    };
    (
        tree(laptop.workspace, BROWSER_GROUP),
        tree(tower.workspace, OTHER_PAGE_GROUP),
    )
}

#[test]
fn a_new_page_group_does_not_pan_the_other_device_away_from_its_reader() {
    use crate::person_view::PersonView;
    let (mut here, mut there) = pages_side_by_side();
    let id = here.active;
    let row = StripId(MAIN);
    let beside = OTHER_PAGE_GROUP;
    let permissions = here.workspaces[0].policy.clone();
    let mut remote = PersonView::of(&there, id);
    assert!(!remote.front_group.contains_key(&row));
    assert!(!PersonView::of(&here, id).front_group.contains_key(&row));

    // An older view can name the new group. Apply the width it chose without
    // shifting the existing reader to the other side of the viewport.
    remote.front_group.insert(row, beside);
    remote
        .widths
        .insert(BROWSER_GROUP, WindowWidth::Fraction(650));
    remote.applied_on_device(&mut here, id);
    assert_eq!(here.active_group_for(row), Some(BROWSER_GROUP));
    assert_eq!(there.active_group_for(row), Some(beside));
    assert_eq!(
        page_group(&mut here.workspaces[0]).width,
        WindowWidth::Fraction(650)
    );

    // An explicit activation and applying a chosen view still bring that group
    // forward, including a hosted page. Neither operation gives it a share.
    let mut chosen = PersonView::of(&here, id);
    assert!(chosen.bring_forward(&here, COPY));
    assert!(chosen.applied(&mut here, id));
    assert_eq!(here.active_group_for(row), Some(beside));
    assert_eq!(here.workspaces[0].policy, permissions);

    // Another application's group on the same row still follows the person.
    there.set_active_group(row, NOTES_GROUP);
    let notes = PersonView::of(&there, id);
    assert_eq!(notes.front_group.get(&row), Some(&NOTES_GROUP));
    assert!(notes.applied_on_device(&mut here, id));
    assert_eq!(here.active_group_for(row), Some(NOTES_GROUP));
    assert_eq!(here.workspaces[0].policy, permissions);
}

/// The shell draws only maximized windows when the reading contains any.
/// Verify what the person sees as well as where the keyboard stayed.
#[test]
fn a_maximized_page_does_not_cover_an_independent_reader_on_another_device() {
    use crate::layout::{Applying, LayoutAction};
    use crate::person_view::PersonView;

    let (mut here, mut there) = pages_side_by_side();
    let id = here.active;
    let row = StripId(MAIN);
    let settings = here.workspaces[0].policy.clone();
    let maximize = |tree: &mut Layout, strip, maximized| {
        crate::layout::apply(
            tree,
            &LayoutAction::Maximize { strip, maximized },
            &Applying {
                by_the_person: true,
                author: PERSON,
                shows: &|_, _| None,
                records: &[],
            },
        )
        .unwrap()
    };
    let full = |tree: &Layout| {
        crate::reading::of(
            tree,
            tree.active_group_for(row).unwrap().to_string(),
            &crate::reading::Naming {
                workspace: &str::to_owned,
                row: &|name, _| name.to_owned(),
            },
            |_, _| crate::reading::LayoutPlaceReading::default(),
        )
        .strips
        .into_iter()
        .filter(|strip| strip.maximized)
        .map(|strip| strip.active)
        .collect::<Vec<_>>()
    };
    assert!(maximize(&mut there, OTHER_PAGE_GROUP, true).changed);
    let remote = PersonView::of(&there, id);
    remote.applied_on_device(&mut here, id);
    assert_eq!(full(&there), [COPY.to_string()]);
    assert_eq!(here.active_group_for(row), Some(BROWSER_GROUP));
    assert!(full(&here).is_empty(), "the other page covered this one");
    assert_eq!(PersonView::of(&here, id), remote, "no write back");

    assert!(maximize(&mut here, BROWSER_GROUP, true).changed);
    PersonView::of(&here, id).applied_on_device(&mut there, id);
    assert_eq!(full(&here), [BROWSER.to_string()]);
    assert_eq!(full(&there), [COPY.to_string()]);
    assert!(maximize(&mut here, BROWSER_GROUP, false).changed);
    assert!(full(&here).is_empty());

    // An agent setting the same size cannot steal the local selection.
    let agent = crate::layout::apply(
        &mut here,
        &LayoutAction::Maximize {
            strip: OTHER_PAGE_GROUP,
            maximized: true,
        },
        &Applying {
            by_the_person: false,
            author: PERSON,
            shows: &|_, _| None,
            records: &[],
        },
    )
    .unwrap();
    assert!(!agent.changed);
    assert_eq!(here.active_group_for(row), Some(BROWSER_GROUP));

    // The other page still responds to an explicit Maximize here, even
    // though the person already made it large on the other device.
    assert!(maximize(&mut here, OTHER_PAGE_GROUP, true).changed);
    assert_eq!(here.active_group_for(row), Some(OTHER_PAGE_GROUP));
    assert_eq!(full(&here), [COPY.to_string()]);
    assert_eq!(here.workspaces[0].policy, settings);
}

#[test]
fn a_page_can_fill_another_display_without_covering_the_reader() {
    use crate::person_view::PersonView;
    let (mut here, _) = pages_side_by_side();
    let monitor = |id| crate::Display {
        id,
        monitor: format!("Display {id}"),
        x: 1280.0 * f64::from(id),
        y: 0.0,
        width: 1280.0,
        height: 800.0,
        primary: id == 0,
    };
    let mut view = PersonView::of(&here, here.active);
    view.maximized.insert(OTHER_PAGE_GROUP);
    let id = here.active;
    assert!(view.applied_on_device(&mut here, id));
    let fills = |tree: &Layout| {
        tree.workspaces[0].strips[0]
            .window_groups
            .iter()
            .any(|g| g.id == OTHER_PAGE_GROUP && tree.maximized_here(g))
    };
    here.reconcile_displays(&[monitor(0), monitor(1)]);
    assert!(
        here.outputs
            .move_group(&here.workspaces, OTHER_PAGE_GROUP, 1)
    );
    assert!(fills(&here));
    here.reconcile_displays(&[monitor(0)]);
    assert!(!fills(&here));
    here.reconcile_displays(&[monitor(0), monitor(1)]);
    assert!(fills(&here));
    assert_eq!(PersonView::of(&here, id), view);
}

#[test]
fn pages_on_one_device_still_follow_the_persons_tab_choice() {
    use crate::person_view::PersonView;
    let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
    let other = minted(1, 104);
    laptop.change(|workspace| {
        let pages = page_group(workspace);
        pages.tabs.push(browser(other));
        pages.activate_tab(other);
    });
    tower.hear(&mut laptop);
    let id = laptop.workspace.id();
    let tree = |workspace| Layout {
        workspaces: vec![workspace],
        ..Layout::default()
    };
    let view = PersonView::of(&tree(laptop.workspace), id);
    assert_eq!(view.front_tab.get(&BROWSER_GROUP), Some(&other));
    let mut elsewhere = tree(tower.workspace);
    view.applied_on_device(&mut elsewhere, id);
    assert_eq!(page_group(&mut elsewhere.workspaces[0]).active_tab, other);
}

#[test]
fn cold_start_prefers_a_local_group_only_over_an_unselected_remote_page() {
    let (mut laptop, mut tower) = with_a_browser_on_the_laptop();
    let row = StripId(MAIN);
    let local = minted(2, 14);
    tower.change(|workspace| {
        workspace.strips[0]
            .window_groups
            .push(group(local, vec![browser(COPY)]));
    });
    laptop.hear(&mut tower);
    let mut workspace = Workspace::new(laptop.workspace.id(), "Home");
    assert!(fold(&laptop.doc, &mut workspace, PC, &Kept::NOTHING));
    let mut selection = HashMap::new();
    // An ordinary window first is still the default, even with both pages to its right.
    let main = workspace
        .strips
        .iter_mut()
        .find(|strip| strip.id == row)
        .unwrap();
    main.window_groups
        .sort_by_key(|group| group.id != NOTES_GROUP);
    assert!(!initial_page_groups(&workspace, PC, &mut selection));
    assert!(selection.is_empty());

    let main = workspace
        .strips
        .iter_mut()
        .find(|strip| strip.id == row)
        .unwrap();
    main.window_groups
        .sort_by_key(|group| group.id != BROWSER_GROUP);
    let arranged = workspace.strips.clone();
    assert!(initial_page_groups(&workspace, PC, &mut selection));
    assert_eq!(selection.get(&row), Some(&local));
    assert_eq!(workspace.strips, arranged);

    selection.insert(row, BROWSER_GROUP);
    assert!(!initial_page_groups(&workspace, PC, &mut selection));
    assert_eq!(selection.get(&row), Some(&BROWSER_GROUP));
    selection.insert(row, NOTES_GROUP);
    assert!(!initial_page_groups(&workspace, PC, &mut selection));
    assert_eq!(selection.get(&row), Some(&NOTES_GROUP));
}

/// The layout contains a place for a browser regardless of whether its owner offers
/// a live view. A change of site must never be a change of the shared desktop.
#[test]
fn a_page_keeps_its_title_address_and_opening_target_on_the_host() {
    let (mut laptop, mut tower) = two_devices();
    let mut page = browser(BROWSER);
    page.set_window_title("https://example.org/account?receipt=123");
    page.rename("Invoice for Ada");
    page.view = "private item".into();
    laptop.workspace.strips[0]
        .window_groups
        .push(group(BROWSER_GROUP, vec![page.clone()]));
    let written = laptop.published();
    let mine = |id: u64| id / 1000 == laptop.actor;
    let record = |id: u64| (id == BROWSER).then(|| "local page".to_owned());
    let item = |id: u64| (id == BROWSER).then(|| "https://example.org/start".to_owned());
    write(
        &mut laptop.doc,
        laptop.workspace.id(),
        &written,
        &Writer {
            person: Some(PERSON),
            mine: &mine,
            records: &record,
            items: &item,
        },
    )
    .unwrap();
    laptop.doc.commit();
    // Check the actual document, before a viewer can filter any of its fields.
    let stored = crate::shared_resource::read_as_kept(&laptop.doc, None).unwrap();
    let remote = stored.tree.tab(BROWSER).unwrap();
    assert_eq!(remote.tile, browser_on_the_laptop());
    assert_eq!(remote.title, "Browser");
    assert!(remote.app_title.is_none() && remote.view.is_empty());
    assert!(stored.records.is_empty() && stored.items.is_empty());
    // An action on the layout itself writes without going through the device's
    // copy. Its bindings are held to the same rule.
    let mut direct = stored.clone();
    direct.records.push((BROWSER, "another local page".into()));
    direct
        .items
        .push((BROWSER, "https://example.org/secret".into()));
    assert!(!crate::shared_resource::write(&mut laptop.doc, &direct).unwrap());
    tower.hear(&mut laptop);
    assert_eq!(tower.tab(BROWSER), remote);
    tower.change(|w| move_tab(w, BROWSER, LATER, LATER_GROUP));
    laptop.hear(&mut tower);
    assert_eq!(
        laptop.tab(BROWSER),
        &page,
        "the local name and live surface survive a move"
    );
    let before = laptop.doc.get_heads();
    laptop.change(|w| {
        let tab = w.strips[1].window_groups[0]
            .tabs
            .iter_mut()
            .find(|t| t.id == BROWSER)
            .unwrap();
        tab.set_window_title("https://example.org/next");
    });
    assert_eq!(
        laptop.doc.get_heads(),
        before,
        "navigation wrote no layout change"
    );
}

/// A viewer may receive an earlier version's layout, in which a window
/// already names a record. Reading or moving it must not reveal the page or
/// change that immutable binding.
#[test]
fn an_older_pages_binding_stays_hidden_and_is_not_rebound() {
    let (laptop, _) = with_a_browser_on_the_laptop();
    let mut old = crate::shared_resource::read_as_kept(&laptop.doc, None).unwrap();
    let tab = old.tree.workspaces[0].strips[0]
        .window_groups
        .iter_mut()
        .flat_map(|group| &mut group.tabs)
        .find(|tab| tab.id == BROWSER)
        .unwrap();
    tab.title = "https://example.org/before".into();
    old.records.push((BROWSER, "already bound".into()));
    old.items
        .push((BROWSER, "https://example.org/before".into()));
    let mut doc = AutoCommit::new();
    assert!(crate::desktop_doc::write_shared(
        &mut doc,
        &old.tree,
        &old.records,
        &old.items,
        &old.authors
    ));
    doc.commit();
    let mut visible = crate::shared_resource::read(&doc, None).unwrap();
    assert_eq!(visible.tree.tab(BROWSER).unwrap().title, "Browser");
    assert!(visible.records.is_empty() && visible.items.is_empty());
    move_tab(&mut visible.tree.workspaces[0], BROWSER, LATER, LATER_GROUP);
    assert!(crate::shared_resource::write(&mut doc, &visible).unwrap());
    doc.commit();
    let kept = crate::shared_resource::read_as_kept(&doc, None).unwrap();
    assert_eq!(kept.records, old.records);
    assert!(kept.items.is_empty());
    assert!(crate::ownership::rebound_windows(&old, &kept).is_empty());
}

tilo_test_env::scenario! {
    fn a_device_folds_in_and_takes_out_only_what_it_made;

    phase what_each_device_decides_alone_survives_a_fold;
    {
        let (mut laptop, mut pc) = two_devices();
        pc.workspace.strips[0].window_groups[0].width = WindowWidth::Wide;
        pc.workspace.strips[0].window_groups[0].maximized = true;
        laptop.change(|w| {
            w.strips[0].window_groups[0]
                .tabs
                .push(notes(minted(1, 103)));
        });
        pc.hear(&mut laptop);
        let group = &pc.workspace.strips[0].window_groups[0];
        assert_eq!(group.width, WindowWidth::Wide);
        assert!(group.maximized);
        assert_eq!(group.active_tab, NOTES);
        // And none of it reached the record.
        assert!(!pc.write());
        let mut fresh = Workspace::new(pc.workspace.id(), "Home");
        fold(&pc.doc, &mut fresh, "dd", &Kept::NOTHING);
        assert_eq!(fresh.strips[0].window_groups[0].width, WindowWidth::Normal);
        assert!(!fresh.strips[0].window_groups[0].maximized);
    }

    phase a_window_renamed_on_another_device_takes_the_name_everywhere;
    {
        let (mut laptop, mut pc) = two_devices();
        pc.change(|w| w.strips[0].window_groups[0].tabs[0].title = "Plans".into());
        laptop.hear(&mut pc);
        assert_eq!(laptop.tab(NOTES).title, "Plans");
        // The laptop keeps its live instance of the renamed window.
        assert_eq!(laptop.tab(NOTES).tile, notes(NOTES).tile);
    }

    phase a_device_adds_only_what_it_made_and_what_it_made_is_the_person_s;
    {
        let (mut laptop, mut pc) = two_devices();
        // The laptop closes a window while the pc is away; the pc, not yet
        // knowing, writes again: the window stays closed, and the pc's own
        // new window is added as the person's.
        laptop.change(|w| close(w, LATER_NOTES));
        let own = minted(2, 5);
        pc.change(|w| w.strips[0].window_groups[0].tabs.push(notes(own)));
        laptop.hear(&mut pc);
        pc.hear(&mut laptop);
        assert!(!pc.places().iter().any(|(_, _, tab)| *tab == LATER_NOTES));
        assert_eq!(laptop.places(), pc.places());
        let shared = crate::shared_resource::read(&pc.doc, None).unwrap();
        assert_eq!(shared.authors.get(&own).map(String::as_str), Some(PERSON));

        // A window some other device made that the record lacks is not added.
        let stranger = minted(9, 1);
        pc.change(|w| w.strips[0].window_groups[0].tabs.push(notes(stranger)));
        let shared = crate::shared_resource::read(&pc.doc, None).unwrap();
        assert!(
            !shared.tree.workspaces[0].strips[0].window_groups[0]
                .tabs
                .iter()
                .any(|tab| tab.id == stranger)
        );
    }

    phase withdrawing_takes_out_only_what_the_device_made;
    {
        let (mut laptop, mut pc) = two_devices();
        let own = minted(2, 5);
        pc.change(|w| {
            w.strips[0].window_groups[0].tabs.push(notes(own));
            w.strips.push(Strip::new(StripId(minted(2, 6)), "Work"));
            w.strips[2]
                .window_groups
                .push(group(minted(2, 7), vec![notes(minted(2, 8))]));
        });
        assert!(withdraw(&mut pc.doc, &|id| id / 1000 == 2).unwrap());
        pc.doc.commit();
        laptop.hear(&mut pc);
        assert_eq!(
            laptop.places(),
            vec![
                (MAIN, NOTES_GROUP, NOTES),
                (MAIN, EDITOR_GROUP, EDITOR),
                (LATER, LATER_GROUP, LATER_NOTES)
            ]
        );
        assert_eq!(laptop.workspace.strips.len(), 2);
    }

}

/// What the record holds of which record each window shows.
fn noted(doc: &AutoCommit) -> Vec<(u64, String)> {
    crate::shared_resource::read(doc, None)
        .expect("the record")
        .records
}

/// A notes window's record: the workspace's one notebook.
const NOTEBOOK: &str = "derived:default@tab:0000000000000000";

tilo_test_env::scenario! {
    fn a_windows_note_is_in_the_record_while_it_is_open;

    phase a_window_notes_the_record_it_shows_on_every_device;
    {
        let (mut laptop, mut pc) = two_devices();
        assert!(noted(&laptop.doc).is_empty(), "nothing noted yet");

        // The notes window on the laptop shows the workspace's notebook.
        laptop.notes.insert(NOTES, NOTEBOOK.into());
        assert!(laptop.write());
        assert_eq!(noted(&laptop.doc), vec![(NOTES, NOTEBOOK.to_owned())]);
        pc.hear(&mut laptop);
        assert_eq!(
            noted(&pc.doc),
            vec![(NOTES, NOTEBOOK.to_owned())],
            "the pc knows which record the laptop's window is on"
        );

        // Writing the same note again changes nothing.
        assert!(!laptop.write());
        assert_eq!(noted(&laptop.doc), vec![(NOTES, NOTEBOOK.to_owned())]);

        // The pc lays the window out elsewhere, noting nothing of its own:
        // what the laptop noted stays.
        pc.change(|w| move_tab(w, NOTES, LATER, LATER_GROUP));
        assert_eq!(noted(&pc.doc), vec![(NOTES, NOTEBOOK.to_owned())]);
        laptop.hear(&mut pc);
        assert_eq!(noted(&laptop.doc), vec![(NOTES, NOTEBOOK.to_owned())]);
    }

    phase a_window_that_closes_takes_its_note_out_of_the_record;
    {
        let (mut laptop, mut pc) = two_devices();
        laptop.notes.insert(NOTES, NOTEBOOK.into());
        laptop.write();
        pc.hear(&mut laptop);

        pc.change(|w| close(w, NOTES));
        assert!(noted(&pc.doc).is_empty(), "no window, no note");
        laptop.hear(&mut pc);
        assert!(noted(&laptop.doc).is_empty());
    }
}

/// What the record holds of where a window floats.
fn float_of(doc: &AutoCommit, group: u64) -> Option<FloatPlace> {
    crate::shared_resource::read(doc, None)
        .expect("the record")
        .tree
        .workspaces
        .iter()
        .find_map(|workspace| workspace.layout.float_of(group))
}

/// The device's workspace with `doc` folded in as `kept`.
fn folded(device: &Device, doc: &AutoCommit, kept: &Kept<'_>) -> Workspace {
    let mut workspace = device.workspace.clone();
    fold(doc, &mut workspace, device.key, kept);
    workspace
}

tilo_test_env::scenario! {
    fn a_float_is_the_records_on_every_device;

    phase a_float_is_the_record_s_so_every_device_sees_it_and_snapping_back_clears_it;
    {
        let (mut laptop, mut pc) = two_devices();
        let float = FloatPlace::new(FloatCorner::TopRight, 40, 24, 640, 480);

        // A window the laptop floats is written floating, and the pc hears it
        // wherever it shows that window.
        laptop.change(|w| {
            assert!(w.layout.set_float(NOTES_GROUP, Some(float)));
        });
        assert_eq!(float_of(&laptop.doc, NOTES_GROUP), Some(float));
        pc.hear(&mut laptop);
        assert_eq!(float_of(&pc.doc, NOTES_GROUP), Some(float));
        assert_eq!(
            pc.workspace.layout.float_of(NOTES_GROUP),
            Some(float)
        );

        // Snapped back at the pc: the write says so, and the laptop puts it
        // back in its strip, as a float the record says nothing about is the
        // record's to drop.
        pc.change(|w| {
            assert!(w.layout.set_float(NOTES_GROUP, None));
        });
        assert_eq!(float_of(&pc.doc, NOTES_GROUP), None);
        laptop.hear(&mut pc);
        assert_eq!(laptop.workspace.layout.float_of(NOTES_GROUP), None);
        assert_eq!(float_of(&laptop.doc, NOTES_GROUP), None);
    }

    phase the_fold_a_write_makes_lays_down_the_floats_of_the_device_writing;
    {
        let (mut laptop, mut pc) = two_devices();
        let float = FloatPlace::new(FloatCorner::BottomLeft, 8, 16, 320, 200);
        laptop.change(|w| {
            w.layout.set_float(NOTES_GROUP, Some(float));
        });
        pc.hear(&mut laptop);

        // The laptop floats a window it had in its strip: the fold its write
        // makes lays the float down, so the write records it, and the pc hears.
        laptop.workspace.layout.set_float(NOTES_GROUP, None);
        let floated = FloatPlace::new(FloatCorner::TopLeft, 12, 6, 500, 400);
        laptop.change(|w| {
            w.layout.set_float(EDITOR_GROUP, Some(floated));
        });
        let writing = folded(
            &laptop,
            &laptop.doc,
            &Kept {
                mine: &|_| true,
                private: &|_| true,
                closed: &|_| false,
                writing: true,
            },
        );
        assert_eq!(writing.layout.float_of(EDITOR_GROUP), Some(floated));
        assert_eq!(float_of(&laptop.doc, EDITOR_GROUP), Some(floated));
        pc.hear(&mut laptop);
        assert_eq!(
            pc.workspace.layout.float_of(EDITOR_GROUP),
            Some(floated)
        );

        // A viewer folds what the record says: a float it can not account for is
        // the record's to drop.
        pc.workspace.layout.set_float(EDITOR_GROUP, None);
        let reading = folded(&pc, &laptop.doc, &Kept::NOTHING);
        assert_eq!(reading.layout.float_of(EDITOR_GROUP), Some(floated));
        laptop.doc.rollback();
        laptop.change(|w| {
            w.layout.set_float(EDITOR_GROUP, None);
        });
        let reading = folded(&pc, &laptop.doc, &Kept::NOTHING);
        assert_eq!(reading.layout.float_of(EDITOR_GROUP), None);
    }

    phase a_window_the_record_does_not_hold_yet_floats_where_the_device_showing_it_put_it;
    {
        let (mut laptop, _) = two_devices();
        let opened = minted(1, 103);
        let opened_group = minted(1, 13);
        let float = FloatPlace::new(FloatCorner::BottomLeft, 8, 16, 320, 200);
        laptop
            .workspace
            .strips
            .get_mut(0)
            .expect("the main strip")
            .window_groups
            .push(group(opened_group, vec![notes(opened)]));
        assert!(
            laptop
                .workspace
                .layout
                .set_float(opened_group, Some(float))
        );

        // A device that keeps the window apart from the record — one it had open
        // before it joined — keeps the float that came with it.
        let mine = Kept {
            mine: &|_| false,
            private: &|id| id == opened,
            closed: &|_| false,
            writing: false,
        };
        let shown = folded(&laptop, &laptop.doc.clone(), &mine);
        let kept = shown
            .strips
            .iter()
            .flat_map(|strip| &strip.window_groups)
            .find(|group| group.id == opened_group)
            .expect("the window the laptop opened stays");
        assert!(kept.tabs.iter().any(|tab| tab.id == opened));
        assert_eq!(shown.layout.float_of(opened_group), Some(float));
    }
}
