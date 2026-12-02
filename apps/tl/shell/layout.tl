/// The person's layout: what is open where. It is a row across a workspace, a strip of places in
/// a row, a place showing a resource through a view, which the session keeps with the layout the
/// workspace shares, with history and undo.
///
/// The session reads it off the live layout and publishes its reading as
/// `session.layout`. The shell's views read it and change it only through the arranging
/// actions on `shell:layout` (`so.tilo.session`'s), so a person, an agent and a script
/// arrange the same way, attributed and undoable.
///
/// Every entry names the shell that made it (`shell`): a shell that does not know an entry
/// another shell made keeps it and never changes or removes it.
/// The person's layout as the session reads it off the layout: the workspaces it holds, its
/// rows, its strips, every place, and the window this device has in front. Which style it shows
/// is the shell's own view of it (`viewing`), this package's document, so a shell is picked per
/// person and device without changing what the layout holds.
type Layout (origin: session.layout) {
    /// The person at this device, by their name.
    person: Text merge register
    /// The strip whose window has the keyboard on this device, by its key; empty for none. The
    /// session reads it off this device's shell, so it is never a change of the layout, and a press
    /// that brings a window forward asks the session (`session.activate`).
    front: Text merge register
    /// Whether the workspace the person is in is not known yet: a device that keeps none asked
    /// its daemon which is theirs. Until it answers the layout holds no workspace, row, window or
    /// person, and the views draw the toolkit's waiting state where those stand.
    waiting: Bool merge register
    /// The name of the desktop this session is hosted in, where it runs in a window of one it did
    /// not start: what the bar says it is hosted at. Empty on a device of its own.
    hosted_at: Text
    /// The others here in the workspace in front.
    people: Collection<LayoutPerson>
    workspaces: Collection<LayoutWorkspace>
    rows: Collection<LayoutRow>
    strips: Collection<LayoutStrip>
    /// Every place, each naming the strip it is in, so the views need not walk the tree.
    places: Collection<LayoutPlace>
    /// The queries the canvas stands while an app answers them, by the place that shows each:
    /// what the person typed, what it found, or why nothing did (shell.md §8).
    queries: Collection<LayoutQuery>
    /// The resources those queries found, each naming the query it is of.
    refs: Collection<LayoutRef>
    /// What the person opened lately in the workspace in front, read off the workspace's history
    /// of what its windows showed: each resource once, theirs first, newest first. What they
    /// cleared and what they cannot read is not here.
    recents: Collection<LayoutRecent>
}

/// A resource the person opened lately: what it is, its app and type, and who opened it last and
/// when. The history surface lists them, narrowed to one app or type when an app asked for its
/// own (`session.recents(app: ...)`).
type LayoutRecent (origin: session.layout_recent) {
    /// Its id: the resource's address.
    key: Text merge register
    /// The resource, by its address, as `session.open` takes it.
    resource: Text merge register
    title: Text merge register
    /// The app that keeps it, by its canonical id.
    origin_app: Text merge register
    /// That app's name.
    app_title: Text merge register
    /// Its type, as its app publishes it.
    kind: Text merge register
    /// Who opened it last, by name.
    by: Text merge register
    at: Time
    /// Whether the person looking opened it last themselves.
    mine: Bool
}

/// A query a place shows while its app answers it: what the person typed, in which app, and what
/// came of it. Its place is the one whose key this is (`LayoutPlace.key`), and a press on a
/// row shows that match in the same place.
type LayoutQuery (origin: session.layout_query) {
    /// Its id: the place showing it.
    key: Text merge register
    /// What the person typed.
    text: Text merge register
    /// The app asked, by its canonical id.
    in_app: Text merge register
    /// The kind of resource the query names, as its app publishes it (`tube.channel`).
    kind: Text merge register
    /// How the search stands: `searching`, `one`, `several`, `none` or `failed`.
    state: Text merge register
    /// Why it failed, in the app's own words; empty while it does better.
    reason: Text merge register
}

/// A resource a query found: its address, the name it goes by, and its kind, the same three words a
/// place's document is named by.
type LayoutRef (origin: session.layout_ref) {
    key: Text merge register
    /// The query it is of, by its key.
    query: Text merge register
    address: Text merge register
    title: Text merge register
    kind: Text merge register
}

/// A workspace the person's layout shows.
type LayoutWorkspace (origin: session.layout_workspace) {
    key: Text merge register
    name: Text merge register
    /// Whether it is the workspace in front, which the shell shows.
    current: Bool
    /// Where the workspace opens as a page on the web (`/w/<workspace>/desktop`), when the shell
    /// is served there: what its card links to. Empty on a device, where switching shows the
    /// workspace in the same layout.
    home: Text merge register
}

/// Someone else here in the workspace in front: a person or an agent.
type LayoutPerson (origin: session.layout_person) {
    key: Text merge register
    name: Text merge register
}

/// A row of the layout: a strip across a workspace's width, holding columns.
type LayoutRow (origin: session.layout_row) {
    key: Text merge register
    workspace: Text merge register
    name: Text merge register
    /// Whether it is the row in front in its workspace.
    current: Bool
    /// The displays that show it, by id (`device.screen.output`): one display shows every row,
    /// and displays the person works on apart each keep the row they show while the person works
    /// on another, so each part of the shell draws the rows its own display names. Empty where the
    /// layout knows no display, where every row is drawn.
    shown_on: List<Int>
    /// How far this row's places are scrolled sideways, as the desktop beside the tree presents
    /// it: the row is drawn at this offset, and the person's wheel or fingers ask the desktop for
    /// another. Empty where nothing presents a pan, and the row scrolls itself.
    pan: Option<Float>
    /// The shell that made it; empty reads as this shell's.
    shell: Text merge register
}

/// A strip: a column of places, with a width, in a row of a workspace.
type LayoutStrip (origin: session.layout_strip) {
    key: Text merge register
    workspace: Text merge register
    row: Text merge register
    /// The display this device shows the strip on, by its id (`device.screen.output`): each part of
    /// the shell draws its own display's strips.
    display: Int
    /// Its width in per-mille of its row's usable width (333 narrow, 667 normal, 1000 wide).
    width: Int
    maximized: Bool
    /// The place in front, by its id; empty for none.
    active: Text merge register
    /// Whether it has a place on its workspace's canvas.
    placed: Bool
    canvas_x: Int
    canvas_y: Int
    canvas_width: Int
    canvas_height: Int
    /// Whether `canvas_height` is the most it takes: what it shows is as tall as what it holds
    /// up to it (a thing found where the person clicked).
    canvas_hugs: Bool
    /// Whether its window floats over the workspace's windows rather than standing in its row.
    floating: Bool
    /// Where the floating window stands now on the display this part draws, from its top-left
    /// corner: where the layout keeps it, or where the person's hand has it while they carry it.
    float_x: Int
    float_y: Int
    float_width: Int
    float_height: Int
    /// Whether the window has just closed: the session keeps it in the reading while the shell
    /// draws its frame's departure, back into the control the person opened it from.
    leaving: Bool
    /// The control the person pressed for it, in the shell's pixels as `x, y`: the dock icon or
    /// the search row the window comes out of and goes back into. Empty when a shortcut or an
    /// agent asked for it, which lands and grows where it stands.
    control: List<Int>
    shell: Text merge register
}

/// A place: one window, showing a resource through a view. A place is the shell's view of a
/// resource, so two places may show one resource, each with its own state.
type LayoutPlace (origin: session.layout_place) {
    key: Text merge register
    /// The strip it is in.
    strip: Text merge register
    /// The app showing the resource, by its canonical id (`so.tilo.terminal`).
    shows: Text merge register
    /// The view it shows the resource through; empty for the app's default.
    shown_as: Text merge register
    /// The document it shows, when it shows one.
    resource: Text merge register
    /// The title it is shown under.
    title: Text merge register
    /// What this place is called, on every surface: its window's title and its app's own name
    /// (`Groceries` in `Notes`, the one the person picked), or the app's name alone when the
    /// window has no title. The session resolves it, so the bar, the chips, the switcher, the
    /// overview and search never disagree, and none of them falls back to an app id.
    name: Text merge register
    /// Whether the person pinned it: an agent's layout leaves it alone.
    pinned: Bool
    /// Whether its window just closed: the place stands only while its frame's departure plays.
    leaving: Bool
    /// The shell that made it; empty reads as this shell's.
    shell: Text merge register
}

/// What the person shows of their layout: the shell's own view of it, in their own workspace
/// (`resources: .own`, `root viewing: Viewing`). The layout is the session's and the same
/// whichever way it is shown; this is what changes when the person picks a style, and switching
/// keeps every place where it was.
type Viewing {
    /// The style the person shows, as a view reference: a package and a view
    /// (`so.tilo.shell:strips`, `me.styles:timeline`). A style is a view of the
    /// layout any installed package declares; empty shows this shell's
    /// strips.
    style: Text
}

root viewing: Viewing

default view viewing_settings for Viewing

/// The shell's own settings: the style the person shows, and where to pick another. The
/// styles every installed package offers are listed by their own words; picking one
/// switches the shell, and the style's own settings stand under the list, from its own document.
view viewing_settings(v: Viewing) {
    page {
        section("Shell") {
            ui.Text("Switching a style keeps every window where it is.")
            style_switch(v)
        }
    }
}

/// Shows the shell through the style `style`: a package and a view (`so.tilo.shell:strips`).
/// Switching keeps the layout: the same places stand where they were, drawn another way.
action show_style(v: Viewing, style: Text) (icon: .layout_grid, label: "Show as") {
    require v.style != style "It is shown that way already"
    v.style = style
}
