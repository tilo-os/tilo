//! The parts the apps this desktop runs put in their windows' bars.
//! Every app here runs in the host's process, each on the window its tile is shown in
//! ([`ui::hosted_window::HostedWindow`], given as the tile is built): the desktop shows what each
//! declared in its tab's bar and hands it what the person did there.
//! An app in a process of its own reaches the same bar over its `shell-ui` connection: the session
//! passes on what it asked ([`DesktopHandle::declare_bar`] and its siblings), and takes back what
//! the person did there for the app's connection ([`DesktopHandle::take_bar_events`]).

use super::{DesktopHandle, TabId};
use ui::window_targets::{TargetAction, WindowControl, WindowTarget};
use ui::window_toolbar::{SearchOpening, ToolbarEvent, WindowOffer, WindowToolbar};

/// One client's drawn controls relative to the desktop, with their roles and supported actions.
pub struct ClientControls {
    pub connection: u64,
    /// False while the app has announced a different tree that it has yet to draw.
    pub current: bool,
    pub controls: Vec<(String, Vec<TargetAction>, WindowControl)>,
}

/// What the apps in processes of their own asked of their windows' bars since the last update pass,
/// and what the person did there for them.
/// An app reaches its window's bar over its `shell-ui` connection: the
/// session passes on what it declared and what it offers, its asks to edit the location or open the
/// search, and takes back what the person did there, to write on the same connection.
#[derive(Default)]
pub struct Bars {
    /// Parts declared for a tab, by the connection that declared them.
    pub declared: Vec<(u64, u64, Option<WindowToolbar>)>,
    /// What a tab's window offers the bar's search and History control.
    pub offered: Vec<(u64, u64, WindowOffer)>,
    /// Tabs whose app asked for its location to be edited.
    pub edits: Vec<u64>,
    /// Tabs a person asked to name in their window's bar.
    pub renames: Vec<u64>,
    /// A field in a window's bar takes what is typed (a tab being named, a location edited): the
    /// shell holds the keyboard until it closes, so the keys do not reach the app under it.
    pub typing: bool,
    /// Tabs whose app asked for its search, and how it opens.
    pub searches: Vec<(u64, SearchOpening)>,
    /// Connections that closed: what they declared goes with them.
    pub gone: Vec<u64>,
    /// What the person did in the bars, by the tab whose window it was for and its connection,
    /// waiting for the session to write it to the app.
    pub events: Vec<(u64, u64, ToolbarEvent)>,
    /// The name each app gives what its window shows (its bar's location: a note's title, a
    /// folder's path), by tab, as the bar last read it. A window's name is what it shows, so it
    /// stands in front of the window's own title everywhere the tab is named.
    pub names: std::collections::BTreeMap<u64, String>,
    /// The controls the frame each window last drew shows, by tab, with the connection that
    /// declared them: what a listing names, the frame on the screen.
    pub targets: std::collections::BTreeMap<u64, (u64, Vec<WindowTarget>)>,
    /// The controls each window's app says its tree holds now, drawn or not, by tab, with the
    /// connection that declared them: a press by name reaches a control the frame has not drawn
    /// yet, which the app holds until it draws it. A listing never reads these.
    pub press_names: std::collections::BTreeMap<u64, (u64, Vec<WindowTarget>)>,
    /// Whether a window whose app speaks on a connection shows an open dialog, by connection:
    /// what stands in front of the shell's chrome while it is, for a press by name — a help
    /// sheet's Close before the window's own. A window's tree comes by connection, and the
    /// controls it declared name its tab.
    pub modal: std::collections::BTreeMap<u64, bool>,
    /// The controls the person pressed in the windows' content, by connection, waiting for the
    /// session to write them to the app.
    pub presses: Vec<TargetPress>,
    /// The last press written to each window's connection, and the last one its window read:
    /// the shell holds a window's keys while the two differ, so a key typed the moment after a
    /// press reaches what the press opens.
    pub presses_written: std::collections::BTreeMap<u64, u32>,
    pub presses_read: std::collections::BTreeMap<u64, u32>,
    /// The parts each window's app declared for its bar, by tab, with the connection that declared
    /// them: what names the window ([`Self::names`]) and what the shell's bar reads.
    pub toolbars: std::collections::BTreeMap<u64, (u64, WindowToolbar)>,
    /// The field each window's bar holds open, by tab: the person typing a name, a location, or a
    /// search the app asked for.
    pub open: std::collections::BTreeMap<u64, BarField>,
    /// What each window offers the bar's search and History control, by tab, with the connection
    /// that said it.
    pub offers: std::collections::BTreeMap<u64, (u64, WindowOffer)>,
}

/// A control of a window's content the person pressed, as the session writes it to the app: the
/// connection that declared it, its name and role, and what it does when the person named it by
/// that instead of its name — the one a test or assistive technology looks up without reading the
/// person's language.
///
/// A press is queued here by the session's own keys and menus, which are the person's input at this
/// seat, and by the development control socket, which is not: [`Self::by`] says which, and only the
/// person's is recorded as their press in its window. An agent never presses here: it acts through
/// the device's daemon, as itself.
#[derive(Clone, Debug, PartialEq)]
pub struct TargetPress {
    pub connection: u64,
    /// The tab whose window shows the control: where the input before the press went, so the
    /// press comes after it.
    pub tab: u64,
    pub name: String,
    pub role: String,
    pub identity: Option<String>,
    pub action: TargetAction,
    /// Who pressed: the person's press makes calls that run as them; a caller's makes the app's
    /// own calls, which ask.
    pub by: crate::surfaces::PressBy,
}

/// The field a window's bar holds open: the person naming the tab, editing the app's location, or
/// searching what the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarField {
    /// The app's own name for what the window shows, editable as its Ctrl+L asks.
    Location,
    /// The tab's name, opened by its menu's Rename or a double click on its tab.
    Rename,
    /// The window's search, as the app's Ctrl+F or Ctrl+H asks it to open.
    Search(SearchOpening),
}

impl Bars {
    /// Take `names` as what the windows' apps call what they show; whether that changed anything.
    /// The bar reads them from the parts the apps declared, so an unchanged pass costs one
    /// comparison.
    pub fn take_names(&mut self, names: std::collections::BTreeMap<u64, String>) -> bool {
        if self.names == names {
            return false;
        }
        self.names = names;
        true
    }
}

/// Name each window by what it shows: its bar's location label, a note's title or a folder's path.
/// A label that names a part of the app ([`ui::window_toolbar::ToolbarLocation::section`]) leaves
/// the window named by its app. A window's name is what it shows, so it is written into the tab:
/// the bar, the overview and search all read the tab's name, and the window's own title only
/// stands where its app names nothing. Whether that changed anything.
fn name_windows(shared: &mut super::Shared) -> bool {
    let mut names = std::collections::BTreeMap::new();
    // The windows whose bar names a part of their app ("Issues", "Presets"): where the window is,
    // not what it shows, so the window goes by its app's name.
    let mut sections = std::collections::BTreeSet::new();
    for (tab, (_, toolbar)) in &shared.bars.toolbars {
        let Some(location) = toolbar.location.as_ref() else {
            continue;
        };
        let label = location.label.trim();
        if location.section {
            sections.insert(*tab);
        } else if !label.is_empty() {
            names.insert(*tab, label.to_owned());
        }
    }
    let named_before = shared.bars.names.clone();
    // What the bars name is read when a window is titled, never drawn again for: a name the bars
    // changed, once a key while a note's first line is typed, wakes nothing.
    let changed = shared.bars.take_names(names.clone());
    if changed {
        shared.note_change();
    }
    let mut titled = false;
    for tab in shared
        .tree
        .workspaces
        .iter_mut()
        .flat_map(|workspace| workspace.strips.iter_mut())
        .flat_map(|strip| strip.window_groups.iter_mut())
        .flat_map(|group| group.tabs.iter_mut())
    {
        // A tab that shows one thing of the app is the person's place of that thing: it names
        // itself by what it shows, and no window's name is written into it.
        if tilo_desktop_model::apps::shows_a_view(tab) {
            continue;
        }
        if let Some(name) = names.get(&tab.id) {
            titled |= tab.set_window_title(name);
        } else if sections.contains(&tab.id)
            && let Some(app) = super::app_name_of(tab)
        {
            titled |= tab.set_window_title(&app);
        } else if named_before
            .get(&tab.id)
            .is_some_and(|name| tab.title == *name)
            && let Some(app) = super::app_name_of(tab)
        {
            // The app names nothing any more (the note it showed is closed), so the window goes
            // back to its app's name rather than keeping a place it has left.
            titled |= tab.set_window_title(&app);
        }
    }
    if titled {
        // A window's name is what a peer reads of the shell, so a name that changed is a change of
        // it: the page publishes the new name.
        shared.note_change();
    }
    changed | titled
}

impl DesktopHandle {
    /// Take up what the apps in processes of their own asked of their windows' bars since the last
    /// pass: their parts, what their windows offer, and the connections that closed; then name
    /// each window by what it shows. What a window describes of its content stands as it is
    /// declared, for the press path that reads it. Asks for the bar's own controls (a location
    /// edited, a search or a name field opened) go to whatever draws the bar, and none is held for
    /// a bar nobody draws. Whether the desktop changed.
    pub fn follow_bars(&self) -> bool {
        let mut shared = self.shared.borrow_mut();
        let tabs: std::collections::BTreeSet<u64> = shared.tree.tabs().map(|tab| tab.id).collect();
        let bars = &mut shared.bars;
        let declared = std::mem::take(&mut bars.declared);
        let offered = std::mem::take(&mut bars.offered);
        let gone = std::mem::take(&mut bars.gone);
        // The bar's own controls the apps asked for open as fields the shell draws, and stay open
        // until the person closes them.
        let edits = std::mem::take(&mut bars.edits);
        let searches = std::mem::take(&mut bars.searches);
        let renames = std::mem::take(&mut bars.renames);
        let before = bars.open.clone();
        bars.open.retain(|tab, _| tabs.contains(tab));
        for tab in edits {
            bars.open.insert(tab, BarField::Location);
        }
        for tab in renames {
            bars.open.insert(tab, BarField::Rename);
        }
        for (tab, opening) in searches {
            bars.open.insert(tab, BarField::Search(opening));
        }
        let mut changed = before != bars.open;
        let typing = !bars.open.is_empty();
        if bars.typing != typing {
            bars.typing = typing;
            changed = true;
        }
        for &connection in &gone {
            // What its app declared and described of a window goes with it.
            let before = (
                bars.targets.len(),
                bars.press_names.len(),
                bars.toolbars.len(),
                bars.offers.len(),
            );
            bars.targets.retain(|_, (owner, _)| *owner != connection);
            bars.press_names
                .retain(|_, (owner, _)| *owner != connection);
            bars.toolbars.retain(|_, (owner, _)| *owner != connection);
            bars.offers.retain(|_, (owner, _)| *owner != connection);
            bars.modal.remove(&connection);
            bars.presses_written.remove(&connection);
            bars.presses_read.remove(&connection);
            changed |= before
                != (
                    bars.targets.len(),
                    bars.press_names.len(),
                    bars.toolbars.len(),
                    bars.offers.len(),
                );
        }
        // A final frame and the close of its connection can arrive in the same pass.
        // Neither the address bar nor its offer may outlive the window that sent them.
        for (tab, connection, toolbar) in declared {
            if gone.contains(&connection) || !tabs.contains(&tab) {
                continue;
            }
            changed |= match toolbar {
                Some(toolbar) => {
                    let held = (connection, toolbar);
                    let new = bars.toolbars.get(&tab) != Some(&held);
                    bars.toolbars.insert(tab, held);
                    new
                }
                None => bars.toolbars.remove(&tab).is_some(),
            };
        }
        for (tab, connection, offer) in offered {
            if gone.contains(&connection) || !tabs.contains(&tab) {
                continue;
            }
            bars.offers.insert(tab, (connection, offer));
        }
        changed | name_windows(&mut shared)
    }

    /// The name `tab`'s app gives what its window shows (its bar's location:
    /// a note's title, a folder's path), as the bar last read it. A window's
    /// name is what it shows, so this stands in front of the window's own
    /// title ([`tilo_desktop_policy::DesktopPolicy::retitle`],
    /// [`DesktopHandle::declare_bar`]).
    #[must_use]
    pub fn window_name(&self, tab: u64) -> Option<String> {
        self.shared.borrow().bars.names.get(&tab).cloned()
    }

    /// `connection` 's app declared `toolbar` for `tab` , or none. Shown from the next pass on. The
    /// app is the one the session vouched for, so it only ever reaches a tab that shows it.
    pub fn declare_bar(&self, tab: u64, connection: u64, toolbar: Option<WindowToolbar>) {
        self.queue_bar_ask(|bars| bars.declared.push((tab, connection, toolbar)));
    }

    /// `connection` 's app said what `tab` 's window offers the bar's search and History control.
    pub fn offer_bar(&self, tab: u64, connection: u64, offer: WindowOffer) {
        self.queue_bar_ask(|bars| bars.offered.push((tab, connection, offer)));
    }

    /// `tab` 's app asked for its location in the bar to be edited, as its own Ctrl+L does.
    pub fn edit_bar_location(&self, tab: u64) {
        self.queue_bar_ask(|bars| bars.edits.push(tab));
    }

    /// Open `tab`'s name field in its window's bar, as its menu's Rename and a double click on the
    /// tab do: the field holds the keyboard, Enter names the tab and Escape leaves it as it was.
    pub fn rename_in_bar(&self, tab: u64) {
        self.queue_bar_ask(|bars| bars.renames.push(tab));
    }

    /// Whether a field in a window's bar takes what is typed now.
    pub fn bar_takes_typing(&self) -> bool {
        self.shared.borrow().bars.typing
    }
    /// The member who opened each window of the shared desktop, by tab, as its record says:
    /// whose hands opened it. Information the shell shows; workspace permissions decide who may
    /// close or move it. Whether that changed anything.
    pub fn set_authors(&self, authors: std::collections::BTreeMap<u64, String>) -> bool {
        let mut shared = self.shared.borrow_mut();
        if shared.authors == authors {
            return false;
        }
        shared.authors = authors;
        shared.changed();
        true
    }

    /// The member who opened the window `tab`, by their member id; `None` for a window nobody's
    /// record names.
    #[must_use]
    pub fn author_of(&self, tab: TabId) -> Option<String> {
        self.shared.borrow().authors.get(&tab).cloned()
    }

    /// The agent run that opened the window `tab`, when an agent opened it on its person's behalf.
    #[must_use]
    pub fn opened_by(&self, tab: TabId) -> Option<tilo_desktop_model::ownership::OpenedBy> {
        self.shared.borrow().opened_by.get(&tab).cloned()
    }

    /// The parts the window `tab`'s app declared for its bar, as the shell's views draw them:
    /// its leading controls, actions, views, notice and reactions.
    #[must_use]
    pub fn bar_toolbar(&self, tab: TabId) -> Option<WindowToolbar> {
        self.shared
            .borrow()
            .bars
            .toolbars
            .get(&tab)
            .map(|(_, toolbar)| toolbar.clone())
    }

    /// The field the window `tab`'s bar holds open, as the shell's views draw it.
    #[must_use]
    pub fn bar_field(&self, tab: TabId) -> Option<BarField> {
        self.shared.borrow().bars.open.get(&tab).copied()
    }

    /// What the window `tab` offers the bar's search and History control, as its app last said:
    /// what the search acts on, what it found, the find's abilities and options.
    #[must_use]
    pub fn bar_offer(&self, tab: TabId) -> Option<WindowOffer> {
        self.shared
            .borrow()
            .bars
            .offers
            .get(&tab)
            .map(|(_, offer)| offer.clone())
    }

    /// Close the field the window `tab`'s bar held open, as Escape or its Done does.
    pub fn close_bar_field(&self, tab: TabId) {
        self.queue_bar_ask(|bars| {
            bars.open.remove(&tab);
            bars.typing = !bars.open.is_empty();
        });
    }

    /// Open the field that names the window `tab`: what its menu's Rename and a double click on
    /// its tab ask for.
    pub fn rename_in_bar_now(&self, tab: TabId) {
        self.queue_bar_ask(|bars| {
            bars.open.insert(tab, BarField::Rename);
            bars.typing = true;
        });
    }

    /// What the person did in the field the window `tab`'s bar holds open, for the app that asked
    /// for it: written to its connection by the next pass. A field nothing else asked for (the
    /// tab's own name) is the session's to act on, and sends nothing. A window that declared no
    /// bar of its own but offers the bar its search or History hears it on the connection that
    /// made the offer.
    pub fn bar_event(&self, tab: TabId, event: ToolbarEvent) {
        let connection = {
            let shared = self.shared.borrow();
            let bars = &shared.bars;
            bars.toolbars
                .get(&tab)
                .map(|(connection, _)| *connection)
                .or_else(|| bars.offers.get(&tab).map(|(connection, _)| *connection))
        };
        let Some(connection) = connection else {
            return;
        };
        self.queue_bar_ask(|bars| bars.events.push((tab, connection, event)));
    }

    /// `tab` 's app asked for its window's search in the bar to open, as its own Ctrl+F (or Ctrl+H,
    /// for `opening` ) does.
    pub fn open_bar_search(&self, tab: u64, opening: SearchOpening) {
        self.queue_bar_ask(|bars| bars.searches.push((tab, opening)));
    }

    /// Queue shell work an app handed over, and ask the shell for its next pass: what an app asks
    /// reaches its window's bar in the pass that follows, not whenever the shell next draws
    /// something of its own.
    fn queue_bar_ask(&self, ask: impl FnOnce(&mut Bars)) {
        let mut shared = self.shared.borrow_mut();
        ask(&mut shared.bars);
        shared.changed();
    }

    /// `connection` 's app said the controls the frame it last drew of `tab` shows
    /// ([`ui::window_targets`]): what a listing names, the frame on the screen.
    pub fn declare_targets(&self, tab: u64, connection: u64, targets: Vec<WindowTarget>) {
        self.queue_bar_ask(|bars| {
            if bars
                .targets
                .get(&tab)
                .is_some_and(|(owner, held)| *owner == connection && *held == targets)
            {
                return;
            }
            bars.targets.insert(tab, (connection, targets));
        });
    }

    /// `connection` 's app said the controls its tree holds now, drawn or not: the names a press
    /// by name reaches before the frame that draws the control, which the app holds until then.
    /// A listing never reads them.
    pub fn declare_press_names(&self, tab: u64, connection: u64, targets: Vec<WindowTarget>) {
        self.queue_bar_ask(|bars| {
            if bars
                .press_names
                .get(&tab)
                .is_some_and(|(owner, held)| *owner == connection && *held == targets)
            {
                return;
            }
            bars.press_names.insert(tab, (connection, targets));
        });
    }

    /// The press `press` was written to the window speaking on `connection`: the shell holds
    /// that window's keys until the window says it read it ([`Self::press_read`]).
    pub fn press_written(&self, connection: u64, press: u32) {
        let mut shared = self.shared.borrow_mut();
        shared.bars.presses_written.insert(connection, press);
    }

    /// The window speaking on `connection` read the press `press`: the keys the shell held for
    /// it go now, to what that press opens.
    pub fn press_read(&self, connection: u64, press: u32) {
        let mut shared = self.shared.borrow_mut();
        shared.bars.presses_read.insert(connection, press);
        shared.changed();
    }

    /// The keys typed after a press a window has not read wait for it, in order, so what the
    /// press opens is where they go. A window ends: its holds go with it
    /// ([`Self::bar_connection_closed`]).
    #[must_use]
    pub fn keys_await_press(&self) -> bool {
        self.awaited_press().is_some()
    }

    /// The connection whose app has a press to read that the keys wait for
    /// ([`Self::keys_await_press`]).
    #[must_use]
    pub fn awaited_press(&self) -> Option<u64> {
        let front = self.window_in_front()?;
        let shared = self.shared.borrow();
        let (connection, _) = speaking(&shared.bars, front)?;
        (shared.bars.presses_written.get(&connection) != shared.bars.presses_read.get(&connection))
            .then_some(connection)
    }

    /// The window in front whose app describes its own content (`bars.targets`), if any: a press
    /// by name goes to its app before the shell's chrome, which may go by the same words.
    #[must_use]
    pub fn front_window_speaking(&self) -> Option<u64> {
        let front = self.window_in_front()?;
        let shared = self.shared.borrow();
        (shared.bars.press_names.contains_key(&front) || shared.bars.targets.contains_key(&front))
            .then_some(front)
    }

    /// Press the control `name` of `tab`'s window as its app answers presses: the app holds the
    /// press until the frame that draws the control, as it holds any control it has not drawn
    /// yet, so the words are the window's even before its app has said it shows them. The press
    /// names no role: the window's own tree is what finds the control.
    ///
    /// # Errors
    /// No window `tab` whose app describes its content speaks here.
    pub fn press_window_by_holding(
        &self,
        tab: u64,
        name: &str,
        action: TargetAction,
        by: crate::surfaces::PressBy,
    ) -> Result<(), String> {
        let mut shared = self.shared.borrow_mut();
        let Some((connection, _)) = speaking(&shared.bars, tab) else {
            return Err(format!("no app describes the window {tab}"));
        };
        let press = TargetPress {
            connection,
            tab,
            name: name.to_owned(),
            role: String::new(),
            identity: None,
            action,
            by,
        };
        shared.bars.presses.push(press);
        shared.changed();
        Ok(())
    }

    /// The window whose app speaks on `connection` shows an open dialog (`open`) or shut it:
    /// what it holds answers a press by name before a control of the chrome behind it that goes
    /// by the same words.
    pub fn set_connection_modal(&self, connection: u64, open: bool) {
        self.queue_bar_ask(|bars| {
            bars.modal.insert(connection, open);
        });
    }

    /// The window with an open dialog that offers `name`, if any: where a press by those words
    /// goes before the shell's chrome, which may go by them too.
    #[must_use]
    pub fn modal_window_offering(&self, name: &str) -> Option<u64> {
        let shared = self.shared.borrow();
        shared.tree.tabs().map(|tab| tab.id).find(|tab| {
            speaking(&shared.bars, *tab).is_some_and(|(owner, targets)| {
                shared.bars.modal.get(&owner).copied().unwrap_or(false)
                    && targets
                        .iter()
                        .any(|target| target.name == name && !target.actions.is_empty())
            })
        })
    }

    /// The controls the windows the shell shows offer by name and by what they do now, each with
    /// where it stands on the shell: where a test, a tool or an agent finds them. A window's
    /// controls are offered only while it is drawn, and its app's coordinates are offset by the
    /// place its surface has drawn, so where a control is and where the person sees it agree.
    ///
    /// Each control keeps the area its app gave it: the part a scroll shows, and none at all for
    /// one the scrolls hold wholly past their edge, so a caller finds it by its words and a
    /// press aimed at one lands where the person sees it — never past the window's edge, where
    /// nothing of it is drawn. A control that stands nowhere is the app's to leave out, which it
    /// does in what it offers.
    #[must_use]
    pub fn window_controls(&self) -> Vec<ui::window_targets::WindowControl> {
        let mut shown = Vec::new();
        self.visit_window_controls(None, |_, control| shown.push(control));
        shown
    }

    /// The controls published by the client drawing this tab, with their roles and owner.
    /// Only a settled client surface can be used to aim a physical press. A dialog or a
    /// different connection taking over the tab invalidates the previous content.
    pub fn client_controls(
        &self,
        tab: TabId,
        origin: (f64, f64),
    ) -> Result<ClientControls, &'static str> {
        let shared = self.shared.borrow();
        let (owner, drawn) = shared
            .bars
            .targets
            .get(&tab)
            .ok_or("no_drawn_client_controls")?;
        if shared.bars.modal.get(owner) == Some(&true) {
            return Err("client_modal");
        }
        let (connection, named) = speaking(&shared.bars, tab).ok_or("no_drawn_client_controls")?;
        if connection != *owner {
            return Err("client_owner_changed");
        }
        if drawn.is_empty() {
            return Err("no_drawn_client_controls");
        }
        let mut controls = Vec::new();
        self.visit_window_controls(Some((tab, origin)), |target, control| {
            controls.push((target.role.clone(), target.actions.clone(), control));
        });
        if controls.is_empty() {
            return Err("client_not_at_origin");
        }
        Ok(ClientControls {
            connection,
            current: named == drawn,
            controls,
        })
    }

    fn visit_window_controls(
        &self,
        only: Option<(TabId, (f64, f64))>,
        mut visit: impl FnMut(&WindowTarget, WindowControl),
    ) {
        let shared = self.shared.borrow();
        for (tab, content) in shared.shown_tabs.content() {
            let Some((_, targets)) = shared.bars.targets.get(&tab) else {
                continue;
            };
            let drawn = shared
                .drawn_contents
                .as_ref()
                .and_then(|drawn| drawn.get(&tab).copied());
            // The app's controls are in its own surface's coordinates: offset them by the place
            // that surface is drawn at, which is the well's once the client has committed the
            // room the shell gave it.
            let (x0, y0) = drawn.map_or((content.x0, content.y0), |drawn| (drawn.x0, drawn.y0));
            if only.is_some_and(|expected| drawn.is_none() || expected != (tab, (x0, y0))) {
                continue;
            }
            for target in targets {
                visit(
                    target,
                    WindowControl {
                        name: target.name.clone(),
                        identity: target.identity.clone(),
                        rect: (
                            x0 + target.rect[0],
                            y0 + target.rect[1],
                            target.rect[2] - target.rect[0],
                            target.rect[3] - target.rect[1],
                        ),
                        shown: target
                            .shown
                            .map(|[sx0, sy0, sx1, sy1]| (x0 + sx0, y0 + sy0, sx1 - sx0, sy1 - sy0)),
                        level: target.level,
                        selected: target.selected,
                        pressable: target.pressable(),
                    },
                );
            }
        }
    }

    /// Press the control `name` of `tab`'s window: the one *that* window shows, whichever other
    /// window goes by the same name. What a person pointing at the window in front presses.
    ///
    /// # Errors
    /// `tab`'s window is not drawn, shows no control by that name, or it answers nothing of
    /// `action`.
    pub fn press_window_control_in(
        &self,
        tab: TabId,
        name: &str,
        action: TargetAction,
        by: crate::surfaces::PressBy,
    ) -> Result<(), String> {
        let mut shared = self.shared.borrow_mut();
        let Some((connection, targets)) = speaking(&shared.bars, tab) else {
            return Err(format!("no window {tab} shows a control named {name}"));
        };
        let Some(target) = targets
            .iter()
            .find(|target| target.name == name && target.actions.contains(&action))
        else {
            return Err(format!("window {tab} shows no control named {name}"));
        };
        let press = TargetPress {
            connection,
            tab,
            name: target.name.clone(),
            role: target.role.clone(),
            identity: None,
            action,
            by,
        };
        shared.bars.presses.push(press);
        shared.changed();
        Ok(())
    }

    /// The window a press by name reaches first: the active window of the strip the person works
    /// on, whose content is what stands in front of them. `None` while the shell shows none.
    #[must_use]
    pub fn window_in_front(&self) -> Option<TabId> {
        let shared = self.shared.borrow();
        let tree = &shared.tree;
        let strip_id = tree.active_strip_id()?;
        let group_id = tree.active_group_for(strip_id)?;
        let workspace = tree.active_workspace()?;
        let strip = workspace.strips.iter().find(|strip| strip.id == strip_id)?;
        let group = strip
            .window_groups
            .iter()
            .find(|group| group.id == group_id)?;
        Some(group.active_tab)
    }

    /// Whether the app of `tab` described a control named `name` for its window's content.
    #[must_use]
    pub fn window_offers(&self, tab: TabId, name: &str) -> bool {
        let shared = self.shared.borrow();
        speaking(&shared.bars, tab).is_some_and(|(_, targets)| {
            // Words the window only says are not a control a press reaches.
            targets
                .iter()
                .any(|target| target.name == name && !target.actions.is_empty())
        })
    }

    /// Press the control `name` of a window the shell shows, as an assistive
    /// technology does: the app acts on it through its own accessibility
    /// path and answers on the connection that declared it. The first window
    /// of the strip that shows the name answers, and the press names its role
    /// too, so the app finds the control it described and not another that
    /// goes by the same name.
    ///
    /// # Errors
    /// No window the shell draws shows a control by that name, or it answers
    /// nothing of `action`.
    pub fn press_window_control(
        &self,
        name: &str,
        action: TargetAction,
        by: crate::surfaces::PressBy,
    ) -> Result<(), String> {
        let mut shared = self.shared.borrow_mut();
        for (tab, _) in shared.shown_tabs.content() {
            let Some((connection, targets)) = speaking(&shared.bars, tab) else {
                continue;
            };
            let Some(target) = targets
                .iter()
                .find(|target| target.name == name && target.actions.contains(&action))
            else {
                continue;
            };
            let press = TargetPress {
                connection,
                tab,
                name: target.name.clone(),
                role: target.role.clone(),
                identity: None,
                action,
                by,
            };
            shared.bars.presses.push(press);
            shared.changed();
            return Ok(());
        }
        Err(format!("no window shows a control named {name}"))
    }

    /// Press the control that does `identity` in a window the shell shows, as an assistive
    /// technology does: the app acts on it through its own accessibility path and answers on the
    /// connection that declared it. What the control does is where the window composes it and
    /// what the person's language calls it, so this finds the control a name cannot.
    ///
    /// # Errors
    /// No window the shell draws shows a control doing that, or it answers nothing of `action`.
    pub fn press_window_control_doing(
        &self,
        identity: &str,
        action: TargetAction,
        by: crate::surfaces::PressBy,
    ) -> Result<(), String> {
        let mut shared = self.shared.borrow_mut();
        for (tab, _) in shared.shown_tabs.content() {
            let Some((connection, targets)) = speaking(&shared.bars, tab) else {
                continue;
            };
            let Some(target) = targets.iter().find(|target| {
                target.identity.as_deref() == Some(identity) && target.actions.contains(&action)
            }) else {
                continue;
            };
            let press = TargetPress {
                connection,
                tab,
                name: target.name.clone(),
                role: target.role.clone(),
                identity: target.identity.clone(),
                action,
                by,
            };
            shared.bars.presses.push(press);
            shared.changed();
            return Ok(());
        }
        Err(format!("no window shows a control doing {identity}"))
    }

    /// What the person, a tool or an agent pressed in the windows' content since the last call, by
    /// connection: what the session writes to each app.
    pub fn take_target_presses(&self) -> Vec<TargetPress> {
        std::mem::take(&mut self.shared.borrow_mut().bars.presses)
    }

    /// `connection` closed: the parts and offers its app declared go with it.
    pub fn bar_connection_closed(&self, connection: u64) {
        self.queue_bar_ask(|bars| bars.gone.push(connection));
    }

    /// What the person did in the bars for the apps in processes of their own since the last call,
    /// by the tab whose window it was for and its connection.
    pub fn take_bar_events(&self) -> Vec<(u64, u64, ToolbarEvent)> {
        std::mem::take(&mut self.shared.borrow_mut().bars.events)
    }
}

impl DesktopHandle {
    /// Name the agent run that opened each window an agent opened for its person, by tab, as the
    /// workspace's shared layout says: the window's bar names the agent, and opens the run in History.
    /// Whether that changed anything.
    pub fn set_opened_by(
        &self,
        opened_by: std::collections::BTreeMap<u64, tilo_desktop_model::ownership::OpenedBy>,
    ) -> bool {
        let mut shared = self.shared.borrow_mut();
        if shared.opened_by == opened_by {
            return false;
        }
        shared.opened_by = opened_by;
        shared.changed();
        true
    }

    /// Name the person each agent that opened a window opened it for, by tab, as its server knows
    /// them: pointing at the agent's mark in the window's bar says whom it works for. Whether that
    /// changed anything.
    pub fn set_opened_for(&self, opened_for: std::collections::BTreeMap<u64, String>) -> bool {
        let mut shared = self.shared.borrow_mut();
        if shared.opened_for == opened_for {
            return false;
        }
        shared.opened_for = opened_for;
        shared.changed();
        true
    }
}

/// The controls a tab's app says its window holds now for a press by name, drawn or not: the
/// tree it last named ([`Bars::press_names`]), or the frame it last drew ([`Bars::targets`]) where
/// the app told no names.
fn speaking(bars: &Bars, tab: u64) -> Option<(u64, &Vec<WindowTarget>)> {
    bars.press_names
        .get(&tab)
        .or_else(|| bars.targets.get(&tab))
        .map(|(owner, held)| (*owner, held))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::seed_tree;
    use crate::desktop::state::DesktopHandle;
    use tilo_desktop_model::{IdMinter, Tab, TileContent};
    use ui::window_toolbar::ToolbarAction;

    /// A shell of one window running an app of its own: tab 7, the window the tests address.
    fn shell() -> DesktopHandle {
        let mut minter = IdMinter::new(7);
        let tab = Tab {
            id: 7,
            title: "App0".into(),
            tile: TileContent::LocalApp {
                app_id: "so.tilo.app0".into(),
                label: "App0".into(),
                note: String::new(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        };
        let tree = seed_tree(
            &mut minter,
            tilo_desktop_model::WorkspaceId::new(),
            "Office",
            vec![tab],
        );
        DesktopHandle::new(tree, 7)
    }

    #[test]
    fn closing_a_window_discards_its_last_address_and_offer_in_the_same_pass() {
        let handle = shell();
        handle.declare_bar(7, 41, Some(WindowToolbar::default()));
        handle.offer_bar(
            7,
            41,
            WindowOffer {
                page: Some("https://example.org/last".into()),
                ..Default::default()
            },
        );
        handle.bar_connection_closed(41);
        handle.follow_bars();
        assert!(handle.bar_toolbar(7).is_none());
        assert!(handle.bar_offer(7).is_none());
    }

    /// The fields the apps and the person ask for stay open across the shell's own passes, and
    /// the shell reads which one each window's bar holds, with the keys held off the window while
    /// one is: a search the app asked for is not lost to the next frame.
    #[test]
    fn a_bar_field_stays_open_until_it_is_closed() {
        let handle = shell();
        handle.open_bar_search(7, ui::window_toolbar::SearchOpening::Replace);
        handle.follow_bars();
        assert_eq!(
            handle.bar_field(7),
            Some(BarField::Search(ui::window_toolbar::SearchOpening::Replace))
        );
        assert!(handle.bar_takes_typing(), "the field takes what is typed");
        handle.follow_bars();
        assert_eq!(
            handle.bar_field(7),
            Some(BarField::Search(ui::window_toolbar::SearchOpening::Replace)),
            "a pass of the shell's own leaves the field open"
        );
        handle.close_bar_field(7);
        handle.follow_bars();
        assert_eq!(handle.bar_field(7), None);
        assert!(!handle.bar_takes_typing());

        handle.rename_in_bar_now(7);
        handle.follow_bars();
        assert_eq!(handle.bar_field(7), Some(BarField::Rename));
        handle.rename_in_bar(7);
        handle.follow_bars();
        assert_eq!(handle.bar_field(7), Some(BarField::Rename));
        handle.edit_bar_location(7);
        handle.follow_bars();
        assert_eq!(handle.bar_field(7), Some(BarField::Location));
    }

    /// The parts a window's app declares reach the shell as they were declared, and a press on
    /// one goes back to that app as the action it names — a leading control, an action, a view,
    /// a notice's button and a reaction alike.
    #[test]
    fn a_declared_bar_reaches_the_shell_and_its_presses_go_back() {
        use ui::window_toolbar::{
            ToolbarNavigation, ToolbarReaction, ToolbarReactions, ToolbarView, ToolbarViews,
        };
        let handle = shell();
        let toolbar = WindowToolbar {
            navigation: Some(ToolbarNavigation {
                back: true,
                forward: false,
            }),
            sidebar: Some(true),
            leading: vec![ToolbarAction::new("home", "house", "Home")],
            actions: vec![ToolbarAction::new("save", "check", "Save")],
            views: Some(ToolbarViews {
                name: "View".into(),
                choices: vec![ToolbarView {
                    id: "list".into(),
                    label: "List".into(),
                }],
                chosen: "list".into(),
            }),
            reactions: Some(ToolbarReactions {
                pills: vec![ToolbarReaction {
                    emoji: "🎉".into(),
                    count: 2,
                    mine: false,
                    names: vec!["Ada".into()],
                }],
                can_react: true,
            }),
            ..WindowToolbar::default()
        };
        handle.declare_bar(7, 41, Some(toolbar));
        handle.follow_bars();
        let held = handle.bar_toolbar(7).expect("the bar is declared");
        assert!(held.navigation.is_some_and(|navigation| navigation.back));
        assert_eq!(held.leading.len(), 1);
        assert_eq!(held.actions.len(), 1);
        assert_eq!(held.sidebar, Some(true));
        handle.bar_event(7, ToolbarEvent::Action { id: "save".into() });
        assert_eq!(
            handle.take_bar_events(),
            vec![(7, 41, ToolbarEvent::Action { id: "save".into() })],
            "a press goes back to the app that declared the bar"
        );
    }

    /// The shell's History button presses the window's own History part: its app is asked to
    /// open the history of what the window shows, not to run an action of that name. The app's
    /// own actions still reach it as presses.
    #[test]
    fn the_windows_history_part_asks_its_app_for_its_history() {
        use crate::desktop::navigation::ChromeEffect;
        let handle = shell();
        // A tilolang window declares no bar: it offers the bar its History, and hears the press.
        handle.offer_bar(
            7,
            41,
            ui::window_toolbar::WindowOffer {
                history: Some(ui::window_toolbar::HistoryOffer::Closed),
                ..Default::default()
            },
        );
        handle.follow_bars();
        for id in [ui::part_row::HISTORY, "save"] {
            handle
                .perform_verb(&ChromeEffect::BarAction {
                    tab: "7".into(),
                    id: id.into(),
                })
                .expect("the bar's press is carried");
        }
        assert_eq!(
            handle.take_bar_events(),
            vec![
                (7, 41, ToolbarEvent::History),
                (7, 41, ToolbarEvent::Action { id: "save".into() }),
            ]
        );
    }

    /// What the person does in a bar field goes to the app that declared the bar, and to no
    /// other: a window whose app keeps its bar to itself sends nothing.
    #[test]
    fn bar_events_go_to_the_app_that_declared_the_bar() {
        let handle = shell();
        handle.bar_event(7, ToolbarEvent::Search { query: "x".into() });
        assert!(
            handle.take_bar_events().is_empty(),
            "no app declared a bar to hear it"
        );
        handle.declare_bar(7, 41, Some(WindowToolbar::default()));
        handle.follow_bars();
        handle.bar_event(7, ToolbarEvent::Search { query: "y".into() });
        assert_eq!(
            handle.take_bar_events(),
            vec![(7, 41, ToolbarEvent::Search { query: "y".into() })]
        );
    }

    /// What an app in a process of its own asks of its window's bar is shell work
    /// the shell is asked to take up: each one brings it the pass that shows it,
    /// so a bar the person is not touching shows what its app declared rather
    /// than waiting for the shell to draw something of its own.
    #[test]
    fn every_bar_ask_brings_the_shell_its_next_pass() {
        let handle = shell();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let woken = std::sync::Arc::clone(&asked);
        handle.set_wake(std::sync::Arc::new(move || {
            woken.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        let toolbar = WindowToolbar {
            actions: vec![ToolbarAction::new("save", "plus", "Save")],
            ..WindowToolbar::default()
        };

        handle.declare_bar(7, 41, Some(toolbar));
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "a declaration asks for its pass"
        );
        handle.offer_bar(7, 41, ui::window_toolbar::WindowOffer::default());
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "an offer asks for its pass"
        );
        handle.declare_bar(7, 41, None);
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "taking parts away asks for its pass"
        );
        handle.edit_bar_location(7);
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "editing the location asks for its pass"
        );
        handle.open_bar_search(7, ui::window_toolbar::SearchOpening::Find);
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "opening the search asks for its pass"
        );
        handle.declare_targets(7, 41, Vec::new());
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "the window's controls ask for their pass"
        );
        handle.bar_connection_closed(41);
        assert!(
            asked.swap(false, std::sync::atomic::Ordering::Relaxed),
            "dropping what a closed connection asked for asks for its pass"
        );
    }

    /// A window whose dialog is open answers a press by name before the shell's chrome: the
    /// bars read the dialog's controls as the ones in front while it stands open, and as any
    /// other window's once it shuts. A control the app describes is the press path's in the same
    /// pass it is heard, as the tree that describes it is: no later update pass waits between the
    /// two, where an immediate second press would find the chrome instead.
    #[test]
    fn a_windows_dialog_stands_in_front_of_the_chrome() {
        let handle = shell();
        handle.declare_targets(
            7,
            41,
            vec![ui::window_targets::WindowTarget {
                role: "Button".to_owned(),
                name: "Close".to_owned(),
                identity: None,
                rect: [0.0, 0.0, 10.0, 10.0],
                actions: vec![ui::window_targets::TargetAction::Activate],
                level: None,
                shown: Some([0.0, 0.0, 10.0, 10.0]),
                selected: false,
            }],
        );
        assert!(
            handle.window_offers(7, "Close"),
            "the window's controls are the press path's as soon as it says them"
        );
        assert!(
            handle.modal_window_offering("Close").is_none(),
            "no dialog stands open yet"
        );
        handle.set_connection_modal(41, true);
        assert_eq!(
            handle.modal_window_offering("Close"),
            Some(7),
            "the window with the dialog answers before the chrome"
        );
        assert!(
            handle.modal_window_offering("Minimize").is_none(),
            "a name the dialog does not hold answers nowhere there"
        );
        handle.set_connection_modal(41, false);
        assert!(
            handle.modal_window_offering("Close").is_none(),
            "shut, the window is no longer in front"
        );
    }

    /// The keys typed after a press a window has not read wait for it, and go once it is read: a
    /// key typed the moment after a press belongs to what the press opens, which the shell cannot
    /// see yet. With no press in flight nothing waits.
    #[test]
    fn a_windows_keys_wait_for_the_press_it_has_not_read() {
        let handle = shell();
        handle.declare_targets(
            7,
            41,
            vec![ui::window_targets::WindowTarget {
                role: "Button".to_owned(),
                name: "Text".to_owned(),
                identity: None,
                rect: [0.0, 0.0, 10.0, 10.0],
                actions: vec![ui::window_targets::TargetAction::Activate],
                level: None,
                shown: Some([0.0, 0.0, 10.0, 10.0]),
                selected: false,
            }],
        );
        assert!(
            !handle.keys_await_press(),
            "no press is in flight, so a key costs no wait"
        );
        handle.press_written(41, 9);
        assert!(
            handle.keys_await_press(),
            "the window has not read the press: its keys wait"
        );
        handle.press_read(41, 9);
        assert!(
            !handle.keys_await_press(),
            "the press is read: the keys go, in order"
        );
        // The window in front ends: its holds go with it, and no key waits for a window gone.
        handle.press_written(41, 10);
        handle.bar_connection_closed(41);
        handle.follow_bars();
        assert!(
            !handle.keys_await_press(),
            "the window ended, so its keys go where keys go"
        );
    }

    /// A window whose app describes its own content answers a press by name by holding it: the
    /// press goes to the app with no role, which finds the control in its own tree and waits for
    /// the frame that draws it, before the chrome behind the window takes the words.
    #[test]
    fn a_window_answers_by_holding_a_press_before_the_chrome() {
        let handle = shell();
        handle.declare_targets(
            7,
            41,
            vec![ui::window_targets::WindowTarget {
                role: "Button".to_owned(),
                name: "Bold".to_owned(),
                identity: None,
                rect: [0.0, 0.0, 10.0, 10.0],
                actions: vec![ui::window_targets::TargetAction::Activate],
                level: None,
                shown: Some([0.0, 0.0, 10.0, 10.0]),
                selected: false,
            }],
        );
        assert_eq!(
            handle.front_window_speaking(),
            Some(7),
            "the window in front speaks for its own content"
        );
        handle
            .press_window_by_holding(
                7,
                "Close",
                ui::window_targets::TargetAction::Activate,
                crate::surfaces::PressBy::Caller,
            )
            .expect("the press is the window's to hold");
        let pressed = handle.take_target_presses();
        assert_eq!(pressed.len(), 1, "one press waits for the app");
        assert_eq!(pressed[0].tab, 7);
        assert_eq!(pressed[0].connection, 41);
        assert_eq!(pressed[0].name, "Close");
        assert!(
            pressed[0].role.is_empty(),
            "the window's own tree finds the control: the press names no role"
        );
    }

    /// The names the bars read are kept as they last read them: an unchanged pass costs one
    /// comparison, and a window's name changes only when what it shows does.
    #[test]
    fn the_bars_keep_the_names_they_last_read() {
        let mut bars = Bars::default();
        assert!(
            !bars.take_names(std::collections::BTreeMap::new()),
            "nothing named yet"
        );
        let names = std::collections::BTreeMap::from([(7, "Launch notes".to_owned())]);
        assert!(bars.take_names(names.clone()), "a new name is a change");
        assert_eq!(bars.names, names);
        assert!(!bars.take_names(names), "the same names change nothing");
    }

    /// The window's bar, its app offering a document that it replaces and matches expressions in,
    /// with the window's own find open where it stands: where a test of the find's controls stands.
    fn finding(handle: &DesktopHandle) {
        use crate::desktop::navigation::ChromeEffect;
        use ui::widget::FindAbilities;
        use ui::window_toolbar::SearchOffer;

        handle.declare_bar(7, 41, Some(WindowToolbar::default()));
        handle.follow_bars();
        handle.offer_bar(
            7,
            41,
            ui::window_toolbar::WindowOffer {
                search: SearchOffer::Document,
                find: FindAbilities {
                    replace: true,
                    regex: true,
                    hex: false,
                },
                ..ui::window_toolbar::WindowOffer::default()
            },
        );
        handle.follow_bars();
        handle
            .perform_verb(&ChromeEffect::BarFind {
                tab: "7".into(),
                replace: None,
            })
            .expect("the find opens");
        handle.follow_bars();
    }

    /// The bar's search control opens the window's own find where it stands, and the options it
    /// offers go to the app that owns the search, chosen on what that app said it runs under.
    #[test]
    fn the_bars_find_opens_and_its_options_go_to_the_app() {
        use crate::desktop::navigation::ChromeEffect;
        use ui::widget::FindAbilities;
        use ui::widget::FindMode;
        use ui::widget::FindOptions;
        use ui::window_toolbar::SearchOffer;
        use ui::window_toolbar::SearchOpening;

        let handle = shell();
        finding(&handle);
        assert_eq!(
            handle.bar_field(7),
            Some(BarField::Search(SearchOpening::Find)),
            "the window's find stands in the bar"
        );
        assert!(
            handle.bar_offer(7).is_some_and(|offer| offer.find.regex),
            "the bar reads what the app's find offers"
        );
        handle
            .perform_verb(&ChromeEffect::BarSearchOption {
                tab: "7".into(),
                option: "case".into(),
            })
            .expect("the option is taken");
        assert_eq!(
            handle.take_bar_events(),
            vec![(
                7,
                41,
                ToolbarEvent::SearchOptions {
                    options: FindOptions {
                        match_case: true,
                        ..FindOptions::default()
                    },
                },
            )],
            "matching case, on top of what the app runs under"
        );
        // The app runs under it now, as it says on its next offer.
        handle.offer_bar(
            7,
            41,
            ui::window_toolbar::WindowOffer {
                search: SearchOffer::Document,
                find: FindAbilities {
                    replace: true,
                    regex: true,
                    hex: false,
                },
                options: FindOptions {
                    match_case: true,
                    ..FindOptions::default()
                },
                ..ui::window_toolbar::WindowOffer::default()
            },
        );
        handle.follow_bars();
        handle
            .perform_verb(&ChromeEffect::BarSearchOption {
                tab: "7".into(),
                option: "regex".into(),
            })
            .expect("the option is taken");
        assert_eq!(
            handle.take_bar_events(),
            vec![(
                7,
                41,
                ToolbarEvent::SearchOptions {
                    options: FindOptions {
                        match_case: true,
                        mode: FindMode::Regex,
                        ..FindOptions::default()
                    },
                },
            )],
            "reading the query as an expression, where the content offers it"
        );
    }

    /// The replacement the bar's find asks for goes to the app, and closing it gives the keys
    /// back to the window.
    #[test]
    fn the_bars_find_replaces_in_the_app_and_closes() {
        use crate::desktop::navigation::ChromeEffect;

        let handle = shell();
        finding(&handle);
        handle
            .perform_verb(&ChromeEffect::BarSearchReplace {
                tab: "7".into(),
                with: "dog".into(),
                all: false,
            })
            .expect("the replacement is asked");
        assert_eq!(
            handle.take_bar_events(),
            vec![(
                7,
                41,
                ToolbarEvent::SearchReplace {
                    with: "dog".into(),
                    all: false,
                },
            )]
        );
        handle
            .perform_verb(&ChromeEffect::BarSearchClose { tab: "7".into() })
            .expect("the find closes");
        handle.follow_bars();
        assert_eq!(handle.bar_field(7), None);
        assert!(
            !handle.bar_takes_typing(),
            "the keys go back to the window's app"
        );
    }

    /// The resource each window shows, as the layout keeps it, is what its bar's find can
    /// search alone: the reading carries it by the window's tab.
    #[test]
    fn a_windows_shown_resource_is_read_by_its_tab() {
        let handle = shell();
        handle.set_window_resources(std::collections::BTreeMap::from([(
            7,
            "notes:note-3".to_owned(),
        )]));
        assert_eq!(handle.window_resource(7), Some("notes:note-3".to_owned()));
        assert_eq!(handle.window_resource(8), None);
    }

    /// A window's find widens to the system search over what its app holds, and to everything,
    /// through the shell's own search verb: the scope says what the search reaches, and typing
    /// into an open search keeps it.
    #[test]
    fn a_windows_find_widens_the_shells_search_to_what_it_reaches() {
        use crate::desktop::navigation::LayoutEffect;
        use crate::desktop::shell_verbs::ShellVerbs;
        use crate::desktop::shell_verbs::StartCards;
        use crate::desktop::state::search::SearchRequest;
        use ui::search::AppScope;
        use ui::search::Scope;

        let handle = shell();
        let asks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let cards: StartCards = std::rc::Rc::new(Vec::new);
        let verbs = ShellVerbs::new(handle.clone(), asks, cards);
        assert!(
            verbs
                .perform(&LayoutEffect::Search {
                    query: Some("relay".into()),
                    scope: Some("window".into()),
                    app: Some("so.tilo.app0".into()),
                    resource: Some("notes:note-3".into()),
                    label: Some("Release planning".into()),
                })
                .is_ok_and(|done| done)
        );
        assert_eq!(
            handle.shared.borrow().search_request,
            Some(SearchRequest::Open {
                scope: Scope::InApp(AppScope {
                    app: Some("so.tilo.app0".into()),
                    part: Some(ui::widget::search_request::ScopeDecl {
                        anchor: "notes:note-3".into(),
                        label: "Release planning".into(),
                    }),
                }),
                query: Some("relay".into()),
            }),
            "the note the window shows is what the search reaches"
        );
        assert!(
            verbs
                .perform(&LayoutEffect::Search {
                    query: Some("relay".into()),
                    scope: Some("app".into()),
                    app: Some("so.tilo.app0".into()),
                    resource: Some("notes:note-3".into()),
                    label: Some("Release planning".into()),
                })
                .is_ok_and(|done| done)
        );
        assert_eq!(
            handle.shared.borrow().search_request,
            Some(SearchRequest::Open {
                scope: Scope::InApp(AppScope {
                    app: Some("so.tilo.app0".into()),
                    part: None,
                }),
                query: Some("relay".into()),
            }),
            "the app in the window is what the search reaches"
        );
        assert!(
            verbs
                .perform(&LayoutEffect::Search {
                    query: Some("relay".into()),
                    scope: Some("everywhere".into()),
                    app: None,
                    resource: None,
                    label: None,
                })
                .is_ok_and(|done| done)
        );
        assert_eq!(
            handle.shared.borrow().search_request,
            Some(SearchRequest::Open {
                scope: Scope::Workspace,
                query: Some("relay".into()),
            }),
            "and everything is the workspace"
        );
    }

    /// A window offers every control its app describes, each where its app laid it out — even one
    /// past the pixels the client has drawn so far: a page taller than its window holds controls
    /// below the fold, which a person, a reader or a caller finds by name and scrolls to. A press
    /// by name reaches the window's own control; a press aimed past the window's edge lands on
    /// nothing, as a person sees nothing there.
    #[test]
    fn a_window_offers_its_controls_where_its_app_laid_them_out() {
        let handle = shell();
        let target = |name: &str, rect: [f64; 4]| ui::window_targets::WindowTarget {
            role: "Button".to_owned(),
            name: name.to_owned(),
            identity: None,
            rect,
            actions: vec![ui::window_targets::TargetAction::Activate],
            level: None,
            shown: Some(rect),
            selected: false,
        };
        handle.declare_targets(
            7,
            41,
            vec![
                target("Drawn", [10.0, 20.0, 110.0, 60.0]),
                target("Past the frame", [10.0, 600.0, 110.0, 640.0]),
            ],
        );
        handle.follow_bars();
        // The desktop lays its strip out, so the window has a place a well can stand in.
        crate::desktop::state::shown::lay_out(&mut handle.shared.borrow_mut());
        handle.place_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(0.0, 0.0, 800.0, 700.0),
        )]));
        // The client laid out for the whole frame and has drawn half of it: the low control keeps
        // the area its app gave it, so a caller finds it where it stands; whether any part of it
        // shows is the listing's to say.
        handle.place_drawn_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(0.0, 0.0, 800.0, 500.0),
        )]));
        let controls = |handle: &DesktopHandle| -> Vec<(String, (f64, f64, f64, f64))> {
            handle
                .window_controls()
                .into_iter()
                .map(|control| (control.name, control.rect))
                .collect()
        };
        let offered = controls(&handle);
        assert_eq!(
            offered
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["Drawn", "Past the frame"],
            "both are kept by name, so a tool still finds the one it means"
        );
        assert_eq!(offered[0].1, (10.0, 20.0, 100.0, 40.0), "the drawn control");
        assert_eq!(
            offered[1].1,
            (10.0, 600.0, 100.0, 40.0),
            "a control past the drawn surface keeps the area its app gave it"
        );
        // The frame comes: every control the app describes stands on pixels it shows.
        handle.place_drawn_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(0.0, 0.0, 800.0, 700.0),
        )]));
        let offered = controls(&handle);
        assert_eq!(
            offered[1].1,
            (10.0, 600.0, 100.0, 40.0),
            "the control stands where it is drawn once the client draws the whole room"
        );
    }

    /// A window the shell has given a new place offers its controls where its client last drew
    /// its surface, not at the room whose frame has not come yet: a press aimed at the listed
    /// place must reach the control the person sees.
    #[test]
    fn a_window_offers_its_controls_where_its_client_last_drew_them() {
        let handle = shell();
        let target = |name: &str, rect: [f64; 4]| ui::window_targets::WindowTarget {
            role: "Button".to_owned(),
            name: name.to_owned(),
            identity: None,
            rect,
            actions: vec![ui::window_targets::TargetAction::Activate],
            level: None,
            shown: Some(rect),
            selected: false,
        };
        handle.declare_targets(7, 41, vec![target("Drawn", [10.0, 20.0, 110.0, 60.0])]);
        handle.follow_bars();
        crate::desktop::state::shown::lay_out(&mut handle.shared.borrow_mut());
        // The shell has placed the window at (300, 100); its client has not drawn that room yet
        // and still shows the surface it last committed, at (0, 96).
        handle.place_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(300.0, 100.0, 1100.0, 800.0),
        )]));
        handle.place_drawn_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(0.0, 96.0, 800.0, 652.0),
        )]));
        let at = |handle: &DesktopHandle| {
            handle
                .window_controls()
                .into_iter()
                .next()
                .map(|control| control.rect)
        };
        assert_eq!(
            at(&handle),
            Some((10.0, 116.0, 100.0, 40.0)),
            "the control stands where the client has drawn it, not where the shell placed the window"
        );
        // The client draws the room the shell gave it: the control moves with its surface.
        handle.place_drawn_contents(std::collections::HashMap::from([(
            7,
            ui::kurbo::Rect::new(300.0, 100.0, 1100.0, 800.0),
        )]));
        assert_eq!(
            at(&handle),
            Some((310.0, 120.0, 100.0, 40.0)),
            "the control moves with the surface the client drew"
        );
    }
}
