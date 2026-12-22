app so.tilo.file-explorer "Files" (
    icon: .folder,
    category: .utility,
    tagline: "Browse your files",
    keywords: ["files", "file manager", "folder", "folders", "browse", "explorer", "documents", "downloads", "trash", "dateien", "ordner", "durchsuchen", "finder", "file explorer", "windows explorer", "nautilus", "dolphin", "thunar", "nemo", "directory", "browse files", "dateimanager", "verzeichnis", "datei-explorer"],
)

use so.tilo.device as device
use so.tilo.session as session
use tilo.actions as actions
use tilo.accounts as accounts
use tilo.workspace as workspace

op "transfer"
op "facts"

/// Browsing a connected cloud account's own folders, and importing what it holds: the cloud
/// account service lists them and reads their bytes, one entry at a time.
op "cloud-browse"
op "cloud-import"

/// Emptying this device's trash deletes what it holds for good: no undo brings it back.
op "empty-trash" changes device

/// How a folder's entries read.
enum SortBy {
    /// By what they are called.
    name
    /// By how much they hold.
    size
    /// By when they last changed.
    modified
    /// By the kind of file they are.
    format
}

/// One entry of a folder: what its disk shows, kept where an action read it, since a view is
/// drawn again from what it is shown and never reads a disk itself.
type Entry {
    /// What it is called, as its folder shows it.
    name: Text = ""
    /// The path that reaches it.
    path: Text = ""
    /// Whether it is a folder.
    folder: Bool = false
    /// Its size in bytes; 0 for a folder.
    size: Int = 0
    /// When its content last changed.
    modified: Time
    /// Whether its name starts with a dot.
    hidden: Bool = false
    /// Where it stood before it was trashed; empty for one that never was.
    original: Text = ""
}

/// A folder as one action read it: its path, what it held and what went wrong, so the window
/// draws a listing a keystroke old at worst and says the reason a folder did not open.
type Listing {
    /// The place it lists: a path, or `trash` for this device's trash.
    path: Text = ""
    /// What the place holds; each entry is a resource of its own, so a row's actions, such as
    /// sending it to a nearby device, are published wherever a person or an agent reaches it.
    entries: Collection<Entry>
    /// Why it could not be read; empty when it was.
    error: Text = ""
    /// Whether an action has read it at all.
    read: Bool = false
    /// The watch this window keeps on the folder, so a change on the disk shows at once.
    watch: Text = ""
}

/// A place the sidebar offers, kept as a resource so the system's search finds it by name too.
type Place (title: label) {
    /// What the place is called.
    label: Text = ""
    /// Where it goes: a path, `~`, or `trash`, `recent` or `applications`.
    path: Text = ""
    /// The heading over it in the sidebar.
    group: Text = "Places"
    /// Where it stands among the places of its heading: smaller above.
    order: Int = 500
}

/// A place the person marked in the sidebar.
type Favorite (title: place) {
    place: Text
}

/// A file recently opened, so it is one press away again.
type Recent (title: name) {
    name: Text = ""
    path: Text = ""
    opened: Time
    /// Whether the file it names is gone from where it stood, so the row says why it opens nothing.
    gone: Bool = false
}

/// The preview made for the picture at `path`, kept once so the window draws it again without
/// asking the device each time; the file is none while the device says it has no preview, and
/// `modified` is when the picture changed as it did when the preview was made, so one made
/// before the picture changed is made again.
type Preview (title: path) {
    path: Text = ""
    modified: Time
    file: Option<File> = .none
}

/// A folder an entry can be put in, offered by the rows that move, copy and extract into one.
type Destination (title: name) {
    name: Text = ""
    path: Text = ""
}

/// A saved shortcut that runs on a file, as the action catalogue offers it.
type Runner (title: label) {
    label: Text = ""
    address: Text = ""
    argument: Text = ""
}

/// A copy or a move the device carries out as its own work, so a large one says how far it has
/// got and can be stopped: what it is doing, in the person's words, and how it stands. It keeps
/// what it was asked, so one that stopped short can be started again.
type Transfer (title: label) {
    /// The device's job; empty once it ended.
    job: Text = ""
    /// What it does: "Copying 3 items to “Pictures”".
    label: Text = ""
    /// Bytes written, of how many.
    done: Int = 0
    total: Int = 0
    /// The entry it is on.
    current: Text = ""
    /// Why it stopped short; empty while it runs or once it finished.
    failed: Text = ""
    /// Whether the device says it has run long enough for the window to show a row for it: a
    /// copy that finishes in a moment is done before a row could say anything, so it never
    /// flashes one.
    shown: Bool = false
    /// What it was asked to do, so a retry asks again.
    paths: List<Text>
    folder: Text = ""
    moving: Bool = false
    /// Each entry it put in place, so a paste can be undone.
    placed: List<Placed>
}

/// One entry a transfer put in place: where it came from, and where it landed.
type Placed {
    from: Text = ""
    to: Text = ""
}

/// One transfer of a file between this device and another nearby one, as Nearby Send reports
/// it: kept here, one resource per transfer, so saving an offer, turning it down and asking how
/// far it got are actions a row, an agent and a script reach alike.
type NearbyTransfer (title: name, readers: author) {
    /// The handle Nearby Send names it by.
    handle: Text = ""
    /// What it carries.
    name: Text = ""
    /// Where it stands: `offered`, `sending`, `done`, `declined` or `failed`.
    state: Text = ""
    /// How much of it landed, in percent.
    progress: Int = 0
    /// Whether it is coming to this device.
    incoming: Bool = false
    /// The other device's name.
    peer: Text = ""
    /// Where the person who receives it chooses to put it; empty until they do.
    destination: Text = ""
}

/// One of the person's devices reachable nearby now, as Nearby Send reports it: a resource of its
/// own, so a row's send action takes the device and the palette, a menu and an agent offer the
/// devices that are here.
type NearbyDevice (title: name, readers: author) {
    /// The name the device goes by.
    name: Text = ""
    /// The handle Nearby Send names it by.
    handle: Text = ""
}

/// A folder a file another device offers can land in: a resource of its own, so the person saving
/// it chooses the folder itself.
type NearbyDestination (title: name, readers: author) {
    /// What the folder is called, as the person reads it.
    name: Text = ""
    /// The handle Nearby Send names it by.
    handle: Text = ""
}

/// What the window last did that it can take back: the entries a Move to Trash put away, or the
/// entries a paste put in place.
type UndoStep {
    /// `trash` for a Move to Trash, `transfer` for a paste or a move.
    what: Text = ""
    /// The trash names to bring back.
    trash: List<Text>
    /// What a transfer placed, by where it came from and where it landed.
    pasted: List<Placed>
    moving: Bool = false
}

/// What a file's header says it is: a picture's size, how long a recording plays, how many pages
/// a document has, and its codec and container; `0` or empty where it says nothing.
type FileFacts {
    width: Int = 0
    height: Int = 0
    /// How long it plays, in milliseconds.
    duration: Int = 0
    pages: Int = 0
    codec: Text = ""
    container: Text = ""
}

/// Complete records from the start of a delimited file, stored with the selection.
type TableSample {
    columns: Int
    rows: Int
    cells: List<SampleCell>
}

type SampleCell {
    address: Text
    text: Text
}

/// What a transfer asks of the device: the entries at `paths` put into `folder`, and what to do
/// with a name the folder already holds: `skip`, `replace`, or empty to keep both.
type TransferAsk {
    paths: List<Text>
    folder: Text
    moving: Bool
    clash: Text = ""
}

/// A pair of names that meet: what the person carries into `folder`, where `clashing` already
/// stands, so the window can ask which of the three answers to give.
type Clash {
    paths: List<Text>
    folder: Text
    moving: Bool
    clashing: List<Text>
}

/// What this window carries from a copy or a cut: the entries it took, by their paths, and
/// whether a paste moves them.
type Carried (noun: "carried entry") {
    paths: List<Text>
    cut: Bool = false
}

/// A paste or a restore the desktop's own clipboard carried out, as it answers what it did: the
/// entries that landed, where each came from and where it stands now, and the operation it ran
/// under, so a second answer for the same paste records nothing twice.
type ClipboardReceipt {
    operation: Text = ""
    placed: List<Placed>
}

/// What one of the workspace tree's own verbs is asked with: paths in the workspace, `""` for
/// its own folder. `entries` are paths from `from` or `folder`; what a verb does not read it
/// leaves alone. A file written is its `text`, or the `content` the workspace holds of it.
type TreeAsk {
    parent: Text = ""
    folder: Text = ""
    to: Text = ""
    entry: Text = ""
    name: Text = ""
    entries: List<Text>
    all: Bool = false
    text: Option<Text> = .none
    content: Option<Text> = .none
}

/// One entry a verb of the workspace's tree touched: where it stood, and where it is now. It has
/// no place where it was made, or where it went to the trash.
type TreeEntry {
    from: Option<Text> = .none
    to: Option<Text> = .none
}

/// What a verb of the workspace's tree answered: each entry it touched, where it stood and where
/// it is now.
type TreeAnswer {
    entries: List<TreeEntry>
}

/// How far a transfer has got, as the device records it.
type TransferState {
    done: Int
    total: Int
    current: Text
    /// Whether it has run long enough to show a row: a copy that finishes in a moment never
    /// makes the window flash one.
    visible: Bool = false
    /// Each entry it has put in place so far; none while its device says none, as an older
    /// device does.
    placed: Option<List<Placed>> = .none
}

/// One item a connected cloud account holds, as browsing its folder read it: what it is called,
/// whether it is a folder, how much it holds, and the extension a document that lives in the
/// provider lands under.
type CloudItem {
    /// The provider's key, as fetching it names it and as a folder's read names it.
    key: Text = ""
    name: Text = ""
    folder: Bool = false
    size: Int = 0
    /// The extension a document that lives only in the provider is exported as; empty for a file.
    exported_as: Text = ""
}

/// What browsing a cloud folder asks the device: the account, and the folder in it (`folder` none
/// for the account's top).
type CloudBrowseAsk {
    account: Text = ""
    folder: Option<Text> = .none
}

/// What a cloud folder holds, as the device browsed it.
type CloudListing {
    entries: List<CloudItem>
}

/// What reading a cloud folder came to: what it holds, or why it could not be read.
type CloudRead {
    entries: List<CloudItem>
    error: Text = ""
}

/// What importing chosen cloud items asks the device: where in the account they stand, which of
/// them, and the folder on this computer they land in.
type CloudImportAsk {
    account: Text = ""
    folder: Option<Text> = .none
    items: List<Text>
    to: Text = ""
}

/// A connected cloud account browsed in the window: where in the account the person is, what the
/// folder holds, what they chose to bring over, and why the last read failed.
type Cloud {
    account: Text = ""
    name: Text = ""
    /// The folder of the account shown, by its id; empty for the account's top.
    folder: Text = ""
    /// The folders entered from the top, so Up goes back the way the person came.
    trail: List<CloudItem>
    entries: List<CloudItem>
    /// The entries chosen here, by their ids.
    chosen: List<Text>
    /// Why the last read failed; empty when it did not.
    error: Text = ""
}

/// One person's window on this device's files: where they are, how they look, what they marked,
/// what they carry, and the folders this window has read. It is the reader's own, so two people
/// at one workspace never turn each other's pages.
type Session (readers: author) {
    /// The place shown: a folder of the workspace's tree by its path (`""` for the workspace's
    /// own folder), a folder picked on this device, or `trash`, `recent` or `applications`.
    here: Text = ""
    sort: SortBy = .name
    ascending: Bool = true
    /// Whether names starting with a dot show.
    hidden: Bool = false
    /// Whether the listing draws as a grid.
    grid: Bool = false
    /// Whether the listing draws as Miller columns (parent, current, and selected preview).
    columns: Bool = false
    /// How large the entries stand: 0 smaller, 1 regular, 2 larger.
    zoom: Int = 1
    /// The places gone before and put away, so back and forward walk the way the person came.
    went: List<Text>
    ahead: List<Text>
    /// What the person copied or cut here, and whether a paste moves it.
    carrying: List<Text>
    cutting: Bool = false
    /// The folders this window has read.
    listings: Collection<Listing>
    /// The previews it has drawn of the pictures it listed, by the path of each.
    previews: Collection<Preview>
    /// The picture a chosen file shows, when it is one, and the text a chosen file holds.
    preview: Option<File> = .none
    previewed: Text = ""
    words: Text = ""
    table: Option<TableSample> = .none
    /// What the chosen file's own header says it is, as the device read it.
    facts: Option<FileFacts> = .none
    /// The selected paths. Moving through their previews keeps this list intact.
    chosen: List<Text>
    /// The entry the inspector shows, by its path; empty while nothing is chosen.
    selected: Text = ""
    /// The templates the person keeps in `~/Templates`, offered when a new file is named.
    templates: List<Text>
    /// The path of the entry the person asked to open with, and the apps that open it.
    opening: Text = ""
    openers: List<host.DocumentApp>
    /// The file a shortcut is offered for, and the shortcuts offered for it.
    running: Text = ""
    runners: Collection<Runner>
    /// The last thing that went wrong, for the window to say; empty while nothing did.
    notice: Text = ""
    /// The copies and moves under way from this window, and the ones that stopped short.
    transfers: Collection<Transfer>
    /// A copy, move or paste whose names meet ones the folder holds, waiting for the person's
    /// answer; none while nothing waits.
    clash: Option<Clash> = .none
    /// The connected cloud account the person is browsing to import from; none while none is.
    cloud: Option<Cloud> = .none
    /// The entry being shared, by its path; empty while the share sheet is not open.
    sharing: Text = ""
    /// What this window last did that it can take back.
    undo: Option<UndoStep> = .none
    /// The pastes and restores the desktop's clipboard answered this window, by the operation
    /// each ran under, so one answered twice is recorded once.
    recorded: List<Text>
}

/// The workspace's Files: one window per person, the places they marked, and what they opened.
type Files {
    sessions: Collection<Session>
    places: Collection<Place>
    favorites: Collection<Favorite>
    recent: Collection<Recent>
    /// The files moving between this device and the nearby ones, kept in step with Nearby Send's
    /// own reading so each transfer stands as a row with its actions.
    nearby: Collection<NearbyTransfer>
    /// The devices reachable nearby now, and the folders a received file may land in, each a
    /// resource a send or a save names.
    devices: Collection<NearbyDevice>
    destinations: Collection<NearbyDestination>
}

root files: Files

default view files for Files

place view folder_contents for Files

/// A new Files starts with the places its sidebar offers: the workspace's own folder, and the
/// places this app keeps itself.
initial action standard_places(f: Files) {
    f.places.insert(Place(label: "Files", path: "", group: "Places", order: 0))
    for place in default_places() {
        f.places.insert(place)
    }
}

/// The places a Files sidebar offers beside the workspace's own folder: this person's home and
/// the folders under it, this computer's root, its trash, the files opened lately and its apps.
fn default_places() -> List<Place> {
    [
        Place(label: "Home", path: "~", group: "Places", order: 10),
        Place(label: "Recent", path: "recent", group: "Places", order: 20),
        Place(label: "Shared with me", path: "shared", group: "Places", order: 30),
        Place(label: "Trash", path: "trash", group: "Places", order: 40),
        Place(label: "Desktop", path: "~/Desktop", group: "Library", order: 10),
        Place(label: "Documents", path: "~/Documents", group: "Library", order: 20),
        Place(label: "Downloads", path: "~/Downloads", group: "Library", order: 30),
        Place(label: "Pictures", path: "~/Pictures", group: "Library", order: 40),
        Place(label: "Music", path: "~/Music", group: "Library", order: 50),
        Place(label: "Videos", path: "~/Videos", group: "Library", order: 60),
        Place(label: "Applications", path: "applications", group: "Library", order: 70),
        Place(label: "Root", path: "/", group: "This computer", order: 10),
    ]
}

/// Adds the places a Files made before these stood in its sidebar still lacks.
action add_standard_places(f: Files) {
    for place in default_places() {
        if f.places.find(x -> x.path == place.path) == .none { f.places.insert(place) }
    }
}

/// Opening Files reads the folder the person is in, unless this window has read it already.
opened action arrive(f: Files) uses files, time {
    add_standard_places(f)
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if s.listings.find(l -> l.path == s.here) == .none { read_listing(f, s.here) }
    // The devices a row can send to and the folders a file may land in are published as the
    // window opens, and kept in step while it shows.
    sync_nearby(f)
}

/// Reads the place `place` into this window's listing for it: a folder's entries, this device's
/// trash, or nothing for the places this app keeps itself.
///
/// A folder of the workspace's tree is not read here: the view follows it as the reading
/// `files/folder~<path>`, which the workspace publishes from its own tree and keeps current as
/// the tree changes, whoever changes it.
action read_listing(f: Files, place: Text = "") uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let path = if place == "" { s.here } else { place }
    if path == "recent" or path == "applications" or path == "shared" {
        return
    }
    if workspace_place(path) {
        // The window draws the workspace's own reading; the entries it mirrors here are what a
        // row's actions are published on.
        sync_tree(f, path)
        return
    }
    let listing = s.listings.find(l -> l.path == path) ?? s.listings.insert(Listing(path: path))
    if path != "trash" and listing.watch == "" {
        match File.watch(path, "changed") {
            .ok(token) => {
                listing.watch = token
            }
            .err(_) => {}
        }
    }
    if path == "trash" {
        hold_entries(listing, f, "trash")
        return
    }
    hold_entries(listing, f, "disk")
}

/// Runs when a watched folder changes: reads the folder shown again.
action changed(f: Files) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    read_listing(f, s.here)
}

/// Keeps the entries a folder of the workspace's tree publishes in step with the tree's own
/// reading, so each entry is a resource whose row actions an agent or a script reaches as the
/// person does. The window draws the reading itself, never this.
agents action sync_tree(f: Files, path: Text) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    // A timer or a recovery press may still name the folder just left.
    // Only reconcile the current reading. The workspace owns the watch.
    if path != s.here or not workspace_place(path) {
        return
    }
    let listing = s.listings.find(l -> l.path == path) ?? s.listings.insert(Listing(path: path))
    hold_entries(listing, f, "workspace")
}

/// Makes the entries the listing publishes the ones `source` names: the folder it lists on this
/// device (`disk`), this device's trash (`trash`), the workspace's own reading of it
/// (`workspace`), or the entries it holds in the order the window now sorts them (`arrange`).
///
/// What it holds is read from the small names here, never carried as an argument: a change
/// records its action's arguments, so an action handed ten thousand entries would write them
/// into every change it makes of the folder.
///
/// The same places in the same order change only the fields that moved; a different set or
/// order is put in place whole, so a folder read writes what changed on the disk and nothing
/// else.
agents action hold_entries(l: Listing, files: Files, source: Text) uses files, time {
    let s = files.sessions.first() ?? files.sessions.insert(Session())
    let wanted: List<Entry> = if source == "arrange" {
        ordered_entries(l.entries.map(e -> e), s.sort, s.ascending)
    } else if source == "workspace" {
        workspace_entries(l.path)
    } else if source == "trash" {
        match File.trash_entries() {
            .ok(items) => items.map(
                t -> Entry(
                    name: t.name,
                    path: t.path,
                    folder: false,
                    size: 0,
                    modified: t.deleted,
                    original: t.original,
                ),
            ),
            .err(why) => {
                l.error = why
                return
            }
        }
    } else {
        match File.list(l.path) {
            // The folder is arranged as it is read, once, so a draw of the window reads the
            // order it shows instead of ordering ten thousand entries again for every frame.
            .ok(found) => ordered_entries(
                found
                    .map(
                        e -> Entry(
                            name: e.name,
                            path: e.path,
                            folder: e.folder,
                            size: e.size,
                            modified: e.modified,
                            hidden: e.hidden,
                        ),
                    )
                    .filter(e -> not e.hidden or s.hidden),
                s.sort,
                s.ascending,
            ),
            .err(why) => {
                l.error = why
                return
            }
        }
    }
    // Retire vanished paths when the active folder catches up. A later file at
    // the same path must not inherit the selection. A drag keeps its own payload.
    if source == "workspace" and l.path == s.here and s.selected != "" {
        let present = wanted.map(e -> e.path)
        let remaining = s.chosen.filter(p -> present.contains(p) or parent_of(p) != s.here)
        if remaining.len() != s.chosen.len() {
            s.chosen = remaining
        }
        if not present.contains(s.selected) and parent_of(s.selected) == s.here {
            s.selected = remaining.last() ?? ""
        }
    }
    if source == "disk" or source == "trash" {
        l.error = ""
        l.read = true
    }
    // A folder's reading names times to the millisecond; a record keeps the second it fell in,
    // so a time the device wrote is stored as every other time is.
    let times = wanted.map(w -> Time.parse(w.modified.iso(), near: now) ?? now)
    // What it holds is read once and the fields compared from it: reading the collection again
    // for each entry would read the whole folder once per entry.
    let held_entries = l.entries.map(e -> e)
    if held_entries.map(e -> e.path) == wanted.map(e -> e.path) {
        for i in wanted.map((w, i) -> i) {
            if let held = held_entries.at(i) {
                if let w = wanted.at(i) {
                    let modified = times.at(i) ?? now
                    if held.name != w.name {
                        held.name = w.name
                    }
                    if held.folder != w.folder {
                        held.folder = w.folder
                    }
                    if held.size != w.size {
                        held.size = w.size
                    }
                    if held.modified != modified {
                        held.modified = modified
                    }
                    if held.hidden != w.hidden {
                        held.hidden = w.hidden
                    }
                    if held.original != w.original {
                        held.original = w.original
                    }
                }
            }
        }
        return
    }
    for held in held_entries {
        l.entries.remove(held)
    }
    for i in wanted.map((w, i) -> i) {
        if let w = wanted.at(i) {
            l.entries.insert(
                Entry(
                    name: w.name,
                    path: w.path,
                    folder: w.folder,
                    size: w.size,
                    modified: times.at(i) ?? now,
                    hidden: w.hidden,
                    original: w.original,
                ),
            )
        }
    }
}

/// Makes the previews of a few entries in the folder shown that have none yet, as the window
/// shows it: a folder of photographs fills with their pictures while the person looks at it,
/// without the window waiting for every one when the folder is read.
action preview_step(f: Files) uses files, image {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let l = place_listing(s) {
        let entries = if workspace_place(s.here) {
            visible_entries(s)
        } else { l.entries.map(e -> e) }
        let waiting = entries.filter(
            e -> not e.folder and is_previewable(e.name) and not preview_fresh(s, e),
        )
        for e in waiting.take(6) {
            let made = File.preview(e.path, 512)
            if let held = s.previews.find(p -> p.path == e.path) {
                held.modified = e.modified
                match made {
                    .ok(found) => {
                        held.file = found
                    }
                    .err(_) => {
                        held.file = .none
                    }
                }
            } else {
                match made {
                    .ok(found) => {
                        s.previews.insert(Preview(path: e.path, modified: e.modified, file: found))
                    }
                    .err(_) => {
                        s.previews.insert(Preview(path: e.path, modified: e.modified))
                    }
                }
            }
        }
    }
}

/// The preview drawn for the picture at `path`, or none while it has not been made.
fn preview_of(s: Session, path: Text) -> Option<Preview> {
    s.previews.find(p -> p.path == path)
}

/// Where the preview of `e` stands, when the window has one made from the entry as it stands:
/// the picture a list row leads with, from the same preview the grid's card draws; empty when
/// there is none, so the row keeps its kind's glyph.
fn picture_url(s: Session, e: Entry) -> Text {
    if e.folder {
        ""
    } else if let held = preview_of(s, e.path) {
        if held.modified == e.modified {
            if let made = held.file { made.url } else { "" }
        } else { "" }
    } else { "" }
}

/// Whether the preview drawn for the entry `e` was made from the picture as it stands now.
fn preview_fresh(s: Session, e: Entry) -> Bool {
    if let p = preview_of(s, e.path) { p.modified == e.modified } else { false }
}

/// Whether the folder shown holds an entry with no preview of it as it stands now.
fn previews_waiting(s: Session, visible: List<Entry>) -> Bool {
    if workspace_place(s.here) {
        visible.any(e -> not e.folder and is_previewable(e.name) and not preview_fresh(s, e))
    } else if let l = place_listing(s) {
        l.entries.any(e -> not e.folder and is_previewable(e.name) and not preview_fresh(s, e))
    } else { false }
}

/// Goes to the place `place`, reading it: a folder of the workspace's tree, one picked on this
/// device, the trash, the recent files or the apps. `carrying` is a drag that has rested on the
/// place's row or card: the spring-loaded folder opens under the hand, and what was chosen stays
/// chosen, since the drag still carries it to be let go inside.
action go(f: Files, place: Text, carrying: Bool = false) uses files, time {
    let to = workspace_form(place)
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if s.here != to {
        s.went = s.went + [s.here]
        s.ahead = []
    }
    enter_folder(f, to, carrying)
}

/// Clears folder-local selection and previews on every navigation path. The clipboard survives.
action enter_folder(f: Files, to: Text, carrying: Bool = false) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.here = to
    s.selected = ""
    if not carrying {
        s.chosen = []
    }
    s.opening = ""
    s.openers = []
    s.preview = .none
    s.previewed = ""
    s.words = ""
    s.facts = .none
    s.table = .none
    read_listing(f, to)
    if to == "recent" { check_recent(f) }
}

/// Goes back to the place the person came from.
action back(f: Files) uses files, time {
    require can_go_back(f) "There is nowhere to go back to"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let last = s.went.last() {
        s.went = s.went.take(s.went.len() - 1)
        s.ahead = s.ahead + [s.here]
        enter_folder(f, last)
    }
}

/// Goes forward again to the place the person left.
action forward(f: Files) uses files, time {
    require can_go_forward(f) "There is nowhere to go forward to"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let next = s.ahead.last() {
        s.ahead = s.ahead.take(s.ahead.len() - 1)
        s.went = s.went + [s.here]
        enter_folder(f, next)
    }
}

/// Goes to the folder above the one shown.
action up(f: Files) uses files, time {
    require not at_top(f) "This is already the top folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    go(f, if folder_place(s.here) { parent_of(s.here) } else { home_place() })
}

/// Shows `path` in this window: the folder itself when it is one, and the folder that holds it with
/// the entry chosen when it is a file. It is how another app sends a person to a file it made, and
/// how an agent or a link brings them to one, so the person reads where it stands in its folder.
action show(f: Files, path: Text) uses files, time {
    let at = workspace_form(path)
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if at == "" {
        go(f, home_place())
        return
    }
    match entry_of(at) {
        .err(why) => {
            s.notice = "Couldn’t look at “{place_name(at)}”: {why}"
        }
        .ok(found) => {
            if let e = found {
                if e.folder {
                    go(f, e.path)
                } else {
                    let folder = parent_of(e.path)
                    if s.here != folder {
                        s.went = s.went + [s.here]
                        s.ahead = []
                    }
                    s.here = folder
                    s.opening = ""
                    s.openers = []
                    s.preview = .none
                    s.previewed = ""
                    s.words = ""
                    // The file a person was sent to is chosen by its path at once, before the
                    // folder's reading is there: its row shows as the chosen one when it
                    // arrives, and the inspector looks for the entry by that path beside it.
                    s.chosen = [e.path]
                    s.selected = e.path
                    read_listing(f, folder)
                    inspect(f, e.path)
                }
            } else {
                s.notice = "“{place_name(at)}” is not here anymore"
            }
        }
    }
}

/// Extracts the archive at `path` into `folder`, into a folder named after it there: what the
/// rows that offer a folder to extract into ask.
action extract_into(f: Files, path: Text, folder: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let to = free_name(f, folder, stem_of(name_of(path)))
    if workspace_place(path) and workspace_place(folder) {
        let ask = TreeAsk(folder: parent_of(path), entry: name_of(path), to: join(folder, to))
        let why = change_tree(f, "extract", ask)
        if why != "" {
            s.notice = "Couldn’t extract “{name_of(path)}”: {why}"
        }
        return
    }
    match File.extract(path, join(folder, to)) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t extract “{name_of(path)}”: {why}"
        }
    }
}

/// Moves the entries the person chose into `folder`, keeping a taken name both.
action move_into(f: Files, folder: Text) uses files, time {
    put_into(f, acted_on(f), folder, true)
}

/// Moves the entries the person dragged onto the folder `folder`, by their `paths`, as "Move to…"
/// does, keeping a taken name both. A folder let go on itself, inside itself or on the folder its
/// entries already stand in moves nothing.
action drop_into(f: Files, paths: List<Text>, folder: Text) uses files, time {
    if paths.is_empty()
        or paths.any(p -> p == folder or folder.starts_with(p + "/") or parent_of(p) == folder) {
        return
    }
    put_into(f, paths, folder, true)
}

/// Copies the entries the person chose into `folder`, keeping a taken name both.
action copy_into(f: Files, folder: Text) uses files, time {
    put_into(f, acted_on(f), folder, false)
}

/// Puts the entries at `paths` into `folder`, moving them or copying them, as the device's own work:
/// the window shows how far it has got and can stop it. A name the folder already holds is asked
/// about first, unless `clash` is the answer already given: skip it, keep both as “name (2)”, or
/// replace it.
action put_into(
    f: Files,
    paths: List<Text>,
    folder: Text,
    moving: Bool,
    clash: Text = "",
) uses files, time {
    require not paths.is_empty() "Choose a file first"
    require folder_place(folder) "Choose a folder to put them in"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    // The workspace's tree moves and copies as one change of its own, and a path on this device
    // is none of it: the tree says so. It keeps both of a copy's taken names, and refuses a
    // move onto one.
    if workspace_place(folder) or paths.any(p -> workspace_place(p)) {
        let verb = if moving { "move" } else { "copy-into" }
        let why = change_tree(f, verb, TreeAsk(to: folder, entries: paths))
        if why != "" {
            s.notice = "Couldn’t put them there: {why}"
        }
        return
    }
    if clash == "" {
        let held = names_in(folder)
        let meeting = paths.filter(p -> held.contains(name_of(p)))
        if not meeting.is_empty() {
            s.clash = .some(Clash(paths: paths, folder: folder, moving: moving, clashing: meeting))
            return
        }
    }
    let what = if paths.len() == 1 {
        "“{name_of(paths.first() ?? "")}”"
    } else { "{paths.len()} items" }
    let label = if moving {
        "Moving {what} to “{name_of(folder)}”"
    } else {
        "Copying {what} to “{name_of(folder)}”"
    }
    let t = s.transfers.insert(Transfer(label: label, paths: paths, folder: folder, moving: moving))
    match engine.start(
        "transfer",
        json.encode(TransferAsk(paths: paths, folder: folder, moving: moving, clash: clash)),
        done: j -> transfer_ended(f, t, j),
        progress: j -> transfer_moved(t, j),
    ) {
        .err(why) => {
            s.transfers.remove(t)
            s.notice = "Couldn’t put them there: {why}"
        }
        .ok(job) => {
            t.job = job
        }
    }
}

/// The names of what `folder` holds, as this window reads it: the workspace's own reading of a
/// folder of its tree, or the disk. The window's listing holds the entries it shows — hidden
/// names left out and the order it sorts them in — so a name a folder holds is read from the
/// folder itself, so a hidden one is never overwritten.
fn names_in(folder: Text) -> List<Text> {
    if workspace_place(folder) {
        workspace_entries(folder).map(e -> e.name)
    } else {
        match File.list(folder) {
            .ok(found) => found.map(e -> e.name),
            .err(_) => [],
        }
    }
}

/// Answers the question the folder's names put: `skip` the entries whose names meet, `keep-both`
/// put them under “name (2)”, or `replace` what the folder holds; empty puts the question away
/// and puts nothing.
action answer_clash(f: Files, answer: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let waiting = s.clash {
        s.clash = .none
        if answer != "" {
            put_into(f, waiting.paths, waiting.folder, waiting.moving, answer)
        }
    }
}

/// Only a row this window still shows can answer a late press. A workspace's
/// mirrored listing can be a refresh behind the folder that drew the row.
fn entry_at(f: Files, s: Session, path: Text) -> Option<Entry> {
    if not workspace_place(s.here) {
        return place_entry(f, path)
    }
    let rows = visible_entries(s)
    if not s.columns or parent_of(path) == s.here {
        return rows.find(e -> e.path == path)
    }
    // Columns show the parent and the selected subfolder only while the
    // current folder has visible rows.
    if rows.is_empty() {
        return .none
    }
    let parent = parent_of(path)
    let active = active_path(s, selected_rows(s, rows).map(e -> e.path))
    if not at_top(f) and parent == parent_of(s.here)
        or parent == active and rows.any(e -> e.folder and e.path == active) {
        return workspace_entries(parent).find(e -> e.path == path and (s.hidden or not e.hidden))
    }
    .none
}

/// The workspace in front, as its governance names it: what its files are shared and kept in.
/// Never the first workspace the access reading lists, which lists only those holding grants.
fn workspace_key() -> Text {
    if let gov = workspace.access.governance { gov.workspace } else { "" }
}

/// Opens the share panel for the entry at `path`: who in the workspace it is shared with, and
/// what each of them may do with it alone.
action start_share(f: Files, path: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not workspace_place(s.here) {
        s.notice = "Only something in a workspace can be shared"
        return
    }
    if workspace_key() == "" {
        s.notice = "Sharing isn’t available on this device"
        return
    }
    s.sharing = path
}

/// Shares the entry the panel names with `being` at `role`: a viewer or a commenter reads it, an
/// editor changes it, and an empty role takes the share back. The share reaches that item alone.
action share_with(f: Files, being: Actor, role: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if s.sharing == "" {
        return
    }
    if not workspace_place(s.here) or entry_at(f, s, s.sharing) == .none {
        return
    }
    workspace.share_file(
        workspace.members,
        path: s.sharing,
        member: being,
        role: if role == "" { .none } else { .some(role) },
    )
    if role == "" {
        s.notice = "“{name_of(s.sharing)}” is no longer shared with {being.name() ?? phrase("tilolang-unnamed-member")}"
    } else {
        s.notice = "Shared “{name_of(s.sharing)}” with {being.name() ?? phrase("tilolang-unnamed-member")}"
    }
}

/// Puts the share panel away.
action close_share(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.sharing = ""
}

/// Keeps the entry at `path` on this device, so it opens with no network, or stops keeping it.
action keep_entry(f: Files, path: Text, keep: Bool) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let key = workspace_key()
    if key == "" {
        s.notice = "Sharing isn’t available on this device"
        return
    }
    device.storage.keep_file(workspace: key, path: path, keep: keep)
    if let why = device.storage.problem {
        s.notice = "Couldn’t change how “{name_of(path)}” is kept: {why}"
    } else if keep {
        s.notice = "Keeping “{name_of(path)}” offline"
    } else {
        s.notice = "Using automatic storage for “{name_of(path)}”"
    }
    device.storage.scan()
}

/// Frees this device's copy of the entry at `path`: the workspace keeps it elsewhere, and opening
/// it here fetches it again.
action free_entry(f: Files, path: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let key = workspace_key()
    if key == "" {
        return
    }
    device.storage.free_file(workspace: key, path: path)
    if let why = device.storage.problem {
        s.notice = "Couldn’t free “{name_of(path)}”: {why}"
    } else {
        s.notice = "Freeing local space for “{name_of(path)}”"
    }
    device.storage.scan()
}

/// Opens the system's History on the entry at `path`, where its earlier versions are restored:
/// the history every app's changes are kept in, never a copy of its own, narrowed to that item.
action show_history(f: Files, path: Text = "") uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let key = workspace_key()
    if not workspace_place(s.here) or key == "" {
        s.notice = "Only something in a workspace has history"
        return
    }
    session.activity(
        workspace: key,
        view: "history",
        path: if path == "" { .none } else { .some(path) },
    )
}

/// How far the transfer `t` has got, as the device records each move.
action transfer_moved(t: Transfer, j: host.Job) {
    match json.decode<TransferState>(j.detail) {
        .ok(state) => {
            t.done = state.done
            t.total = state.total
            t.current = state.current
            if state.visible {
                t.shown = true
            }
            if let placed = state.placed {
                t.placed = placed
            }
        }
        .err(_) => {}
    }
}

/// The transfer `t` ended: one that finished leaves the window and the folder is read again; one
/// that failed stays, saying why, until it is dismissed.
action transfer_ended(f: Files, t: Transfer, j: host.Job) uses files, time {
    transfer_moved(t, j)
    t.job = ""
    if j.state == .failed {
        t.failed = j.error
    }
    if let s = f.sessions.first() {
        if j.state != .failed {
            if not t.placed.is_empty() {
                s.undo = .some(UndoStep(what: "transfer", pasted: t.placed, moving: t.moving))
            }
            if t.moving {
                s.chosen = moved_paths(s.chosen, t.placed)
                if s.selected != "" {
                    s.selected = moved_path(s.selected, t.placed)
                }
                if s.previewed != "" {
                    s.previewed = moved_path(s.previewed, t.placed)
                }
            }
            s.transfers.remove(t)
        }
        read_listing(f, s.here)
    }
}

/// Starts the transfer `transfer` again, after it stopped short: what it was asked, asked once
/// more.
action retry_transfer(f: Files, transfer: Transfer) uses files, time {
    if transfer.job != "" or transfer.paths.is_empty() {
        return
    }
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.transfers.remove(transfer)
    put_into(f, transfer.paths, transfer.folder, transfer.moving)
}

/// Takes back what this window last did: brings back what a Move to Trash put away, or undoes a
/// paste. A copy's entries go to Trash again, a moved one goes back where it came from.
action undo_last(f: Files) uses files, time (icon: .undo_2, label: "Undo", key: "Ctrl+Z") {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let step = s.undo {
        s.undo = .none
        if step.what == "trash" {
            for name in step.trash {
                match File.restore(name) {
                    .ok(_) => {}
                    .err(_) => {}
                }
            }
            s.notice = "Trash undone."
        } else {
            for placed in step.pasted {
                if step.moving {
                    match File.move(placed.to, parent_of(placed.from)) {
                        .ok(_) => {}
                        .err(_) => {}
                    }
                } else {
                    match File.trash(placed.to) {
                        .ok(_) => {}
                        .err(_) => {}
                    }
                }
            }
            s.notice = "Paste undone."
        }
        read_listing(f, s.here)
    } else {
        s.notice = "Nothing to undo"
    }
}

/// Records a paste the desktop's own clipboard carried out, so the window takes it back as one
/// of its own: `receipt` answers what landed, by where each entry came from and where it stands
/// now. `device` names the device that pasted it, as the clipboard does. The same paste answered
/// twice is recorded once.
action record_clipboard_transfer(f: Files, device: Text, receipt: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    match json.decode<ClipboardReceipt>(receipt) {
        .ok(said) => {
            let key = receipt_key(said)
            if not said.placed.is_empty() and not s.recorded.contains(key) {
                s.recorded = [s.recorded, [key]].flat_map(x -> x)
                s.undo = .some(UndoStep(what: "transfer", pasted: said.placed, moving: false))
            }
        }
        .err(_) => {}
    }
    read_listing(f, s.here)
}

/// Records a restore from Trash the desktop's own clipboard carried out, so the files stand under
/// Recent and the folder shows them, as a restore the window ran itself does.
action record_trash_restore(f: Files, device: Text, receipt: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    match json.decode<ClipboardReceipt>(receipt) {
        .ok(said) => {
            let key = receipt_key(said)
            if not said.placed.is_empty() and not s.recorded.contains(key) {
                s.recorded = [s.recorded, [key]].flat_map(x -> x)
                for put in said.placed {
                    note_recent(f, name_of(put.to), put.to)
                }
            }
        }
        .err(_) => {}
    }
    read_listing(f, s.here)
}

/// Reads the folder shown again after a paste was interrupted, so what it placed stands, and
/// takes out the transfers whose device no longer runs them and that put nothing in place.
action recover_clipboard_transfers(f: Files) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let gone = s.transfers.filter(t -> t.job == "" and t.failed == "" and t.placed.is_empty())
    for t in gone {
        s.transfers.remove(t)
    }
    read_listing(f, s.here)
}

/// What names the receipt `said` for a window that records it once: the operation the clipboard
/// ran it under, else the places it put.
fn receipt_key(said: ClipboardReceipt) -> Text {
    if said.operation != "" { said.operation } else { said.placed.map(p -> p.to).join("|") }
}

/// Stops the transfer `transfer`: the entry it was on is taken away, and what it finished stays.
action stop_transfer(f: Files, transfer: Transfer) uses files, time (icon: .x) {
    require transfer.job != "" "It has already stopped"
    engine.cancel(transfer.job)
}

/// Takes a transfer that stopped short out of the window.
action dismiss_transfer(f: Files, transfer: Transfer) {
    if let s = f.sessions.first() { s.transfers.remove(transfer) }
}

/// Opens the connected cloud account `account`, reading its top, so what it holds is browsed and
/// brought over by choice rather than mounted.
action open_cloud(f: Files, account: Text, name: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.cloud = .some(Cloud(account: account, name: name))
    browse_cloud(f, "", [])
}

/// Reads what the cloud folder `folder` holds (`folder` empty for the account's top), keeping the
/// way back to it in `trail`.
action browse_cloud(f: Files, folder: Text, trail: List<CloudItem>) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let c = s.cloud {
        let ask = CloudBrowseAsk(
            account: c.account,
            folder: if folder == "" { .none } else { .some(folder) },
        )
        let answer = match engine.call("cloud-browse", json.encode(ask)) {
            .ok(text) => match json.decode<CloudListing>(text) {
                .ok(listed) => CloudRead(entries: listed.entries),
                .err(refused) => CloudRead(entries: [], error: refused),
            },
            .err(error) => CloudRead(entries: [], error: error),
        }
        s.cloud = .some(
            Cloud(
                account: c.account,
                name: c.name,
                folder: folder,
                trail: trail,
                entries: answer.entries,
                chosen: [],
                error: answer.error,
            ),
        )
    }
}

/// Goes into the cloud folder `item`, reading what it holds.
action enter_cloud(f: Files, id: Text, name: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let c = s.cloud {
        browse_cloud(f, id, c.trail + [CloudItem(key: id, name: name, folder: true)])
    }
}

/// Goes back up to the folder above the one shown in the cloud account.
action cloud_up(f: Files) uses files, time {
    require not cloud_at_top(f) "This is the top of the account"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let c = s.cloud {
        let rest = c.trail.take(c.trail.len() - 1)
        let at = if let last = rest.last() { last.key } else { "" }
        browse_cloud(f, at, rest)
    }
}

/// Whether the cloud panel shows the account's top.
fn cloud_at_top(f: Files) -> Bool {
    if let s = f.sessions.first() {
        if let c = s.cloud { c.trail.is_empty() } else { true }
    } else { true }
}

/// Chooses the cloud entry `id` to bring over, or lets it go.
action choose_cloud(f: Files, id: Text) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let c = s.cloud {
        let chosen = if c.chosen.contains(id) {
            c.chosen.filter(x -> x != id)
        } else { c.chosen + [id] }
        s.cloud = .some(
            Cloud(
                account: c.account,
                name: c.name,
                folder: c.folder,
                trail: c.trail,
                entries: c.entries,
                chosen: chosen,
                error: c.error,
            ),
        )
    }
}

/// Imports the chosen cloud entries into the folder shown, as the device's own work: each entry
/// arrives under its own name, and a name the folder holds already is kept both.
action import_cloud(f: Files) uses files, time {
    require cloud_has_chosen(f) "Choose something to import first"
    require cloud_into_local(f) "Open a folder on this computer to import into it"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let c = s.cloud {
        let what = if c.chosen.len() == 1 {
            "“{cloud_chosen_name(c)}”"
        } else { "{c.chosen.len()} items" }
        let label = "Importing {what} to “{name_of(s.here)}”"
        let t = s.transfers.insert(
            Transfer(label: label, paths: c.chosen, folder: s.here, moving: false),
        )
        let ask = CloudImportAsk(
            account: c.account,
            folder: if c.folder == "" { .none } else { .some(c.folder) },
            items: c.chosen,
            to: s.here,
        )
        match engine.start(
            "cloud-import",
            json.encode(ask),
            done: j -> transfer_ended(f, t, j),
            progress: j -> transfer_moved(t, j),
        ) {
            .err(why) => {
                s.transfers.remove(t)
                s.notice = "Couldn’t import them: {why}"
            }
            .ok(job) => {
                t.job = job
            }
        }
    }
}

/// Whether the cloud panel has an entry chosen to bring over.
fn cloud_has_chosen(f: Files) -> Bool {
    if let s = f.sessions.first() {
        if let c = s.cloud { not c.chosen.is_empty() } else { false }
    } else { false }
}

/// Whether the folder shown is one on this computer a cloud account may be imported into.
fn cloud_into_local(f: Files) -> Bool {
    if let s = f.sessions.first() {
        folder_place(s.here) and not workspace_place(s.here)
    } else { false }
}

/// Puts the cloud account away.
action close_cloud(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.cloud = .none
}

/// What the one chosen cloud entry is called.
fn cloud_chosen_name(c: Cloud) -> Text {
    if let id = c.chosen.first() {
        if let item = c.entries.find(e -> e.key == id) { item.name } else { id }
    } else { "" }
}

/// A drag or row command takes the whole selection only when it includes this path.
fn row_paths(chosen: List<Text>, path: Text) -> List<Text> {
    if chosen.contains(path) { chosen } else { [path] }
}

/// The folders a "Move to…", "Copy to…" or "Extract to…" row offers: the folders beside the
/// entries, the places the sidebar knows, and the person's favorites.
fn destinations(f: Files, s: Session) -> List<Destination> {
    let beside = if workspace_place(s.here) {
        workspace_entries(s.here)
            .filter(e -> e.folder and (s.hidden or not e.hidden))
            .map(e -> Destination(name: e.name, path: e.path))
    } else if let l = place_listing(s) {
        l.entries.filter(e -> e.folder).map(e -> Destination(name: e.name, path: e.path))
    } else { [] }
    let places = f.places
        .filter(p -> folder_place(p.path) and p.path != s.here and p.path != "/")
        .map(p -> Destination(name: p.label, path: p.path))
    let favorites = f.favorites.map(p -> Destination(name: p.place, path: p.place))
    beside + places + favorites
}

/// Sends the entries the person chose to the nearby device `nearby`, as Nearby Send offers it.
action send_nearby(f: Files, nearby: Text) uses files {
    require not acted_on(f).is_empty() "Choose a file to send first"
    let sending = acted_on(f)
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    device.send(device.nearby_send, items: sending, device: nearby)
    s.notice = ""
}

/// Sends the entry `path` to the nearby device `target`, one offer through Nearby Send: the
/// person at the other end chooses where it lands, so nothing arrives unasked.
action send_entry(f: Files, path: Text, target: NearbyDevice) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_place(path) and entry_at(f, s, path) == .none {
        return
    }
    device.send(device.nearby_send, items: [path], device: target.handle)
    s.notice = ""
}

/// Sends this entry to the nearby device `target`, as its row offers it.
action send_to(e: Entry, target: NearbyDevice) uses files (label: "Send to nearby device…") {
    send_entry(root Files, e.path, target)
}

/// Keeps the transfers this window publishes in step with Nearby Send's own reading: one row per
/// transfer, changed where it stands when it moved, taken out when Nearby Send no longer lists
/// it, so saving an offer or asking how far it got is an action of the row.
agents action sync_nearby(f: Files) {
    let reachable = device.nearby_send.devices.filter(d -> d.reachable)
    for held in f.devices.map(d -> d) {
        if not reachable.any(d -> d.handle == held.handle) { f.devices.remove(held) }
    }
    for d in reachable {
        if let held = f.devices.find(h -> h.handle == d.handle) {
            if held.name != d.name {
                held.name = d.name
            }
        } else {
            f.devices.insert(NearbyDevice(name: d.name, handle: d.handle))
        }
    }
    let folders = device.nearby_send.destinations
    for held in f.destinations.map(d -> d) {
        if not folders.any(d -> d.handle == held.handle) { f.destinations.remove(held) }
    }
    for d in folders {
        if let held = f.destinations.find(h -> h.handle == d.handle) {
            if held.name != d.name {
                held.name = d.name
            }
        } else {
            f.destinations.insert(NearbyDestination(name: d.name, handle: d.handle))
        }
    }
    let listed = device.nearby_send.transfers
    for held in f.nearby.map(t -> t) {
        if not listed.any(s -> s.handle == held.handle) { f.nearby.remove(held) }
    }
    for s in listed {
        let state = nearby_state_text(s.state)
        if let held = f.nearby.find(t -> t.handle == s.handle) {
            if held.name != s.name {
                held.name = s.name
            }
            if held.state != state {
                held.state = state
            }
            if held.progress != s.progress {
                held.progress = s.progress
            }
            if held.incoming != s.incoming {
                held.incoming = s.incoming
            }
            if held.peer != s.peer {
                held.peer = s.peer
            }
            if held.destination != s.destination {
                held.destination = s.destination
            }
        } else {
            f.nearby.insert(
                NearbyTransfer(
                    handle: s.handle,
                    name: s.name,
                    state: state,
                    progress: s.progress,
                    incoming: s.incoming,
                    peer: s.peer,
                    destination: s.destination,
                ),
            )
        }
    }
}

/// Where a nearby transfer stands, in the words its row reads.
fn nearby_state_text(state: device.TransferState) -> Text {
    match state {
        .offered => "offered",
        .sending => "sending",
        .done => "done",
        .declined => "declined",
        .failed => "failed",
    }
}

/// Saves the file the nearby device `t` offers in the folder `destination`: the person receiving
/// it chooses where it lands, and nothing arrives unasked.
action accept_nearby(t: NearbyTransfer, destination: NearbyDestination) uses files {
    require t.incoming "This transfer is not coming here."
    device.accept(device.nearby_send, transfer: t.handle, destination: destination.handle)
}

/// Turns down the file the nearby device `t` offers, and the bytes kept for it.
action decline_nearby(t: NearbyTransfer) uses files (icon: .x, label: "Decline") {
    require t.incoming "This transfer is not coming here."
    device.decline(device.nearby_send, transfer: t.handle)
}

/// Stops the transfer `t`, sent or received: what landed stays, what was moving stops.
action cancel_nearby(t: NearbyTransfer) uses files (icon: .x) {
    device.cancel(device.nearby_send, transfer: t.handle)
}

/// Offers the transfer `t` again when it stopped short.
action retry_nearby(t: NearbyTransfer) uses files (icon: .refresh) {
    device.retry_transfer(device.nearby_send, transfer: t.handle)
}

/// Where the transfer `t` stands and how much of it landed, as Nearby Send reports it.
action status(t: NearbyTransfer) -> Text {
    if t.state == "failed" {
        "failed"
    } else if t.state == "done" { "done" } else { "{t.state} {t.progress}%" }
}

/// Dismisses what the window last said went wrong.
action dismiss_notice(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.notice = ""
}

/// Reads the place shown again, so what changed on the disk shows.
action refresh(f: Files) uses files, time (icon: .refresh, key: "Ctrl+R") {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    read_listing(f, s.here)
}

/// Sorts the folder shown by `by`, the way `ascending` says.
action sort_by(f: Files, by: SortBy) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.sort = by
    arrange(f)
}

/// Sorts the folder shown oldest or smallest first, or the other way.
action ascending(f: Files, first: Bool) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.ascending = first
    arrange(f)
}

/// Arranges the folder shown in the order the window sorts it: folders above files, each by the
/// field the person chose, so the window draws what was arranged rather than ordering the whole
/// folder itself.
action arrange(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if let l = place_listing(s) { hold_entries(l, f, "arrange") }
}

/// Draws the folder as a grid of cards, or as rows.
action show_grid(f: Files, grid: Bool) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.grid = grid
    if grid {
        s.columns = false
    }
}

/// Draws the folder as Miller columns (parent, current, and selected preview).
action show_columns(f: Files, columns: Bool) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.columns = columns
    if columns {
        s.grid = false
    }
}

/// Draws the folder the way the segment at place `i` says: the list at 0, the grid at 1, columns at 2.
action choose_view(f: Files, i: Int) {
    if i == 2 {
        show_columns(f, true)
    } else {
        show_columns(f, false)
        show_grid(f, i == 1)
    }
}

/// Shows or hides the names that start with a dot. A folder of this device is read again, since
/// what it holds is the entries the window shows; the workspace's own folder answers as it draws.
action toggle_hidden(f: Files, hidden: Bool) uses files, time (
    icon: .eye,
    label: "Show hidden files",
) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.hidden = hidden
    if s.here != "recent"
        and s.here != "applications"
        and s.here != "shared"
        and not workspace_place(s.here) {
        read_listing(f, s.here)
    }
}

/// Draws the entries at `step`: 0 smaller, 1 regular, 2 larger, as the two keys step it.
action set_zoom(f: Files, step: Int) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.zoom = step.max(0).min(2)
}

/// Draws the entries one step larger.
action zoom_in(f: Files) {
    if let s = f.sessions.first() { set_zoom(f, s.zoom + 1) }
}

/// Draws the entries one step smaller.
action zoom_out(f: Files) {
    if let s = f.sessions.first() { set_zoom(f, s.zoom - 1) }
}

/// Draws the entries at their regular size again, whatever step they were at.
action zoom_reset(f: Files) (icon: .maximize, label: "Actual size") {
    set_zoom(f, 1)
}

/// Opens the entry `e`: a folder in this window, a file in the app that opens its kind.
///
/// A file of the workspace's tree is named by its path there, as the workspace's reading of its
/// folder lists it, and the shell opens it from the workspace's tree by that path. The disk is
/// asked only for what the person picked on this device.
action open_entry(f: Files, path: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let found = if folder_place(s.here) and workspace_place(path) {
        entry_at(f, s, path)
    } else {
        match entry_of(path) {
            .ok(entry) => entry,
            .err(why) => {
                s.notice = "Couldn’t open “{name_of(path)}”: {why}"
                return
            }
        }
    }
    if let e = found {
        if e.folder {
            go(f, e.path)
        } else if is_archive(e.name) {
            s.notice = "“{e.name}” is an archive: extract it to read what it holds"
        } else {
            match File.open(e.path) {
                .ok => { note_recent(f, e.name, e.path) }
                .err(why) => {
                    s.notice = "Nothing here opens “{e.name}”: {why}"
                }
            }
        }
    }
}

/// Finds the apps that open the entry at `path`, for the person to choose one.
action find_openers(f: Files, path: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    match tool.document_apps(path) {
        .ok(apps) => {
            s.openers = apps
            s.opening = path
        }
        .err(why) => {
            s.notice = "Couldn’t see which apps open “{name_of(path)}”: {why}"
        }
    }
}

/// Opens the entry the person asked to open with in `chosen`, one of the apps offered.
action open_with(f: Files, chosen: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if s.opening == "" {
        return
    }
    if workspace_place(s.opening) and entry_at(f, s, s.opening) == .none {
        return
    }
    match tool.open_with(s.opening, chosen) {
        .ok => {
            s.opening = ""
            s.openers = []
        }
        .err(why) => {
            s.notice = "Couldn’t open it: {why}"
        }
    }
}

/// Puts away the apps offered for the entry the person asked to open with.
action close_openers(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.opening = ""
    s.openers = []
}

/// Finds the saved shortcuts that run on a file, as the action catalogue offers them.
action find_runners(f: Files, path: Text) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.running = path
    for old in s.runners {
        s.runners.remove(old)
    }
    match try actions.catalogue(query: .some("file"), app: .none) {
        .err(why) => {
            s.notice = "Couldn’t see the shortcuts that run on a file: {why}"
        }
        .ok(found) => {
            for offer in found.offers {
                if let file = offer.params.find(p -> p.takes == "file") {
                    s.runners.insert(
                        Runner(label: offer.label, address: offer.address, argument: file.name),
                    )
                }
            }
        }
    }
}

/// Runs the shortcut `label` at `address` on the file the person chose, as `argument` names it;
/// the system records the run in history and takes its steps back together.
action run_shortcut(f: Files, label: Text, address: Text, argument: Text) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let path = s.running
    s.running = ""
    if path == "" {
        return
    }
    if workspace_place(path) and entry_at(f, s, path) == .none {
        return
    }
    match json.parse("\{" + json.encode(argument) + ":" + json.encode(path) + "\}") {
        .err(why) => {
            s.notice = "Couldn’t start “{label}”: {why}"
        }
        .ok(value) => {
            match try actions.call(address: address, arguments: value) {
                .err(why) => {
                    s.notice = "“{label}” didn’t run: {why}"
                }
                .ok(answer) => {
                    if answer.status == .running {
                        s.notice = "Running “{label}” on “{name_of(path)}”"
                    } else if answer.status == .failed {
                        let why = answer.failure ?? "it was refused"
                        s.notice = "“{label}” didn’t run: {why}"
                    } else {
                        s.notice = "Ran “{label}” on “{name_of(path)}”"
                    }
                }
            }
        }
    }
}

/// Puts away the shortcuts offered for a file.
action close_runners(f: Files) {
    if let s = f.sessions.first() {
        s.running = ""
    }
}

/// Opens the system's keyboard reference: every key the desktop answers, with the chords the
/// person's settings give them. Files answers none of its own, so the window shows the one
/// reference the whole desktop shares.
action keyboard_shortcuts(f: Files) (icon: .command, label: "Keyboard shortcuts", key: "Ctrl+/") {
    session.shortcut(action: "shortcut-help")
}

/// Opens a terminal in the folder at `folder`.
action open_terminal(f: Files, folder: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    match tool.terminal(folder) {
        .ok => {}
        .err(why) => {
            s.notice = "Couldn’t open a terminal here: {why}"
        }
    }
}

/// Packs the entry at `path` into a new archive beside it, named after it: `zip` picks a ZIP,
/// and TAR.ZST otherwise.
action compress_entry(f: Files, path: Text, zip: Bool) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let ext = if zip { ".zip" } else { ".tar.zst" }
    if workspace_place(path) {
        let named = free_name(f, parent_of(path), name_of(path) + ext)
        let why = change_tree(
            f,
            "compress",
            TreeAsk(folder: parent_of(path), entries: [name_of(path)], name: named),
        )
        if why != "" {
            s.notice = "Couldn’t compress “{name_of(path)}”: {why}"
        }
        return
    }
    let to = join(parent_of(path), name_of(path) + ext)
    match File.compress([path], to) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t compress “{name_of(path)}”: {why}"
        }
    }
}

/// Extracts the archive at `path` into a new folder beside it, named after it.
action extract_entry(f: Files, path: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_place(path) {
        let to = join(parent_of(path), free_name(f, parent_of(path), stem_of(name_of(path))))
        let why = change_tree(
            f,
            "extract",
            TreeAsk(folder: parent_of(path), entry: name_of(path), to: to),
        )
        if why != "" {
            s.notice = "Couldn’t extract “{name_of(path)}”: {why}"
        }
        return
    }
    let to = join(parent_of(path), stem_of(name_of(path)))
    match File.extract(path, to) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t extract “{name_of(path)}”: {why}"
        }
    }
}

/// A press on the entry at `path`: a folder opens as a person presses it once, and a file is
/// read into the inspector beside the list.
action touch_entry(f: Files, path: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let found = if folder_place(s.here) and workspace_place(path) {
        entry_at(f, s, path)
    } else {
        match entry_of(path) {
            .ok(entry) => entry,
            .err(_) => .none,
        }
    }
    if let e = found {
        s.selected = path
        if e.folder {
            go(f, e.path)
        } else {
            s.chosen = [e.path]
            inspect(f, e.path)
        }
    }
}

/// The entries the list reports as chosen, in the order they stand there.
action choose(f: Files, paths: List<Text>) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.chosen = paths
    s.selected = paths.last() ?? ""
    if let last = paths.last() {
        inspect(f, last)
        if s.columns and not workspace_place(last) and not s.listings.any(l -> l.path == last) {
            if let entry = place_entry(f, last) {
                if entry.folder { read_listing(f, last) }
            }
        }
    }
}

/// Chooses every entry the folder shown places: what a press on "Select all" does.
action select_all(f: Files) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_place(s.here) {
        s.chosen = visible_entries(s).map(e -> e.path)
        s.selected = s.chosen.last() ?? ""
    } else if let l = place_listing(s) {
        s.chosen = l.entries.filter(e -> not e.hidden or s.hidden).map(e -> e.path)
        s.selected = s.chosen.last() ?? ""
    }
}

/// Chooses nothing.
action clear_selection(f: Files) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.chosen = []
    s.selected = ""
}

/// The entry at `path` in the folder shown, when that is the place it lists.
fn place_entry(f: Files, path: Text) -> Option<Entry> {
    if let s = f.sessions.first() {
        if let l = place_listing(s) { l.entries.find(e -> e.path == path) } else { .none }
    } else { .none }
}

/// Resolve the choice against the rows in display order, even before sync_tree runs.
fn selected_rows(s: Session, entries: List<Entry>) -> List<Entry> {
    let paths = s.chosen
    if paths.len() <= 1 {
        let path = paths.first() ?? s.selected
        if path == "" { [] } else if let e = entries.find(e -> e.path == path) { [e] } else { [] }
    } else {
        entries.filter(e -> paths.contains(e.path))
    }
}

/// Keep the active row if it survived, otherwise use the last remaining row.
fn active_path(s: Session, paths: List<Text>) -> Text {
    if paths.contains(s.selected) { s.selected } else { paths.last() ?? "" }
}

/// The entries an action runs on: what the person chose, or the one the inspector shows when the
/// list holds no selection of its own.
fn acted_on(f: Files) -> List<Text> {
    if let s = f.sessions.first() {
        if workspace_place(s.here) {
            selected_rows(s, visible_entries(s)).map(e -> e.path)
        } else if not s.chosen.is_empty() {
            s.chosen
        } else if s.selected != "" { [s.selected] } else { [] }
    } else { [] }
}

/// Notes that the file `path` was opened, so it stands under Recent.
action note_recent(f: Files, name: Text, path: Text) uses time {
    if f.recent.any(r -> r.path == path) {
        if let held = f.recent.find(r -> r.path == path) {
            held.opened = now
            held.name = name
        }
    } else {
        f.recent.insert(Recent(name: name, path: path, opened: now))
    }
    if f.recent.len() > 60 {
        if let oldest = f.recent.sort_by(r -> r.opened).first() { f.recent.remove(oldest) }
    }
}

/// Looks again at each file this window opened lately, so Recent says which are gone rather than
/// opening nothing when pressed.
action check_recent(f: Files) uses files {
    for r in f.recent {
        match entry_of(r.path) {
            .ok(found) => {
                r.gone = found == .none
            }
            .err(_) => {
                r.gone = true
            }
        }
    }
}

/// Opens the folder that holds the recent file at `path`, with the file chosen there.
action show_containing(f: Files, path: Text) uses files, time {
    show(f, path)
}

/// Takes the file at `path` out of Recent.
action forget_recent(f: Files, path: Text) {
    if let held = f.recent.find(r -> r.path == path) { f.recent.remove(held) }
}

/// Changes the workspace's tree with its own `verb`, as `ask` says, decided by the workspace's
/// grants for Files: `""` once the tree took it, else the words it was refused with. The window
/// follows the tree, so nothing is read again here.
action change_tree(f: Files, verb: Text, ask: TreeAsk) -> Text {
    match json.parse(json.encode(ask)) {
        .err(why) => why,
        .ok(arguments) => match try_call("files", verb, arguments) {
            .ok(answer) => {
                if verb == "move" or verb == "rename" or verb == "trash" {
                    match json.decode<TreeAnswer>(json.encode(answer)) {
                        .err(_) => {}
                        .ok(touched) => {
                            let moved = touched.entries.map(
                                e -> Placed(from: e.from ?? "", to: e.to ?? ""),
                            )
                            let s = f.sessions.first() ?? f.sessions.insert(Session())
                            s.chosen = moved_paths(s.chosen, moved)
                            if s.selected != "" {
                                s.selected = moved_path(s.selected, moved)
                            }
                            if s.previewed != "" {
                                s.previewed = moved_path(s.previewed, moved)
                            }
                        }
                    }
                }
                ""
            }
            .err(why) => why,
        },
    }
}

/// Where `path` stands after `moved` touched it: where the entry it named is now, or empty when
/// the entry went to the trash. `path` itself when none of `moved` names it.
fn moved_path(path: Text, moved: List<Placed>) -> Text {
    for entry in moved {
        if path == entry.from {
            return entry.to
        }
    }
    path
}

/// The paths `paths` stand at after `moved` touched them: each entry it named follows where it is
/// now, and one that went to the trash is dropped. A choice that still named the path an entry
/// left would make the next press act on nothing.
fn moved_paths(paths: List<Text>, moved: List<Placed>) -> List<Text> {
    paths.map(path -> moved_path(path, moved)).filter(path -> path != "")
}

/// The entry at `path`, or none when nothing is there: what the disk says of a path on this
/// device, and what the workspace's reading of the folder that holds it lists for a path in its
/// tree. Every action that reads an entry asks this, so a file of the workspace's tree is never
/// looked for on the device. A path in the tree that reading does not list yet is taken as the
/// file it names, which the tree itself answers for when it is opened.
action entry_of(path: Text) -> Result<Option<Entry>, Text> uses files {
    if workspace_place(path) {
        let listed = workspace_entries(parent_of(path)).find(e -> e.path == path)
        return .ok(.some(listed ?? Entry(name: name_of(path), path: path)))
    }
    match File.stat(path) {
        .ok(found) => {
            if let e = found {
                .ok(.some(Entry(name: e.name, path: e.path, folder: e.folder, size: e.size)))
            } else { .ok(.none) }
        }
        .err(why) => .err(why),
    }
}

// Availability is shared by the window and the commands the shell adds to its bar.
// A place can be a folder without a current reading of its contents.
fn destination_ready(f: Files) -> Bool {
    if let s = f.sessions.first() {
        if not folder_place(s.here) {
            return false
        }
        if workspace_place(s.here) {
            if let folder = workspace_folder(s.here) {
                return folder.error == ""
            }
        } else if let l = place_listing(s) {
            return l.read and l.error == ""
        }
    }
    false
}

/// Makes a folder named `name` in the place shown.
action new_folder(f: Files, name: Text = "New folder") uses files, time (icon: .folder_plus) {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) {
        s.notice = "Open a folder to make a folder in it"
        return
    }
    let named = if name.trim() == "" { "New folder" } else { name.trim() }
    if named.contains("/") {
        s.notice = "A name cannot hold a slash"
        return
    }
    if workspace_place(s.here) {
        let why = change_tree(f, "new-folder", TreeAsk(parent: s.here, name: named))
        if why != "" {
            s.notice = "Couldn’t make the folder: {why}"
        }
        return
    }
    match File.stat(join(s.here, named)) {
        .ok(found) => {
            if found != .none {
                s.notice = "“{named}” is already here"
                return
            }
        }
        .err(_) => {}
    }
    match File.mkdir(join(s.here, named)) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t make the folder: {why}"
        }
    }
}

/// Reads the person's `~/Templates`, so naming a new file can offer them.
action start_new_file(f: Files) uses files {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    match File.list("~/Templates") {
        .ok(found) => {
            s.templates = found.filter(e -> not e.folder and not e.hidden).map(e -> e.name)
        }
        .err(_) => {
            s.templates = []
        }
    }
}

/// Copies the template `template` into the place shown under `typed`'s name, or the template's.
action new_from_template(f: Files, template: Text, typed: Text) uses files, time {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) {
        s.notice = "Open a folder to make a file in it"
        return
    }
    let named = if typed.trim() == "" { template } else { typed.trim() }
    if named.contains("/") {
        s.notice = "A name cannot hold a slash"
        return
    }
    match File.read(join("~/Templates", template)) {
        .ok(bytes) => {
            if workspace_place(s.here) {
                let made = File.of_bytes(named, bytes)
                let ask = TreeAsk(folder: s.here, name: named, content: .some(content_of(made)))
                let why = change_tree(f, "write-file", ask)
                if why != "" {
                    s.notice = "Couldn’t make the file: {why}"
                }
                return
            }
            match File.write(join(s.here, named), bytes) {
                .ok(_) => {
                    read_listing(f, s.here)
                    note_recent(f, named, join(s.here, named))
                }
                .err(why) => {
                    s.notice = "Couldn’t make the file: {why}"
                }
            }
        }
        .err(why) => {
            s.notice = "Couldn’t read the template: {why}"
        }
    }
}

/// Makes a starter file from a built-in template (`markdown`, `text`, `csv`, `json`, `html`)
/// under a non-colliding name in the current folder.
action new_starter_file(f: Files, kind: Text) uses files, time (icon: .file_plus) {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) {
        s.notice = "Open a folder to make a file in it"
        return
    }
    let base = if kind == "markdown" {
        "Untitled.md"
    } else if kind == "csv" {
        "Table.csv"
    } else if kind == "json" {
        "data.json"
    } else if kind == "html" { "index.html" } else { "Notes.txt" }
    let body = if kind == "markdown" {
        "# Untitled\n\n"
    } else if kind == "csv" {
        "Name,Value,Notes\n"
    } else if kind == "json" {
        "[\n]\n"
    } else if kind == "html" {
        "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>Untitled</title>\n</head>\n<body>\n  <h1>Untitled</h1>\n</body>\n</html>\n"
    } else { "" }
    let named = free_name(f, s.here, base)
    if workspace_place(s.here) {
        let why = change_tree(
            f,
            "write-file",
            TreeAsk(folder: s.here, name: named, text: .some(body)),
        )
        if why != "" {
            s.notice = "Couldn’t make the file: {why}"
        }
        return
    }
    match File.write(join(s.here, named), Bytes.from_text(body)) {
        .ok(_) => {
            read_listing(f, s.here)
            note_recent(f, named, join(s.here, named))
        }
        .err(why) => {
            s.notice = "Couldn’t make the file: {why}"
        }
    }
}

/// Makes a text file named `name` in the place shown, for the person to fill.
action new_file(f: Files, name: Text = "New file.txt") uses files, time (icon: .file_plus) {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) {
        s.notice = "Open a folder to make a file in it"
        return
    }
    let named = if name.trim() == "" { "New file.txt" } else { name.trim() }
    if named.contains("/") {
        s.notice = "A name cannot hold a slash"
        return
    }
    // The workspace's tree writes the file itself, and refuses a name its folder holds.
    if workspace_place(s.here) {
        let why = change_tree(
            f,
            "write-file",
            TreeAsk(folder: s.here, name: named, text: .some("")),
        )
        if why != "" {
            s.notice = "Couldn’t make the file: {why}"
        }
        return
    }
    match File.stat(join(s.here, named)) {
        .ok(found) => {
            if found != .none {
                s.notice = "“{named}” is already here"
                return
            }
        }
        .err(_) => {}
    }
    match File.write(join(s.here, named), Bytes.from_base64("")) {
        .ok(_) => {
            read_listing(f, s.here)
            note_recent(f, named, join(s.here, named))
        }
        .err(why) => {
            s.notice = "Couldn’t make the file: {why}"
        }
    }
}

/// Writes the files a person dropped on the window into the folder shown, each under its own
/// name; a name the folder already holds is kept both, so nothing is replaced.
action import_dropped(f: Files, files: List<File>) uses files, time {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) {
        s.notice = "Open a folder to drop files into it"
        return
    }
    for file in files {
        let name = free_name(f, s.here, file.name)
        if workspace_place(s.here) {
            let ask = TreeAsk(folder: s.here, name: name, content: .some(content_of(file)))
            let why = change_tree(f, "write-file", ask)
            if why != "" {
                s.notice = "Couldn’t copy “{file.name}”: {why}"
            }
        } else {
            match file.bytes() {
                .ok(bytes) => {
                    match File.write(join(s.here, name), bytes) {
                        .ok(_) => {}
                        .err(why) => {
                            s.notice = "Couldn’t copy “{file.name}”: {why}"
                        }
                    }
                }
                .err(why) => {
                    s.notice = "Couldn’t read “{file.name}”: {why}"
                }
            }
        }
    }
    read_listing(f, s.here)
}

/// Opens the drive `drive` and goes to where it is open, so a removable disk is a place like any
/// other folder. A drive that still has to open shows as such until the device says where it is.
action open_drive(f: Files, drive_id: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let found = device.drives.drives.find(d -> d.id == drive_id)
    if let drive = found {
        if let at = drive.mounted {
            go(f, at.path)
        } else {
            device.mount(
                device.drives,
                drive: drive.id,
                safely: drive.preselect == .open_safely,
                remember: false,
            )
            s.notice = "Opening “{drive.label}”…"
        }
    }
}

/// Opens the folder the person picked on this device: what the system's chooser asks, and the
/// reference it answers is a place in the sidebar from then on, read where the device keeps it.
action open_picked_folder(f: Files, folder: Text) uses files, time {
    if folder == "" {
        return
    }
    if f.places.find(p -> p.path == folder) == .none {
        f.places.insert(Place(label: name_of(folder), path: folder, group: "This computer"))
    }
    go(f, folder)
}

/// Renames the entry at `path` to `name` in its own folder.
action rename_entry(f: Files, path: Text, name: Text) uses files, time (icon: .pencil) {
    require name.trim() != "" "A name cannot be empty"
    require not name.trim().contains("/") "A name cannot hold a slash"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_place(path) {
        if name.trim() != name_of(path) {
            let ask = TreeAsk(folder: parent_of(path), entry: name_of(path), name: name.trim())
            let why = change_tree(f, "rename", ask)
            if why != "" {
                s.notice = "Couldn’t rename it: {why}"
            }
        }
        return
    }
    if name.trim() != name_of(path) {
        match File.stat(join(parent_of(path), name.trim())) {
            .ok(found) => {
                if found != .none {
                    s.notice = "“{name.trim()}” is already here"
                    return
                }
            }
            .err(_) => {}
        }
    }
    match File.rename(path, name.trim()) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t rename it: {why}"
        }
    }
}

/// Moves the entries at `paths` to the trash: the workspace's own for entries of its tree, which
/// keeps them to restore, and this device's for its files.
action trash_entries(f: Files, paths: List<Text>) uses files, time (
    icon: .trash_2,
    label: "Move to Trash",
    key: "Delete",
) {
    require not paths.is_empty() "Select files first"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if paths.any(p -> workspace_place(p)) {
        let why = change_tree(f, "trash", TreeAsk(entries: paths))
        if why != "" {
            s.notice = "Couldn’t move them to Trash: {why}"
        }
        return
    }
    let gone: List<Text> = []
    for path in paths {
        match File.trash(path) {
            .ok(entry) => {
                gone = gone + [entry.name]
            }
            .err(why) => {
                s.notice = "Couldn’t move “{name_of(path)}” to Trash: {why}"
            }
        }
    }
    if not gone.is_empty() {
        s.undo = .some(UndoStep(what: "trash", trash: gone))
    }
    read_listing(f, s.here)
}

/// Restores the trashed entry `name` to where it came from: an entry of the workspace's trash, by
/// its key or its name, goes back into the workspace's tree, and one of this device's to its disk.
action restore_entry(f: Files, name: Text) uses files, time (
    icon: .arrow_up_from_line,
    label: "Restore",
) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_trash().any(e -> e.path == name or e.name == name) {
        let why = change_tree(f, "restore", TreeAsk(entries: [name]))
        if why != "" {
            s.notice = "Couldn’t restore it: {why}"
        }
        return
    }
    match File.restore(name) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t restore it: {why}"
        }
    }
}

/// Removes the entry at `path` for good.
/// An entry of the workspace's trash, named by its key, leaves the workspace's tree.
destructive action delete_permanently(f: Files, path: Text) uses files (
    icon: .trash,
    label: "Delete permanently",
) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if workspace_place(path) {
        let why = change_tree(f, "purge", TreeAsk(entries: [path]))
        if why != "" {
            s.notice = "Couldn’t delete it: {why}"
        }
        return
    }
    match File.remove(path) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t delete it: {why}"
        }
    }
}

/// Empties the workspace's trash and this device's for good.
/// This device's entries go with the receipts that would put them back; the person is asked
/// first every time.
destructive action empty_trash(f: Files) uses files, time (icon: .trash, label: "Empty Trash") {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not workspace_trash().is_empty() {
        let why = change_tree(f, "purge", TreeAsk(entries: [], all: true))
        if why != "" {
            s.notice = "Couldn’t empty Trash: {why}"
            return
        }
    }
    match engine.call("empty-trash", "") {
        .ok(_) => {}
        .err(why) => {
            s.notice = "Couldn’t empty Trash: {why}"
        }
    }
    read_listing(f, s.here)
}

/// Remembers the entries at `paths` as what a paste copies; `cut` makes it a move.
action carry(f: Files, paths: List<Text>, cut: Bool) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.carrying = paths
    s.cutting = cut
}

/// Remembers the entries the person chose as what a paste copies.
action carry_selection(f: Files, cut: Bool) {
    carry(f, acted_on(f), cut)
}

/// Copies the entries the person chose: what a paste puts in another folder, leaving them where
/// they are.
action copy(f: Files) (icon: .copy, label: "Copy", key: "Ctrl+C") {
    carry_selection(f, false)
}

/// Cuts the entries the person chose: what a paste moves.
action cut(f: Files) (icon: .scissors, label: "Cut", key: "Ctrl+X") {
    carry_selection(f, true)
}

/// What this window carries from its last copy or cut: the entries it took, by their paths, and
/// whether a paste moves them.
action clipboard_status(f: Files) -> Text {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    json.encode(Carried(paths: s.carrying, cut: s.cutting))
}

/// The entries the person chose, by their paths, in the order the folder shows them: what the
/// inspector reads, and what an agent asks before it acts on them.
action selected_entries(f: Files) -> List<Text> {
    acted_on(f)
}

/// Packs the entries the person chose into one archive beside them: `zip` picks a ZIP, and TAR.ZST
/// otherwise. The archive is named after the entry alone, or after its folder when several go in.
action compress_selection(f: Files, zip: Bool) uses files, time {
    require not acted_on(f).is_empty() "Select files first"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let paths = acted_on(f)
    let ext = if zip { ".zip" } else { ".tar.zst" }
    let named = if paths.len() == 1 { name_of(paths.at(0) ?? "") } else { name_of(s.here) }
    let to = free_name(f, parent_of(paths.at(0) ?? s.here), named + ext)
    let folder = parent_of(paths.at(0) ?? s.here)
    if paths.all(p -> workspace_place(p)) {
        let why = change_tree(
            f,
            "compress",
            TreeAsk(folder: folder, entries: paths.map(p -> name_of(p)), name: to),
        )
        if why != "" {
            s.notice = "Couldn’t compress them: {why}"
        }
        return
    }
    match File.compress(paths, join(folder, to)) {
        .ok(_) => { read_listing(f, s.here) }
        .err(why) => {
            s.notice = "Couldn’t compress them: {why}"
        }
    }
}

/// Pastes what the person carries into the place shown, as the device's own work that says how
/// far it has got. A name the folder already holds is kept both: what arrives lands as
/// “name (2)”, so nothing is overwritten.
action paste(f: Files) uses files, time (icon: .clipboard_paste, label: "Paste", key: "Ctrl+V") {
    applies destination_ready(f) "Open an available folder"
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    if not folder_place(s.here) or s.carrying.is_empty() {
        s.notice = if s.carrying.is_empty() {
            "Nothing has been copied or cut"
        } else { "Open a folder to paste into it" }
        return
    }
    let moving = s.cutting
    // A cut entry already here has nowhere to go.
    let going = s.carrying.filter(path -> not moving or parent_of(path) != s.here)
    if not going.is_empty() { put_into(f, going, s.here, moving) }
    if moving {
        s.carrying = []
        s.cutting = false
    }
}

/// A name `folder` does not hold yet, for an entry that would land as `name`: the name itself, or
/// “name (2)”, “name (3)” before the extension, so a paste or a drop never replaces a file.
action free_name(f: Files, folder: Text, name: Text) -> Text uses files {
    let held = names_in(folder)
    if not held.contains(name) {
        return name
    }
    let parts = name.split(".")
    let stem = if parts.len() < 2 { name } else { parts.take(parts.len() - 1).join(".") }
    let ext = if parts.len() < 2 { "" } else { "." + (parts.last() ?? "") }
    let numbers = held.map((e, i) -> i + 2)
    let asked = numbers.map(i -> "{stem} ({i}){ext}")
    asked.find(c -> not held.contains(c)) ?? "{stem} (copy){ext}"
}

/// The reference the workspace names what `file` holds by: what the tree's `write-file` takes.
fn content_of(file: File) -> Text {
    "tilo.content:" + file.url.replace("tilo-blob://", "")
}

/// A row command can arrive after its row has left the folder.
fn row_targets(f: Files, path: Text) -> List<Text> {
    if let s = f.sessions.first() {
        if workspace_place(s.here) {
            let rows = visible_entries(s)
            if not rows.any(e -> e.path == path) {
                return []
            }
            return row_paths(selected_rows(s, rows).map(e -> e.path), path)
        }
    }
    row_paths(acted_on(f), path)
}

/// A key pressed on the row `focused`: what Files does with a copy, a cut or a delete over the
/// entries the person chose, or over that row when it is not among them.
action key_on(f: Files, focused: Text, key: Text) uses files, time {
    let chosen = row_targets(f, focused)
    if chosen.is_empty() {
        return
    }
    if key == "Ctrl+C" {
        carry(f, chosen, false)
    } else if key == "Ctrl+X" {
        carry(f, chosen, true)
    } else if key == "Delete" { trash_entries(f, chosen) }
}

/// Remembers what a copy from the row at `path` takes: the entries the person chose when that row
/// is one of them, and the row alone otherwise.
action carry_row(f: Files, path: Text, cut: Bool) {
    let paths = row_targets(f, path)
    if not paths.is_empty() { carry(f, paths, cut) }
}

/// Moves to Trash what a delete from the row at `path` takes: the entries the person chose when
/// that row is one of them, and the row alone otherwise.
action trash_row(f: Files, path: Text) uses files, time {
    let paths = row_targets(f, path)
    if not paths.is_empty() { trash_entries(f, paths) }
}

/// Marks the place `place` in the sidebar, standing `at` among the favorites, or last when `at`
/// is negative.
action add_favorite(f: Files, place: Text, at: Int = -1) (icon: .star, label: "Add to Favorites") {
    require not f.favorites.any(x -> x.place == place) "It already stands in Favorites"
    let mark = f.favorites.insert(Favorite(place: place))
    if at >= 0 { f.favorites.move(mark, to: at) }
}

/// Takes the place `place` out of the sidebar's favorites.
action remove_favorite(f: Files, place: Text) (icon: .star_off, label: "Remove from Favorites") {
    if let favorite = f.favorites.find(x -> x.place == place) { f.favorites.remove(favorite) }
}

/// Takes the folder shown out of the sidebar's favorites.
action remove_current_favorite(f: Files) (
    icon: .star_off,
    label: "Remove this folder from Favorites",
) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    remove_favorite(f, s.here)
}

/// Moves the favorite `source` to stand before the favorite `target`, or after it when `before`
/// is false, as dragging it up or down the sidebar's favorites does.
action move_favorite(f: Files, source: Text, target: Text, before: Bool) (
    icon: .arrow_up_down,
    label: "Move favorite",
) {
    let from = f.favorites.find(x -> x.place == source)
    let over = f.favorites.find(x -> x.place == target)
    if let a = from {
        if let b = over {
            if a != b {
                if before { f.favorites.move(a, before: b) } else { f.favorites.move(a, after: b) }
            }
        }
    }
}

/// Reads what the chosen entry is, so the inspector says its size, its kind and its path, and
/// shows a picture file's picture or a text file's first words.
action inspect(f: Files, path: Text) uses files {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    s.previewed = path
    s.preview = .none
    s.words = ""
    s.facts = .none
    s.table = .none
    let found = match entry_of(path) {
        .ok(entry) => entry,
        .err(_) => .none,
    }
    if let e = found {
        if e.folder {
            return
        }
        if workspace_place(e.path) {
            // The inspector shows what the workspace's reading lists of it; its bytes are the
            // app's that opens it.
            return
        }
        // Read through the same grant as File.read, even for a very large table.
        // Keep the first complete records as literal cells. No formula is run.
        if is_table(e.name) {
            match File.table_preview(e.path) {
                .ok(json_text) => match json.decode<TableSample>(json_text) {
                    .ok(sample) => {
                        if sample.rows > 0 {
                            s.table = .some(sample)
                            return
                        }
                    }
                    .err(_) => {}
                },
                .err(_) => {}
            }
        }
        match engine.call("facts", e.path) {
            .ok(text) => match json.decode<FileFacts>(text) {
                .ok(facts) => {
                    s.facts = .some(facts)
                }
                .err(_) => {}
            },
            .err(_) => {}
        }
        if is_picture(e.name) and e.size < 20000000 {
            match File.read(e.path) {
                .ok(bytes) => {
                    s.preview = .some(File.of_bytes(e.name, bytes))
                }
                .err(_) => {}
            }
        } else if is_text(e.name) and e.size < 1000000 {
            match File.read(e.path) {
                .ok(bytes) => {
                    let text = bytes.text()
                    s.words = text.slice(0, text.len().min(4000))
                }
                .err(_) => {}
            }
        }
    }
}

/// Reads the text the file at `path` holds, from its byte `from` to its end: what an agent or a
/// script reads before it writes. A view never asks it, since what an entry holds is shown from
/// what an action recorded, never read on a draw.
///
/// A file of the workspace's tree is refused: its words are the record the app that opens it
/// keeps, and this device's disk is not where it lives.
action read_text(f: Files, path: Text, from: Int = 0) -> Result<Text, Text> uses files {
    if workspace_place(path) {
        return .err("A file of the workspace is read by the app that opens it")
    }
    match File.read(path) {
        .ok(bytes) => {
            let text = bytes.text()
            let at = if from < 0 { 0 } else { from.min(text.len()) }
            .ok(text.slice(at, text.len()))
        }
        .err(why) => .err(why),
    }
}

/// Writes the file `name` in `folder`, holding `text`: a file written here rather than edited in
/// the app that opens its kind. A name the folder already holds is kept both, as “name (2)”,
/// unless `replace` puts the old one in Trash and writes over its name.
action write_file(
    f: Files,
    folder: Text,
    name: Text,
    text: Text,
    replace: Bool = false,
) uses files, time {
    require folder_place(folder) "Open a folder to write it in"
    require name.trim() != "" "Give the file a name"
    require not name.trim().contains("/") "A name cannot hold a slash"
    let given = name.trim()
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let named = if replace { given } else { free_name(f, folder, given) }
    let path = join(folder, named)
    if replace {
        let held = match entry_of(path) {
            .ok(found) => found,
            .err(_) => .none,
        }
        if held != .none {
            if workspace_place(path) {
                let why = change_tree(f, "trash", TreeAsk(entries: [path]))
                if why != "" {
                    s.notice = "Couldn’t put the old file in Trash: {why}"
                    return
                }
            } else {
                match File.trash(path) {
                    .ok(_) => {}
                    .err(why) => {
                        s.notice = "Couldn’t put the old file in Trash: {why}"
                        return
                    }
                }
            }
        }
    }
    if workspace_place(folder) {
        let ask = TreeAsk(folder: folder, name: named, text: .some(text))
        let why = change_tree(f, "write-file", ask)
        if why != "" {
            s.notice = "Couldn’t write the file: {why}"
        }
        return
    }
    match File.write(path, Bytes.from_text(text)) {
        .ok(_) => {
            read_listing(f, s.here)
            note_recent(f, named, path)
        }
        .err(why) => {
            s.notice = "Couldn’t write the file: {why}"
        }
    }
}

/// Whether this window has something it can take back.
fn can_undo(s: Session) -> Bool {
    if let step = s.undo { true } else { false }
}

/// Whether this window has a place behind it.
fn can_go_back(f: Files) -> Bool {
    if let s = f.sessions.first() { not s.went.is_empty() } else { false }
}

/// Whether this window has a place ahead of it.
fn can_go_forward(f: Files) -> Bool {
    if let s = f.sessions.first() { not s.ahead.is_empty() } else { false }
}

/// Whether this window shows the top folder.
fn at_top(f: Files) -> Bool {
    if let s = f.sessions.first() { s.here == "/" or s.here == "" } else { true }
}

/// The workspace's own folder: where Files opens, and the top of the places the workspace keeps.
fn home_place() -> Text {
    ""
}

/// Whether `place` is a folder this app can make things in.
fn folder_place(place: Text) -> Bool {
    place != "trash" and place != "recent" and place != "applications" and place != "shared"
}

/// Recent, Applications and Shared open rows directly. Only folders and Trash
/// support switching layouts and selecting entries for inspection.
fn has_entry_list(place: Text) -> Bool {
    folder_place(place) or place == "trash"
}

/// Whether `place` names a folder of the workspace's tree: a path in it, from the workspace's own
/// folder (`""`) down. A folder on this device is named by its path from `/`, or by what the
/// person picked, which is `/run/tilo/chosen/…`; those are read where the device keeps them.
fn workspace_place(place: Text) -> Bool {
    folder_place(place) and not place.starts_with("/") and not place.starts_with("~")
}

/// The folder this computer mounts a workspace at, when `path` names something in it: the place
/// a path pasted from outside names that workspace's tree by. The workspace this window shows
/// comes first, by the governance its access reading names. Before that reading arrives, the one
/// workspace this computer mounts is the one in front, so a path pasted then is still read as a
/// path of its tree; with several mounted here and none named, nothing says which this window
/// shows. Empty where no mounted workspace holds `path`.
fn workspace_mount(path: Text) -> Text {
    let mounted = device.folders.folders.filter(f -> f.path != "" and below(f.path, path) != path)
    let key = workspace_key()
    if key != "" {
        if let folder = mounted.find(f -> f.workspace == key) {
            return folder.path
        }
        return ""
    }
    let workspaces = device.folders.folders.filter(f -> f.path != "").len()
    if workspaces == 1 {
        if let folder = mounted.first() {
            return folder.path
        }
    }
    ""
}

/// What `path` names below `prefix`, as a path of the tree: empty for `prefix` itself, and
/// `path` itself where it does not stand below it.
fn below(prefix: Text, path: Text) -> Text {
    if path == prefix {
        return ""
    }
    let lead = prefix + "/"
    if path.starts_with(lead) { path.slice(lead.len(), path.len()) } else { path }
}

/// `path` in the form this window browses the workspace's tree by: a path of the tree as it is,
/// or a device path inside the folder this computer mounts the workspace at, which is that
/// same tree seen from outside.
fn workspace_form(path: Text) -> Text {
    if let form = layout_form(path) {
        return form
    }
    let mount = workspace_mount(path)
    if mount == "" {
        return path
    }
    below(mount, path)
}

/// The tree path a device path names in the mount's layout, `<mount>/.workspaces/<id>/rest`:
/// `rest`, and the workspace's own folder for a path that ends at the id. None when `path` is
/// not laid out so, or names a workspace this window does not show. It is read from the path
/// itself, so a path pasted from outside opens the tree even before the folders reading names
/// the folder the mount holds it at.
fn layout_form(path: Text) -> Option<Text> {
    if not path.starts_with("/") {
        return .none
    }
    let parts = path.split("/").filter(p -> p != "")
    if let at = parts.index_of(".workspaces") {
        if at + 1 >= parts.len() {
            return .none
        }
        let named = parts.at(at + 1) ?? ""
        let folders = device.folders.folders
        let key = workspace_key()
        let ours = if key != "" {
            named == key
        } else {
            match folders.first() {
                .some(only) => folders.len() == 1 and only.workspace == named,
                .none => false,
            }
        }
        if not ours {
            return .none
        }
        let prefix = "/" + parts.take(at + 2).join("/")
        let form = below(prefix, path)
        if form == path {
            return .none
        }
        return .some(form)
    }
    .none
}

/// What `path` is called where a person reads it: a place under a folder this computer mounts
/// a workspace at, by the workspace's name and what in it the path names — never the workspace's
/// id — else the name this app gives it.
fn place_name(path: Text) -> Text {
    let found = device.folders.folders.find(f -> f.path != "" and below(f.path, path) != path)
    if let folder = found {
        let inside = below(folder.path, path)
        if inside == "" { folder.name } else { "{folder.name}/{inside}" }
    } else { name_of(path) }
}

/// The folder above `path`: the folder that holds it in the workspace's tree, or the folder above
/// a path on this device. `""` is the workspace's own folder, and `/` the top of the device.
fn parent_of(path: Text) -> Text {
    if workspace_place(path) {
        let parts = path.split("/").filter(p -> p != "")
        if parts.len() <= 1 { "" } else { parts.take(parts.len() - 1).join("/") }
    } else if path == "/" or path == "" or path == "~" {
        "/"
    } else {
        let home = path.starts_with("~")
        let parts = path.split("/").filter(p -> p != "" and p != "~")
        let above = if parts.len() <= 1 { "" } else { parts.take(parts.len() - 1).join("/") }
        if home {
            if above == "" { "~" } else { "~/" + above }
        } else if above == "" { "/" } else { "/" + above }
    }
}

/// What `path` is called: its last part, `Files` for the workspace's own folder, `Root` for `/`
/// and `Home` for `~`.
fn name_of(path: Text) -> Text {
    if path == "/" {
        "Root"
    } else if path == "~" {
        "Home"
    } else if path == "" {
        "Files"
    } else if path == "trash" {
        "Trash"
    } else if path == "recent" {
        "Recent"
    } else if path == "applications" {
        "Applications"
    } else if path == "shared" {
        "Shared with me"
    } else {
        path.split("/").filter(p -> p != "").last() ?? path
    }
}

/// The path of a folder `name` inside `folder`.
fn join(folder: Text, name: Text) -> Text {
    if folder == "" {
        name
    } else if folder == "/" {
        "/" + name
    } else if folder.ends_with("/") { folder + name } else { folder + "/" + name }
}

/// A file's extension in lower case, or nothing when its name has none.
fn extension(name: Text) -> Text {
    let parts = name.split(".")
    if parts.len() < 2 { "" } else { (parts.last() ?? "").lower() }
}

/// Whether `name` is a picture's.
fn is_picture(name: Text) -> Bool {
    let ext = extension(name)
    [
        ext == "png",
        ext == "jpg",
        ext == "jpeg",
        ext == "gif",
        ext == "webp",
        ext == "bmp",
        ext == "svg",
    ]
        .any(x -> x)
}

/// Whether the device makes a preview of `name`: a picture, a PDF, an ebook or a video, the kinds
/// the system's shared preview service draws. A name it draws nothing for is left with its
/// kind's glyph, so the window never asks the device for a preview that cannot be made.
fn is_previewable(name: Text) -> Bool {
    if is_picture(name) {
        return true
    }
    let ext = extension(name)
    [
        ext == "pdf",
        ext == "epub",
        ext == "mp4",
        ext == "m4v",
        ext == "mov",
        ext == "webm",
        ext == "mkv",
        ext == "avi",
        ext == "mpg",
        ext == "mpeg",
        ext == "ogv",
    ]
        .any(x -> x)
}

/// The archive extension `name` ends with, longest first, or empty for a file that is none.
fn archive_extension(name: Text) -> Text {
    let lower = name.lower()
    if let found = [
            ".tar.gz",
            ".tar.xz",
            ".tar.zst",
            ".tar.bz2",
            ".tgz",
            ".txz",
            ".tzst",
            ".tbz2",
            ".tar",
            ".zip",
            ".7z",
        ]
            .find(m -> lower.ends_with(m)) {
        found
    } else { "" }
}

/// Whether `name` is an archive this app can extract.
fn is_archive(name: Text) -> Bool {
    archive_extension(name) != ""
}

/// The name `name` without its archive extension, so an extracted folder is called after it.
fn stem_of(name: Text) -> Text {
    let ext = archive_extension(name)
    if ext == "" { name } else { name.slice(0, name.len() - ext.len()) }
}

fn is_table(name: Text) -> Bool {
    let ext = extension(name)
    ext == "csv" or ext == "tsv" or ext == "tab"
}

fn is_text(name: Text) -> Bool {
    let ext = extension(name)
    [
        ext == "txt",
        ext == "md",
        ext == "json",
        ext == "toml",
        is_table(name),
        ext == "tl",
        ext == "rs",
        ext == "ftl",
    ]
        .any(x -> x)
}

/// How long a recording plays, as a clock reads it: `0:42`, `1:05`, `1:02:03`.
fn playing_time(ms: Int) -> Text {
    let seconds = ms / 1000
    let minutes = seconds / 60
    let clock = if seconds % 60 < 10 { "0{seconds % 60}" } else { "{seconds % 60}" }
    if minutes < 60 {
        return "{minutes}:{clock}"
    }
    let within = if minutes % 60 < 10 { "0{minutes % 60}" } else { "{minutes % 60}" }
    "{minutes / 60}:{within}:{clock}"
}

/// The entries `entries` the person may see, in the order the window sorts them: folders above
/// files.
fn shown(entries: List<Entry>, s: Session) -> List<Entry> {
    let visible = entries.filter(e -> not e.hidden or s.hidden)
    ordered_entries(visible, s.sort, s.ascending)
}

/// `entries` in the order a folder shows them: folders above files, each in the order the window
/// sorts them. What a folder read arranges once, so a draw reads the order instead of building
/// it again over every entry.
fn ordered_entries(entries: List<Entry>, sort: SortBy, ascending: Bool) -> List<Entry> {
    let folders = ordered(entries.filter(e -> e.folder), sort, ascending)
    let files = ordered(entries.filter(e -> not e.folder), sort, ascending)
    folders + files
}

/// The entries of the folder shown that the window draws, when the place is a folder of this
/// device: what the read arranged. Ordering and the hidden names were decided when the folder
/// was read, so a draw reads the rows on screen.
fn folder_shown(l: Listing) -> List<Entry> {
    l.entries.map(e -> e)
}

/// The folder of the workspace's tree at `path`, as the workspace publishes it: what it holds and
/// where its next page starts, followed as the tree changes. The view reads it as it draws, so
/// the window shows the workspace's folder, never a copy a keystroke old.
fn workspace_folder(path: Text) -> Option<workspace.Folder> {
    let folder = resource("files/folder~{path}", of: workspace.Folder)
    // unreadable also covers a first reading that has yet to arrive. Only a
    // matching folder can report a human-readable error or an empty list.
    if unreadable(folder) != .none or folder.folder != path {
        return .none
    }
    // A later page, or a gap before the first rows, cannot establish an empty folder.
    if folder.error == ""
        and (folder.from != 0
            or folder.entries.is_empty() and (folder.total > 0 or folder.next != .none)) {
        return .none
    }
    .some(folder)
}

/// What the workspace's trash holds, as the workspace publishes it from its tree: each entry by
/// the key that brings it back, with where it stood. Empty where this device keeps no tree.
fn workspace_trash() -> List<Entry> {
    let trash = resource("files/trash", of: workspace.Folder)
    trash.entries.map(
        e -> Entry(name: e.name, path: e.id, folder: e.kind == "folder", original: e.path),
    )
}

/// What the folder of the workspace's tree at `path` holds, as this window's entries.
fn workspace_entries(path: Text) -> List<Entry> {
    if let folder = workspace_folder(path) {
        if folder.error != "" {
            return []
        }
        return folder.entries.map(
            e -> Entry(
                name: e.name,
                path: e.path,
                folder: e.kind == "folder",
                size: e.size ?? 0,
                modified: e.changed,
                hidden: e.name.starts_with("."),
            ),
        )
    }
    []
}

/// The sort key of one entry as text, so a folder orders the way the person asked whatever it
/// holds.
fn by_name(e: Entry) -> Text {
    e.name.lower()
}

/// `entries` in the order `sort` and `ascending` say.
fn ordered(entries: List<Entry>, sort: SortBy, ascending: Bool) -> List<Entry> {
    if sort == .size {
        if ascending { entries.sort_by(e -> e.size) } else { entries.sort_by(e -> e.size, desc) }
    } else if sort == .modified {
        if ascending {
            entries.sort_by(e -> e.modified)
        } else { entries.sort_by(e -> e.modified, desc) }
    } else if sort == .format {
        if ascending {
            entries.sort_by(e -> extension(e.name))
        } else {
            entries.sort_by(e -> extension(e.name), desc)
        }
    } else if ascending {
        entries.sort_by(e -> by_name(e))
    } else { entries.sort_by(e -> by_name(e), desc) }
}

/// One step of a path, drawn in the bar: what it is called and the path that reaches it.
type Crumb {
    label: Text = ""
    path: Text = ""
}

/// The steps of `path` from the root to it, each a place the bar goes back to.
fn crumbs(path: Text) -> List<Crumb> {
    let step = Crumb(label: name_of(path), path: path)
    if path == "/" or path == "~" or path == "" {
        [step]
    } else if not folder_place(path) {
        [Crumb(label: "Files", path: home_place()), step]
    } else {
        let above = parent_of(path)
        if above == path { [step] } else { [crumbs(above), [step]].flat_map(x -> x) }
    }
}

/// The folder shown, when the place is one.
fn place_listing(s: Session) -> Option<Listing> {
    s.listings.find(l -> l.path == s.here)
}

/// Name source and table formats by their extension, as the grid does.
fn kind_of(e: Entry) -> Text {
    if e.folder {
        "Folder"
    } else if is_picture(e.name) {
        "Image"
    } else if extension(e.name) == "txt" {
        "Text"
    } else if extension(e.name) == "md" {
        "Markdown"
    } else if is_text(e.name) {
        extension(e.name).upper()
    } else if extension(e.name) == "" { "File" } else { extension(e.name).upper() + " file" }
}

/// The same filtered folder in the Files window and its canvas list.
fn visible_entries(s: Session) -> List<Entry> {
    let listing = place_listing(s)
    // A folder of the workspace's tree is read from the workspace's own reading, so the
    // window shows the workspace's folder as it stands now, whoever last changed it.
    let tree = workspace_place(s.here)
    // The trash holds what the workspace's tree put away, then what this device did.
    if tree {
        shown(workspace_entries(s.here), s)
    } else if let l = listing {
        if s.here == "trash" {
            shown(workspace_trash() + l.entries.map(e -> e), s)
        } else { folder_shown(l) }
    } else { [] }
}

/// Folder contents
///
/// One virtual list in a place. Its companion reads the same reader's selection.
view folder_contents(f: Files) {
    state naming: Text = ""
    state name: Text = ""
    if let s = f.sessions.first() {
        let entries = visible_entries(s)
        let tree = workspace_place(s.here)
        let folder = if tree { workspace_folder(s.here) } else { .none }
        let unavailable = if let current = folder { current.error != "" } else { tree }
        if previews_waiting(s, entries) {
            every 1s: preview_step(f)
        }
        if tree and not unavailable {
            every 1s: sync_tree(f, s.here)
        }
        // The list supplies its own column gutters, including the space above its first row.
        stack(gap: .none, fill) {
            row(gap: .related, align: .center, padding: .tight) {
                ui.Button("Up", icon: .arrow_up, icon_only: true, role: .plain) {
                    on press: up(f)
                }
                ui.Text(name_of(s.here), role: .heading, path: true, lines: 1, truncate, fill)
                if let target = resource(f.id()) {
                    // The layout takes selection_preview’s stable id from app.ids.
                    ui.Button("Preview", icon: .columns_2, icon_only: space.compact, role: .plain) {
                        on press: session.place(resource: target, view: "2iqjwbud", beside: f.id())
                    }
                }
            }
            let editing = naming != ""
                and (not tree
                    or naming == "new"
                    or naming == "new-file"
                    or entries.any(e -> e.path == naming))
            let opening = s.opening != ""
                and (not workspace_place(s.opening) or entries.any(e -> e.path == s.opening))
            if not unavailable and (editing or opening) {
                stack(gap: .related, padding: .section) {
                    if editing {
                        naming_row(f, s, naming, name)
                    }
                    if opening {
                        openers_row(f, s)
                    }
                }
            }
            if s.here == "recent" {
                recent_files(f, s)
            } else if s.here == "applications" {
                applications(f)
            } else if s.here == "shared" {
                shared_files(f, s)
            } else if unavailable {
                ui.EmptyState(
                    if folder == .none {
                        "Contents of “{name_of(s.here)}” not yet available"
                    } else {
                        "Couldn’t open “{name_of(s.here)}”"
                    },
                    icon: .folder,
                    message: if let current = folder { current.error } else { "" },
                    action: if folder == .none { "Refresh" } else { "Try again" },
                    error: folder != .none,
                    inline: true,
                ) {
                    on act: sync_tree(f, s.here)
                }
            } else if entries.is_empty() {
                ui.EmptyState(
                    "This folder is empty",
                    icon: .folder,
                    action: "Refresh",
                    inline: true,
                ) {
                    on act: refresh(f)
                }
            } else {
                entry_list(f, s, entries, naming, name, true)
            }
        }
    } else {
        ui.EmptyState("Files is starting…", icon: .folder, action: "Refresh") {
            on act: refresh(f)
        }
    }
}

/// Preview one of the selected entries without changing the set used by file operations.
action preview_choice(f: Files, target: Text) uses files {
    if let s = f.sessions.first() {
        let chosen = selected_rows(s, visible_entries(s))
        if chosen.len() > 1 {
            if let entry = chosen.find(e -> e.path == target) {
                s.selected = entry.path
                inspect(f, entry.path)
            }
        }
    }
}

/// Selection preview
///
/// A separate canvas place. A cleared or removed row must withdraw its contents.
view selection_preview(f: Files) {
    if let s = f.sessions.first() {
        let rows = visible_entries(s)
        let chosen = selected_rows(s, rows)
        let paths = chosen.map(e -> e.path)
        let active = active_path(s, paths)
        if let e = chosen.find(row -> row.path == active) {
            stack(gap: .section, padding: .section, fill) {
                selected_file(f, e)
                let thumbnail = picture_url(s, e)
                ui.Swapped(shown: e.path, fill) {
                    if s.previewed == e.path and s.table != .none {
                        if let sample = s.table {
                            table_excerpt(sample, e)
                        }
                    } else if s.previewed == e.path and s.preview != .none {
                        if let picture = s.preview {
                            ui.Image(src: picture.url, alt: e.name, fit: .contain, fill)
                        }
                    } else if s.previewed == e.path and s.words != "" {
                        // The scroll area needs the card's full height. A
                        // content-sized excerpt cannot size its own viewport.
                        scroll(fill) {
                            text_excerpt(s, e, .canvas, 38.0)
                        }
                    } else if thumbnail != "" {
                        ui.Image(src: thumbnail, alt: e.name, fit: .contain, fill)
                    } else {
                        row(fill, align: .center, distribute: .center) {
                            entry_art(e, 1)
                        }
                    }
                }
                if chosen.len() > 1 {
                    let index = paths.index_of(active) ?? 0
                    let count = chosen.len()
                    let before = if index == 0 { count - 1 } else { index - 1 }
                    let after = if index + 1 == count { 0 } else { index + 1 }
                    row(align: .center, distribute: .center, gap: .related) {
                        ui.Button(
                            "Previous item",
                            icon: .chevron_left,
                            icon_only: true,
                            role: .plain,
                            description: chosen.at(before)?.name ?? "",
                        ) {
                            on press: preview_choice(f, paths.at(before) ?? "")
                        }
                        row(max: 6rem, distribute: .center, fill) {
                            ui.Text(
                                "{index + 1} of {count}",
                                role: .caption,
                                secondary: true,
                                lines: 1,
                                truncate,
                            )
                        }
                        ui.Button(
                            "Next item",
                            icon: .chevron_right,
                            icon_only: true,
                            role: .plain,
                            description: chosen.at(after)?.name ?? "",
                        ) {
                            on press: preview_choice(f, paths.at(after) ?? "")
                        }
                    }
                }
            }
        } else {
            ui.EmptyState(
                "Select an item",
                icon: .columns_2,
                message: "Choose a file or folder to preview it here.",
                inline: true,
            )
        }
    } else {
        ui.EmptyState("Files is starting…", icon: .folder)
    }
}

enum ExcerptPlacement {
    canvas
    below_list
    beside_list
}

// The canvas and the preview under a short list share the file header.
view selected_file(f: Files, e: Entry) {
    row(gap: .related, align: .center) {
        ui.Icon(
            if e.folder { .folder } else { .file },
            file_name: if not e.folder { e.name },
            size: .large,
            accent: true,
        )
        stack(gap: .tight, fill) {
            ui.Text(e.name, path: true, role: .heading, lines: 1, truncate)
            row(gap: .related, align: .center) {
                ui.Text(kind_of(e), role: .caption, secondary: true, lines: 1, truncate)
                if not e.folder {
                    ui.Text(std.size(e.size, .si), role: .caption, secondary: true)
                }
            }
        }
        ui.Button("Open", icon: .external_link, role: .plain, icon_only: space.compact) {
            on press: if e.folder { go(f, e.path) } else { open_entry(f, e.path) }
        }
    }
}

/// Files' window: the places down the side, the folder they chose beside it, and what is chosen
/// on the right.
view files(f: Files) {
    // What the person typed in the bar, when they chose to type a path there.
    state typed: Text = ""
    state typing: Bool = false
    // The name being asked for: a path renamed, or `new` for a folder being made; empty for none.
    state naming: Text = ""
    state name: Text = ""
    if let s = f.sessions.first() {
        let tree = workspace_place(s.here)
        let folder = if tree { workspace_folder(s.here) } else { .none }
        let unavailable = if let current = folder { current.error != "" } else { tree }
        let listing = place_listing(s)
        let visible = visible_entries(s)
        let chosen = selected_rows(s, visible)
        let picked: Option<Entry> = if chosen.len() == 1 { chosen.first() } else { .none }
        // The previews of the pictures in the folder shown fill in while the window shows it.
        if previews_waiting(s, visible) {
            every 1s: preview_step(f)
        }
        // The entries of the workspace's folder in front follow the tree while the window shows
        // it, and the transfers between this device and the nearby ones follow Nearby Send's
        // reading: an offer that arrives stands here as its own row.
        if tree and not unavailable {
            every 1s: sync_tree(f, s.here)
        }
        if unreadable(device.nearby_send) == .none {
            every 2s: sync_nearby(f)
        }
        let destination = destination_ready(f)
        let wide = space.width_class == .wide
        ui.NavShell(
            content_key: s.here,
            content_kind: if s.grid and has_entry_list(s.here) { .grid } else { .list },
            sidebar_collapse: .drawer,
            title: name_of(s.here),
            sidebar_title: "Locations",
            count: if wide {
                0
            } else if s.here == "recent" {
                f.recent.len()
            } else if s.here == "applications" {
                device.apps.installed.len()
            } else if s.here == "shared" { shared_grants().len() } else { visible.len() },
        ) {
            // A file dragged in from another app lands in the folder shown, under its own name.
            on drop(files: List<File>): import_dropped(f, files)
            sidebar_actions: {
                ui.Button(
                    "Open a folder on this device",
                    icon: .folder_open,
                    icon_only: true,
                    role: .plain,
                ) {
                    on press: file.choose_folder(open_picked_folder(f))
                }
                if f.favorites.any(x -> x.place == s.here) {
                    ui.Button(
                        "Remove the folder shown from Favorites",
                        icon: .star_off,
                        icon_only: true,
                        role: .plain,
                    ) {
                        on press: remove_current_favorite(f)
                    }
                } else if folder_place(s.here) {
                    ui.Button(
                        "Add the folder shown to Favorites",
                        icon: .star,
                        icon_only: true,
                        role: .plain,
                    ) {
                        on press: add_favorite(f, s.here)
                    }
                }
            }
            sidebar: {
                ui.Scroll(fill_height: true, reveals_focus: true) {
                    places(f, s)
                }
            }
            leading: {
                if wide {
                    path_bar(f, s, typing, typed)
                }
            }
            actions: {
                if destination {
                    ui.Button("New folder", icon: .folder_plus, icon_only: true, role: .plain) {
                        on press: set(naming, "new").then(set(name, ""))
                    }
                    ui.MenuButton("New file", icon: .file_plus, icon_only: true) {
                        ui.MenuItem("New empty file…", icon: .file_plus) {
                            on choose: start_new_file(f)
                                .then(set(naming, "new-file"))
                                .then(set(name, ""))
                        }
                        ui.MenuSeparator()
                        ui.MenuItem("Markdown document (.md)", icon: .file_text) {
                            on choose: new_starter_file(f, "markdown")
                        }
                        ui.MenuItem("Plain text (.txt)", icon: .file_text) {
                            on choose: new_starter_file(f, "text")
                        }
                        ui.MenuItem("CSV spreadsheet (.csv)", icon: .table) {
                            on choose: new_starter_file(f, "csv")
                        }
                        ui.MenuItem("JSON file (.json)", icon: .code) {
                            on choose: new_starter_file(f, "json")
                        }
                        ui.MenuItem("HTML page (.html)", icon: .code) {
                            on choose: new_starter_file(f, "html")
                        }
                        if not s.templates.is_empty() {
                            ui.MenuSeparator()
                            for template in s.templates {
                                ui.MenuItem("From “{template}”", icon: .file_plus) {
                                    on choose: new_from_template(f, template, "")
                                }
                            }
                        }
                    }
                }
                if has_entry_list(s.here) {
                    view_options(f, s, naming, name)
                } else {
                    if can_undo(s) {
                        ui.Button("Undo", icon: .undo_2, icon_only: true, role: .plain) {
                            on press: undo_last(f)
                        }
                    }
                    ui.Button("Keyboard shortcuts", icon: .command, icon_only: true, role: .plain) {
                        on press: keyboard_shortcuts(f)
                    }
                }
            }
            content: {
                stack(fill, gap: .tight) {
                    if not wide {
                        path_bar(f, s, typing, typed)
                    }
                    if s.notice != "" {
                        ui.Banner(
                            s.notice,
                            kind: .warning,
                            icon: .triangle_alert,
                            action: "Dismiss",
                        ) {
                            on act: dismiss_notice(f)
                        }
                    }
                    // The cloud folder shown stands in step or says why it does not, and an
                    // account whose sign-in lapsed is signed in again from here.
                    let cloud_here = device.folders.cloud.find(c -> c.path == s.here)
                    if let c = cloud_here {
                        if c.health != "in-sync" and c.health != "syncing" {
                            cloud_row(f, c)
                        }
                    }
                    for t in s.transfers {
                        // A row stands once the work has run long enough to be worth one, or
                        // says why it stopped: a copy that finishes in a moment flashes nothing.
                        if t.shown or t.failed != "" {
                            transfer_row(f, t)
                        }
                    }
                    // Files moving between this device and the nearby ones: an offer waits for
                    // the person to save it or turn it down.
                    for t in f.nearby {
                        if t.state != "done" and t.state != "declined" {
                            nearby_row(f, t)
                        }
                    }
                    if let c = s.clash {
                        clash_row(f, c)
                    }
                    if let c = s.cloud {
                        cloud_panel(f, s, c)
                    }
                    if s.sharing != "" and tree and visible.any(e -> e.path == s.sharing) {
                        share_row(f, s)
                    }
                    if not unavailable
                        and naming != ""
                        and (not tree
                            or naming == "new"
                            or naming == "new-file"
                            or visible.any(e -> e.path == naming)) {
                        naming_row(f, s, naming, name)
                    }
                    if s.opening != ""
                        and (not workspace_place(s.opening) or visible.any(e -> e.path == s.opening)) {
                        openers_row(f, s)
                    }
                    if s.running != ""
                        and (not workspace_place(s.running) or visible.any(e -> e.path == s.running)) {
                        runners_row(f, s)
                    }
                    if s.here == "trash" and not visible.is_empty() {
                        trash_bar(f, s)
                    }
                    if s.here == "recent" {
                        recent_files(f, s)
                    } else if s.here == "applications" {
                        applications(f)
                    } else if s.here == "shared" {
                        shared_files(f, s)
                    } else if tree {
                        if unavailable {
                            ui.EmptyState(
                                if folder == .none {
                                    "Contents of “{name_of(s.here)}” not yet available"
                                } else {
                                    "Couldn’t open “{name_of(s.here)}”"
                                },
                                icon: .folder,
                                message: if let current = folder { current.error } else { "" },
                                action: if folder == .none { "Refresh" } else { "Try again" },
                                error: folder != .none,
                            ) {
                                on act: sync_tree(f, s.here)
                            }
                        } else if visible.is_empty() {
                            ui.EmptyState("This folder is empty", icon: .folder)
                        } else if s.columns {
                            entry_columns(f, s, visible, naming, name)
                        } else if s.grid {
                            ui.Scroll(fill, reveals_focus: true) {
                                entry_grid(f, s, visible, acted_on(f))
                            }
                        } else {
                            entry_list(f, s, visible, naming, name, false)
                        }
                    } else if let l = listing {
                        if l.error != "" and visible.is_empty() {
                            ui.EmptyState(
                                "Couldn’t open “{name_of(s.here)}”",
                                icon: .folder,
                                message: l.error,
                                action: "Try again",
                                error: true,
                            ) {
                                on act: refresh(f)
                            }
                        } else if visible.is_empty()
                            and (not l.read
                                or device.folders.cloud.any(
                                    c -> c.path == s.here and c.health == "syncing",
                                )) {
                            // A cloud account's folder whose first listing has not landed is
                            // not filled yet, never empty: it reads until the account answers.
                            ui.EmptyState("Reading “{name_of(s.here)}”…", icon: .folder)
                        } else if visible.is_empty()
                            and s.here == "~/Remote"
                            and not device.folders.cloud_ready {
                            // The cloud accounts mount under ~/Remote once the login's files
                            // service reaches them: until it answers, the folder is not empty of
                            // the person's accounts, it is not filled yet.
                            ui.EmptyState(
                                "Waiting for your cloud folders",
                                icon: .cloud,
                                message: "The files service is starting; your cloud accounts join this folder once it mounts them.",
                            )
                        } else if visible.is_empty() {
                            ui.EmptyState("This folder is empty", icon: .folder)
                        } else if s.columns {
                            entry_columns(f, s, visible, naming, name)
                        } else if s.grid {
                            ui.Scroll(fill, reveals_focus: true) {
                                entry_grid(f, s, visible, acted_on(f))
                            }
                        } else {
                            entry_list(f, s, visible, naming, name, false)
                        }
                    } else {
                        ui.EmptyState("Reading “{name_of(s.here)}”…", icon: .folder)
                    }
                    // Keep the file under the pointer when selection changes.
                    if not unavailable
                        and folder_place(s.here)
                        and (not chosen.is_empty() or not s.carrying.is_empty()) {
                        // Empty states take their natural height. A populated list already
                        // fills the space between the path and the action bar.
                        if visible.is_empty() {
                            spacer()
                        }
                        // Keep the list's four-row minimum and top inset stable
                        // when a preview arrives. Reserve 16rem for bars and gutters.
                        let available = space.height - 16.0 - 4.0 * visible.len().max(4).to_float()
                        if space.width_class == .compact
                            and available >= 8.0
                            and not s.grid
                            and not s.columns {
                            let editing = typing
                                or naming != ""
                                or s.opening != ""
                                or s.running != ""
                                or s.sharing != ""
                                or not s.carrying.is_empty()
                            let busy = s.notice != ""
                                or s.cloud != .none
                                or s.clash != .none
                                or s.transfers.any(t -> t.shown or t.failed != "")
                                or f.nearby.any(t -> t.state != "done" and t.state != "declined")
                                or (cloud_here?.health ?? "in-sync") != "in-sync"
                            if let e = picked {
                                let read = s.previewed == e.path
                                    and (s.words != "" or s.preview != .none or s.table != .none)
                                if not editing
                                    and not busy
                                    and not e.folder
                                    and (read or picture_url(s, e) != "") {
                                    ui.DisclosureBand {
                                        stack(gap: .none) {
                                            divider()
                                            // A short screen already names the file in the selected row.
                                            // Leave more width for wrapping beside the scroll gutter.
                                            let heading = available >= 16.0
                                            stack(
                                                gap: .related,
                                                padding: if heading {
                                                    .section
                                                } else { .sibling },
                                            ) {
                                                if heading {
                                                    selected_file(f, e)
                                                }
                                                let room = available - if heading { 7.0 } else { 0.0 }
                                                ui.Swapped(shown: e.path) {
                                                    file_excerpt(
                                                        s,
                                                        e,
                                                        .below_list,
                                                        room.clamp(9.0, 24.0),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        selection_bar(f, s, chosen, naming, name)
                    }
                }
            }
            inspector: {
                if has_entry_list(s.here) and (s.here != "trash" or not visible.is_empty()) {
                    ui.Scroll(fill_height: true) {
                        stack(padding: .group) {
                            inspected(f, s, picked, chosen, visible.len(), wide)
                        }
                    }
                }
            }
        }
    } else {
        ui.EmptyState("Files is starting…", icon: .folder)
    }
}

/// The places down the side: this person's, the system's folders, this computer's top, the trash,
/// the places the person marked, and the devices a file can be handed to.
view places(f: Files, s: Session) {
    ui.NavList(selected: s.here) {
        ui.NavSection("Places") {
            for place in f.places.filter(x -> x.group == "Places").sort_by(x -> x.order) {
                ui.NavItem(
                    place.path,
                    place.label,
                    icon: if place.path == "~" {
                        .home
                    } else if place.path == "trash" {
                        .trash_2
                    } else if place.path == "shared" {
                        .users
                    } else if place.path == "recent" {
                        .clock
                    } else if place.path == "applications" {
                        .store
                    } else if place.path == "/" {
                        .hard_drive
                    } else if place.path == "~/Documents" {
                        .file_text
                    } else if place.path == "~/Pictures" {
                        .image
                    } else if place.path == "~/Music" {
                        .music
                    } else if place.path == "~/Videos" {
                        .video
                    } else if place.path == "~/Downloads" {
                        .download
                    } else if place.path == "~/Desktop" {
                        .monitor
                    } else if place.path == "~/Remote" { .cloud } else { .folder },
                ) {
                    on select: go(f, place.path)
                }
            }
        }
        // The folders this device mounts: the workspace's own folders and the cloud accounts it
        // connected, each with where its sync stands.
        let mounted = device.folders.folders.filter(x -> x.path != "")
        if not mounted.is_empty() {
            ui.NavSection("Workspaces") {
                for folder in mounted {
                    ui.NavItem(
                        folder.path,
                        folder_label(folder),
                        icon: if folder.server != "" { .cloud } else { .folder },
                    ) {
                        on select: go(f, folder.path)
                    }
                }
            }
        }
        // The cloud storage accounts this computer mounts, each a folder under its own account.
        let cloud = device.folders.cloud
        if not cloud.is_empty() {
            ui.NavSection("Cloud") {
                for folder in cloud {
                    ui.NavItem(folder.path, cloud_label(folder), icon: .cloud) {
                        on select: go(f, folder.path)
                    }
                }
            }
        }
        // The cloud accounts this workspace connected that are brought over by choice rather
        // than mounted: pressing one browses it here, and what it holds is imported where the
        // person stands.
        let all_accounts = accounts.accounts.accounts
        let imported = all_accounts.filter(a -> a.files_mode == "import" and a.services.files)
        if not imported.is_empty() {
            ui.NavSection("Import from") {
                for a in imported {
                    ui.NavItem("cloud-account:{a.id}", a.name, icon: .cloud) {
                        on select: open_cloud(f, a.id, a.name)
                    }
                }
            }
        }
        let drives = device.drives.drives
        if not drives.is_empty() {
            ui.NavSection("Drives") {
                for d in drives {
                    if let at = d.mounted {
                        ui.NavItem(at.path, d.label, icon: .hard_drive) {
                            on select: go(f, at.path)
                        }
                    } else {
                        ui.NavItem("drive:{d.id}", d.label, icon: .hard_drive) {
                            on select: open_drive(f, d.id)
                        }
                    }
                }
            }
        }
        if not f.favorites.is_empty() {
            ui.NavSection("Favorites") {
                for mark in f.favorites {
                    ui.NavItem(mark.place, name_of(mark.place), icon: .star) {
                        on select: go(f, mark.place)
                    }
                }
            }
        }
        let library_places = f.places.filter(x -> x.group == "Library").sort_by(x -> x.order)
        if not library_places.is_empty() {
            ui.NavSection("Library") {
                for place in library_places {
                    ui.NavItem(
                        place.path,
                        place.label,
                        icon: if place.path == "~/Documents" {
                            .file_text
                        } else if place.path == "~/Pictures" {
                            .image
                        } else if place.path == "~/Music" {
                            .music
                        } else if place.path == "~/Videos" {
                            .video
                        } else if place.path == "~/Downloads" {
                            .download
                        } else if place.path == "~/Desktop" {
                            .monitor
                        } else if place.path == "applications" { .store } else { .folder },
                    ) {
                        on select: go(f, place.path)
                    }
                }
            }
        }
        let custom_folders = f.places.filter(x -> x.group == "Folders")
        if not custom_folders.is_empty() {
            ui.NavSection("Folders") {
                for place in custom_folders {
                    ui.NavItem(
                        place.path,
                        place.label,
                        icon: if place.path == "~" {
                            .home
                        } else if place.path == "trash" {
                            .trash_2
                        } else if place.path == "shared" {
                            .users
                        } else if place.path == "recent" {
                            .clock
                        } else if place.path == "applications" {
                            .store
                        } else if place.path == "/" {
                            .hard_drive
                        } else if place.path == "~/Documents" {
                            .file_text
                        } else if place.path == "~/Pictures" {
                            .image
                        } else if place.path == "~/Music" {
                            .music
                        } else if place.path == "~/Videos" {
                            .video
                        } else if place.path == "~/Downloads" {
                            .download
                        } else if place.path == "~/Desktop" {
                            .monitor
                        } else if place.path == "~/Remote" { .cloud } else { .folder },
                    ) {
                        on select: go(f, place.path)
                    }
                }
            }
        }
        ui.NavSection("This computer") {
            for place in f.places.filter(x -> x.group == "This computer") {
                ui.NavItem(
                    place.path,
                    place.label,
                    icon: if place.path == "~" {
                        .home
                    } else if place.path == "trash" {
                        .trash_2
                    } else if place.path == "shared" {
                        .users
                    } else if place.path == "recent" {
                        .clock
                    } else if place.path == "applications" {
                        .store
                    } else if place.path == "/" {
                        .hard_drive
                    } else if place.path == "~/Documents" {
                        .file_text
                    } else if place.path == "~/Pictures" {
                        .image
                    } else if place.path == "~/Music" {
                        .music
                    } else if place.path == "~/Videos" {
                        .video
                    } else if place.path == "~/Downloads" {
                        .download
                    } else if place.path == "~/Desktop" {
                        .monitor
                    } else if place.path == "~/Remote" { .cloud } else { .folder },
                ) {
                    on select: go(f, place.path)
                }
            }
        }
        if not f.devices.is_empty() {
            ui.NavSection("Nearby") {
                for d in f.devices {
                    ui.NavItem(d.handle, d.name, icon: .laptop) {
                        on select: send_nearby(f, d.handle)
                    }
                }
            }
        }
    }
}

/// What a cloud storage account's folder is called in the sidebar, with where its sync stands
/// when it is not plainly in step: an account whose sign-in lapsed says to sign in again.
fn cloud_label(folder: device.CloudFolder) -> Text {
    let health = if folder.health == "sign-in" {
        "Sign in again"
    } else if folder.health == "paused" {
        "Paused"
    } else if folder.health == "offline" {
        "Offline"
    } else if folder.health == "error" { "Sync failed" } else { "" }
    if health == "" { folder.name } else { "{folder.name} — {health}" }
}

/// Signs the cloud storage account `account` in again, as Settings does: the workspace's vault
/// keeps the sign-in, and the account's folder picks it up when it syncs next.
action reconnect_cloud(f: Files, account: Text) uses files, time {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    accounts.reconnect(account: account)
    s.notice = "Signing in to the cloud account again…"
}

/// What a mounted folder is called in the sidebar, with where its sync stands when it is not
/// plainly in step: a workspace whose server refused the person's changes says so.
fn folder_label(folder: device.Folder) -> Text {
    let health = if folder.waiting {
        "Waiting for the files service"
    } else if folder.state == "count-failed" {
        "Couldn't count what this computer holds"
    } else if folder.state == "counting" {
        "Counting what this computer holds"
    } else if folder.refused != "" {
        "Sign in again"
    } else if folder.stuck != "" {
        folder.stuck
    } else if folder.state != "" and folder.state != "in-sync" { folder.state } else { "" }
    if health == "" { folder.name } else { "{folder.name} — {health}" }
}

/// The bar over the folder: the way back and up, and the steps to the folder shown.
view path_bar(f: Files, s: Session, typing: State<Bool>, typed: State<Text>) {
    if typing {
        stack {
            ui.TextInput(
                bind: typed,
                placeholder: "Type a path, e.g. ~/Documents",
                entry: true,
                autofocus: true,
            ) {
                on submit(path): go(f, path).then(set(typing, false))
                on cancel: set(typing, false)
            }
        }
    } else {
        row(gap: .tight, align: .center, padding: .tight) {
            ui.Button("Back", icon: .arrow_left, icon_only: true, role: .plain) {
                on press: back(f)
            }
            ui.Button("Forward", icon: .arrow_right, icon_only: true, role: .plain) {
                on press: forward(f)
            }
            let trail = crumbs(s.here)
            if space.width_class != .wide {
                // The title already names this folder. Give its parent a direct
                // target and keep longer trails available without squeezing the title.
                if not at_top(f) {
                    let above = if folder_place(s.here) { parent_of(s.here) } else { home_place() }
                    let parent = name_of(above)
                    let brief = parent.len() <= 8 and trail.len() <= 2
                    ui.Button(
                        if brief { parent } else { "Up one folder" },
                        icon: .arrow_up,
                        icon_only: not brief,
                        role: .plain,
                    ) {
                        on press: up(f)
                    }
                    if not brief {
                        ui.MenuButton("Locations", icon: .folder, icon_only: true) {
                            for step in trail.filter(c -> c.path != s.here) {
                                ui.MenuItem(step.label, icon: .folder) {
                                    on choose: go(f, step.path)
                                }
                            }
                        }
                    }
                }
                spacer()
            } else {
                ui.Button("Up one folder", icon: .arrow_up, icon_only: true, role: .plain) {
                    on press: up(f)
                }
                stack(fill) {
                    ui.Breadcrumb(
                        root_icon: if s.here.starts_with("/") {
                            .hard_drive
                        } else if s.here.starts_with("~") { .home } else { .folder },
                    ) {
                        on edit: set(typed, s.here).then(set(typing, true))
                        for step in trail {
                            ui.BreadcrumbSegment(step.label) {
                                on activate: go(f, step.path)
                            }
                        }
                    }
                }
            }
            ui.Button("Edit path", icon: .pencil, icon_only: true, role: .plain, key: "Ctrl+L") {
                on press: set(typed, s.here).then(set(typing, true))
            }
            if has_entry_list(s.here)
                and (space.width_class == .expanded or space.width_class == .wide) {
                ui.ToggleGroup(
                    selected: if s.columns { 2 } else if s.grid { 1 } else { 0 },
                    label: "How the folder shows",
                ) {
                    ui.Segment("List", icon: .list)
                    ui.Segment("Grid", icon: .layout_grid)
                    ui.Segment("Columns", icon: .columns_2)
                    on change(i): choose_view(f, i)
                }
            }
        }
    }
}

/// How the folder is read: as rows or cards, in which order, and which names show.
view view_options(f: Files, s: Session, naming: State<Text>, name: State<Text>) {
    let destination = destination_ready(f)
    ui.MenuButton("View options", icon: .sliders_horizontal, icon_only: true) {
        let paths = acted_on(f)
        let has_selection = not paths.is_empty()
        let active = active_path(s, paths)
        if space.width_class != .expanded and space.width_class != .wide {
            ui.MenuItem("List", icon: .list, checked: not s.grid and not s.columns) {
                on choose: choose_view(f, 0)
            }
            ui.MenuItem("Grid", icon: .layout_grid, checked: s.grid and not s.columns) {
                on choose: choose_view(f, 1)
            }
            ui.MenuItem("Columns", icon: .columns_2, checked: s.columns) {
                on choose: choose_view(f, 2)
            }
            ui.MenuSeparator()
        }
        ui.MenuItem("Sort by name", checked: s.sort == .name) {
            on choose: sort_by(f, .name)
        }
        ui.MenuItem("Sort by size", checked: s.sort == .size) {
            on choose: sort_by(f, .size)
        }
        ui.MenuItem("Sort by kind", checked: s.sort == .format) {
            on choose: sort_by(f, .format)
        }
        ui.MenuItem("Sort by date", checked: s.sort == .modified) {
            on choose: sort_by(f, .modified)
        }
        ui.MenuItem("Ascending", checked: s.ascending) {
            on choose: ascending(f, true)
        }
        ui.MenuItem("Descending", checked: not s.ascending) {
            on choose: ascending(f, false)
        }
        ui.MenuSeparator()
        if destination and not s.carrying.is_empty() {
            ui.MenuItem("Paste", icon: .clipboard_paste, key: "Ctrl+V") {
                on choose: paste(f)
            }
            ui.MenuSeparator()
        }
        ui.MenuItem(if s.hidden { "Hide hidden files" } else { "Show hidden files" }, icon: .eye) {
            on choose: toggle_hidden(f, not s.hidden)
        }
        ui.MenuItem("Larger", icon: .zoom_in, key: "Ctrl+=", disabled: s.zoom == 2) {
            on choose: zoom_in(f)
        }
        ui.MenuItem("Smaller", icon: .zoom_out, key: "Ctrl+-", disabled: s.zoom == 0) {
            on choose: zoom_out(f)
        }
        ui.MenuItem("Actual size", icon: .maximize, disabled: s.zoom == 1) {
            on choose: zoom_reset(f)
        }
        ui.MenuSeparator()
        if destination {
            ui.MenuItem("New folder", icon: .folder_plus) {
                on choose: set(naming, "new").then(set(name, ""))
            }
            ui.MenuItem("New file", icon: .file_plus) {
                on choose: start_new_file(f).then(set(naming, "new-file")).then(set(name, ""))
            }
        }
        ui.MenuItem("Refresh", icon: .refresh) {
            on choose: refresh(f)
        }
        ui.MenuSeparator()
        ui.MenuItem("Select all", icon: .check, key: "Ctrl+A") {
            on choose: select_all(f)
        }
        if has_selection {
            ui.MenuItem("Clear selection", icon: .x) {
                on choose: clear_selection(f)
            }
        }
        ui.MenuItem("Undo", icon: .undo_2, key: "Ctrl+Z", disabled: not can_undo(s)) {
            on choose: undo_last(f)
        }
        ui.MenuItem("Keyboard shortcuts", icon: .command, key: "Ctrl+/") {
            on choose: keyboard_shortcuts(f)
        }
        if let mark = f.favorites.find(x -> x.place == s.here) {
            let at = f.favorites.index_of(mark) ?? 0
            ui.MenuItem("Remove from Favorites", icon: .star_off) {
                on choose: remove_current_favorite(f)
            }
            if at > 0 {
                if let before = f.favorites.at(at - 1) {
                    ui.MenuItem("Move up in Favorites", icon: .arrow_up) {
                        on choose: move_favorite(f, s.here, before.place, true)
                    }
                }
            }
            if at + 1 < f.favorites.len() {
                if let after = f.favorites.at(at + 1) {
                    ui.MenuItem("Move down in Favorites", icon: .arrow_down) {
                        on choose: move_favorite(f, s.here, after.place, false)
                    }
                }
            }
        }
        ui.MenuItem("Version history…", icon: .history, disabled: not workspace_place(s.here)) {
            on choose: show_history(f, active)
        }
        if has_selection {
            ui.MenuSeparator()
            ui.MenuItem("Share…", icon: .share) {
                on choose: start_share(f, active)
            }
            ui.MenuItem("Keep offline", icon: .pin) {
                on choose: keep_entry(f, active, true)
            }
            ui.MenuItem("Use automatic storage", icon: .pin_off) {
                on choose: keep_entry(f, active, false)
            }
            ui.MenuItem("Free local space", icon: .trash, destructive: true) {
                on choose: free_entry(f, active)
            }
            ui.MenuSeparator()
            ui.MenuItem("Copy", icon: .copy, key: "Ctrl+C") {
                on choose: copy(f)
            }
            ui.MenuItem("Cut", icon: .scissors, key: "Ctrl+X") {
                on choose: cut(f)
            }
            ui.MenuItem("Compress to ZIP", icon: .file_archive) {
                on choose: compress_selection(f, true)
            }
            ui.MenuItem("Compress to TAR.ZST", icon: .file_archive) {
                on choose: compress_selection(f, false)
            }
            ui.MenuItem("Move to Trash", icon: .trash_2, destructive: true, key: "Delete") {
                on choose: trash_entries(f, acted_on(f))
            }
        }
        if s.here == "trash" {
            ui.MenuItem("Empty Trash", icon: .trash, destructive: true) {
                on choose: empty_trash(f)
            }
        }
    }
}

/// The apps that open the entry the person asked to open with, one press away each.
view openers_row(f: Files, s: Session) {
    row(gap: .tight, align: .center) {
        text("Open “{name_of(s.opening)}” with", role: .caption, secondary: true)
        for opener in s.openers {
            ui.Button(opener.name, role: .plain) {
                on press: open_with(f, opener.id)
            }
        }
        ui.Button("Cancel", role: .plain) {
            on press: close_openers(f)
        }
    }
}

/// The shortcuts that run on the file the person asked one on, one press away each.
view runners_row(f: Files, s: Session) {
    row(gap: .tight, align: .center, wrap: true) {
        text("Run “{name_of(s.running)}” with", role: .caption, secondary: true)
        if s.runners.is_empty() {
            text("No shortcut runs on a file", role: .caption, secondary: true)
        }
        for r in s.runners {
            ui.Button(r.label, role: .plain) {
                on press: run_shortcut(f, r.label, r.address, r.argument)
            }
        }
        ui.Button("Cancel", role: .plain) {
            on press: close_runners(f)
        }
    }
}

/// What the folder's names ask: the entries that meet ones it holds, and the three answers, or
/// putting the question away.
view clash_row(f: Files, c: Clash) {
    stack(padding: .related) {
        text(clash_title(c), role: .label)
        text("Replacing moves what the folder holds to Trash.", role: .caption, secondary: true)
        row(gap: .related, align: .center, wrap: true) {
            ui.Button("Skip", role: .plain) {
                on press: answer_clash(f, "skip")
            }
            ui.Button("Keep both", icon: .copy, role: .primary) {
                on press: answer_clash(f, "keep-both")
            }
            ui.Button("Replace", icon: .refresh, role: .destructive) {
                on press: answer_clash(f, "replace")
            }
            ui.Button("Cancel", role: .plain) {
                on press: answer_clash(f, "")
            }
        }
    }
}

/// What a clash asks, in the folder's own names.
fn clash_title(c: Clash) -> Text {
    if c.clashing.len() == 1 {
        "“{name_of(c.clashing.first() ?? "")}” already exists in “{name_of(c.folder)}”"
    } else {
        "{c.clashing.len()} items already exist in “{name_of(c.folder)}”"
    }
}

/// The share panel for the entry the person asked about: everyone in the workspace with what
/// each may do with that item alone, and the way to invite someone new.
view share_row(f: Files, s: Session) {
    let people = workspace.members.people.filter(p -> p.kind() == .person and p != invoker)
    stack(padding: .related, gap: .related) {
        row(gap: .related, align: .center, wrap: true) {
            ui.Icon(.share, size: .small, secondary: true)
            text("Share “{name_of(s.sharing)}”", role: .label)
        }
        text(
            "They can open this item, and nothing else in the workspace.",
            role: .caption,
            secondary: true,
        )
        for person in people {
            row(gap: .related, align: .center, wrap: true) {
                ui.Avatar(name: person.name() ?? phrase("tilolang-unnamed-member"))
                text(person.name() ?? phrase("tilolang-unnamed-member"), role: .label, fill: 1.0)
                ui.Button("Can view", size: .small) {
                    on press: share_with(f, person, "viewer")
                }
                ui.Button("Can edit", size: .small) {
                    on press: share_with(f, person, "editor")
                }
                ui.Button("Remove", icon: .x, size: .small, role: .destructive) {
                    on press: share_with(f, person, "")
                }
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            ui.Button("Invite someone new…", icon: .user_plus, size: .small) {
                on press: device.show_invite(device.invite)
            }
            ui.Button("Done", role: .plain) {
                on press: close_share(f)
            }
        }
    }
}

/// Where a synced file stands on this device, with what keeps it here and what may free it: what
/// a person asks before opening something away from the network.
view keeping(f: Files, s: Session, e: Entry) {
    let key = workspace_key()
    if workspace_place(s.here) and key != "" {
        let held = device.storage.kept.find(k -> k.workspace == key and k.path == e.path)
        ui.Section("Storage") {
            match held {
                .some(k) => {
                    ui.PropertyList {
                        ui.Property(
                            "On this device",
                            if k.local {
                                std.size(k.local_bytes, .si)
                            } else if k.local_bytes > 0 {
                                "Partly, {std.size_of(k.local_bytes, k.bytes, .si)}"
                            } else { "Not yet" },
                        )
                        ui.Property("Keeping", if k.pinned { "Kept offline" } else { "Automatic" })
                        ui.Property(
                            "Elsewhere",
                            if k.elsewhere {
                                "Kept on another device"
                            } else { "No other device holds a copy yet" },
                        )
                        if k.transfer != "idle" {
                            ui.Property("Transfer", k.transfer)
                        }
                        if k.unsaved {
                            ui.Property(
                                "Unsaved",
                                "This device holds changes no other device has yet",
                            )
                        }
                        if k.reclaimable_bytes > 0 {
                            ui.Property("Can be freed", std.size(k.reclaimable_bytes, .si))
                        }
                    }
                    row(gap: .related, align: .center, wrap: true) {
                        if k.pinned {
                            ui.Button("Use automatic storage", icon: .pin_off, size: .small) {
                                on press: keep_entry(f, e.path, false)
                            }
                        } else {
                            ui.Button("Keep offline", icon: .pin, size: .small) {
                                on press: keep_entry(f, e.path, true)
                            }
                        }
                        if k.reclaimable_bytes > 0 {
                            ui.Button(
                                "Free {std.size(k.reclaimable_bytes, .si)} here",
                                icon: .trash,
                                role: .destructive,
                                size: .small,
                            ) {
                                on press: free_entry(f, e.path)
                            }
                        }
                    }
                }
                .none => {
                    ui.Text(
                        "On this device, using automatic storage.",
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .related, align: .center, wrap: true) {
                        ui.Button("Keep offline", icon: .pin, size: .small) {
                            on press: keep_entry(f, e.path, true)
                        }
                    }
                }
            }
        }
    }
}

/// A cloud storage account's folder whose sync is not plainly in step: what it needs, and the
/// way to sign in again.
view cloud_row(f: Files, c: device.CloudFolder) {
    row(gap: .related, align: .center, wrap: true) {
        ui.Icon(.cloud, size: .small, secondary: true)
        text(cloud_said(c), role: .caption, secondary: true)
        if c.health == "sign-in" {
            ui.Button("Sign in again", icon: .log_in, size: .small) {
                on press: reconnect_cloud(f, c.account)
            }
        }
    }
}

/// What a cloud folder that is not in step needs, in one line.
fn cloud_said(c: device.CloudFolder) -> Text {
    if c.health == "sign-in" {
        "“{c.name}” needs you to sign in again."
    } else if c.health == "paused" {
        "“{c.name}” is not syncing: its sync is paused."
    } else if c.health == "offline" {
        "“{c.name}” is offline; what is here still opens."
    } else {
        "“{c.name}” could not sync its last changes."
    }
}

/// The field asking for a name: a folder being made, a file, or an entry renamed.
view naming_row(f: Files, s: Session, naming: State<Text>, name: State<Text>) {
    row(gap: .related, align: .center) {
        ui.TextInput(
            bind: name,
            placeholder: if naming == "new" {
                "Name of the new folder"
            } else if naming == "new-file" { "Name of the new file" } else { "New name" },
            entry: true,
            autofocus: true,
        ) {
            on submit(typed): name_it(f, naming, typed).then(set(naming, ""))
            on cancel: set(naming, "")
        }
    }
    if naming == "new-file" and not s.templates.is_empty() {
        row(gap: .tight, align: .center) {
            text("From a template", role: .caption, secondary: true)
            for template in s.templates {
                ui.Button(template, role: .plain) {
                    on press: new_from_template(f, template, name).then(set(naming, ""))
                }
            }
        }
    }
}

/// Does what the name asked of the person is for: makes the folder or the file, or renames the
/// entry.
action name_it(f: Files, naming: Text, typed: Text) uses files, time {
    if let s = f.sessions.first() {
        if workspace_place(s.here)
            and naming != "new"
            and naming != "new-file"
            and entry_at(f, s, naming) == .none {
            return
        }
    }
    if naming == "new" {
        new_folder(f, typed)
    } else if naming == "new-file" { new_file(f, typed) } else { rename_entry(f, naming, typed) }
}

/// The folder as rows, each with its menu.
view entry_list(
    f: Files,
    s: Session,
    entries: List<Entry>,
    naming: State<Text>,
    name: State<Text>,
    canvas: Bool,
) {
    let chosen = if workspace_place(s.here) {
        selected_rows(s, entries).map(e -> e.path)
    } else { s.chosen }
    let preview = if canvas and chosen.len() > 1 { active_path(s, chosen) } else { "" }
    // A move can leave the list tracking a destination in another folder.
    // That path has no row here and never joins a drag or selection command.
    let tracked = if workspace_place(s.here) and chosen.is_empty() {
        s.chosen.filter(p -> parent_of(p) != s.here)
    } else { chosen }
    ui.VirtualList(
        name: "Files",
        multi_select: true,
        in_column: true,
        chosen_values: if tracked.is_empty() { .none } else { .some(tracked) },
    ) {
        on select_value(path: Text): touch_entry(f, path)
        on selected_values(paths: List<Text>): choose(f, paths)
        for e in entries {
            ui.ListItem(value: e.path, keys: ["Ctrl+C", "Ctrl+X", "Delete"]) {
                on shortcut(k): key_on(f, e.path, k)
                // Picked up and dragged, an entry leaves Files as the file itself — with the rest
                // of the chosen entries when it is one of them — for an app beside it to take, or
                // a folder's row here; a press that does not travel still opens it.
                ui.DragSource("", files: row_paths(chosen, e.path), title: e.name) {
                    if e.folder {
                        ui.DropTarget {
                            on drop_files(paths: List<Text>): drop_into(f, paths, e.path)
                            // Held over the row, the folder opens under the hand carrying the
                            // file, so it can be let go among what is inside.
                            on hover: go(f, e.path, carrying: true)
                            entry_row(f, s, e, s.zoom == 0, preview == e.path)
                        }
                    } else {
                        entry_row(f, s, e, s.zoom == 0, preview == e.path)
                    }
                }
                menu: {
                    if e.folder {
                        ui.MenuItem("Open", icon: .folder_open) {
                            on choose: go(f, e.path)
                        }
                    } else {
                        ui.MenuItem("Open", icon: .external_link) {
                            on choose: open_entry(f, e.path)
                        }
                    }
                    ui.MenuItem("Get info", icon: .info) {
                        on choose: inspect(f, e.path)
                    }
                    if workspace_place(s.here) {
                        ui.MenuItem("Share…", icon: .share) {
                            on choose: start_share(f, e.path)
                        }
                        ui.MenuItem("Keep offline", icon: .pin) {
                            on choose: keep_entry(f, e.path, true)
                        }
                        ui.MenuItem("Use automatic storage", icon: .pin_off) {
                            on choose: keep_entry(f, e.path, false)
                        }
                        ui.MenuItem("Free local space", icon: .trash, destructive: true) {
                            on choose: free_entry(f, e.path)
                        }
                        ui.MenuItem("Version history…", icon: .history) {
                            on choose: show_history(f, e.path)
                        }
                    }
                    ui.MenuSeparator()
                    if s.here == "trash" {
                        ui.MenuItem("Restore", icon: .arrow_up_from_line) {
                            on choose: restore_entry(
                                f,
                                if workspace_place(e.path) { e.path } else { e.name },
                            )
                        }
                        ui.MenuItem("Delete permanently", icon: .trash, destructive: true) {
                            on choose: delete_permanently(f, e.path)
                        }
                    } else {
                        if e.folder {
                            ui.MenuItem("Open in Terminal", icon: .terminal) {
                                on choose: open_terminal(f, e.path)
                            }
                        } else if is_archive(e.name) {
                            ui.MenuItem("Extract", icon: .archive) {
                                on choose: extract_entry(f, e.path)
                            }
                            for d in destinations(f, s) {
                                ui.MenuItem("Extract to “{d.name}”", group: "Extract to…") {
                                    on choose: extract_into(f, e.path, d.path)
                                }
                            }
                        } else {
                            ui.MenuItem("Open with…", icon: .external_link) {
                                on choose: find_openers(f, e.path)
                            }
                            ui.MenuItem("Run a shortcut…", icon: .zap) {
                                on choose: find_runners(f, e.path)
                            }
                        }
                        ui.MenuItem("Compress to ZIP", icon: .file_archive) {
                            on choose: if acted_on(f).contains(e.path) {
                                compress_selection(f, true)
                            } else { compress_entry(f, e.path, true) }
                        }
                        ui.MenuItem("Compress to TAR.ZST", icon: .file_archive) {
                            on choose: if acted_on(f).contains(e.path) {
                                compress_selection(f, false)
                            } else { compress_entry(f, e.path, false) }
                        }
                        for d in destinations(f, s) {
                            ui.MenuItem("Move to “{d.name}”", group: "Move to…") {
                                on choose: move_into(f, d.path)
                            }
                        }
                        for d in destinations(f, s) {
                            ui.MenuItem("Copy to “{d.name}”", group: "Copy to…") {
                                on choose: copy_into(f, d.path)
                            }
                        }
                        // Sending this file to another of the person's devices: one offer per
                        // device nearby now, through Nearby Send.
                        for d in f.devices {
                            ui.MenuItem(
                                "Send to {d.name}",
                                group: "Send to nearby device…",
                                icon: .send,
                            ) {
                                on choose: if workspace_place(s.here) {
                                    send_entry(f, e.path, d)
                                } else { send_to(e, d) }
                            }
                        }
                        if f.devices.is_empty() {
                            ui.MenuItem("Send to nearby device…", icon: .send, disabled: true) {
                                on choose: dismiss_notice(f)
                            }
                        }
                        ui.MenuItem("Rename", icon: .pencil) {
                            on choose: set(naming, e.path).then(set(name, e.name))
                        }
                        ui.MenuItem("Copy", icon: .copy, key: "Ctrl+C") {
                            on choose: carry_row(f, e.path, false)
                        }
                        ui.MenuItem("Cut", icon: .scissors, key: "Ctrl+X") {
                            on choose: carry_row(f, e.path, true)
                        }
                        ui.MenuItem(
                            "Move to Trash",
                            icon: .trash_2,
                            destructive: true,
                            key: "Delete",
                        ) {
                            on choose: trash_row(f, e.path)
                        }
                    }
                }
            }
        }
    }
}

/// The same selection the list reports, toggling the card in place without opening it.
fn toggled_paths(chosen: List<Text>, path: Text) -> List<Text> {
    if chosen.contains(path) { chosen.filter(p -> p != path) } else { chosen + [path] }
}

/// A folder as cards, each opening what it stands for: a picture shows the preview the device
/// made of it, and everything else its kind's glyph.
view entry_grid(f: Files, s: Session, entries: List<Entry>, chosen: List<Text>) {
    stack(padding: .section) {
        // A card stands for a resource, and an entry of this device's disk is no resource:
        // the card carries the entry's own words and a press names its path.
        grid(
            min: if s.zoom == 0 {
                8rem
            } else if s.zoom == 2 { 16rem } else if space.compact { 8rem } else { 12rem },
        ) {
            for e in entries {
                let selected = chosen.contains(e.path)
                ui.Card(accessible_name: e.name, selected: selected) {
                    on activate: if e.folder { go(f, e.path) } else { open_entry(f, e.path) }
                    body: {
                        // The menu attaches to the whole stack. Let the filename wrap at
                        // the card's actual width before the grid measures this row.
                        stack(fill) {
                            ui.ContextMenu {
                                ui.MenuItem(
                                    if selected { "Deselect" } else { "Select" },
                                    icon: if selected { .circle_check } else { .circle },
                                ) {
                                    on choose: choose(f, toggled_paths(chosen, e.path))
                                }
                                ui.MenuItem("Open", icon: .external_link) {
                                    on choose: if e.folder {
                                        go(f, e.path)
                                    } else { open_entry(f, e.path) }
                                }
                                if e.folder {
                                    ui.MenuItem("Open in Terminal", icon: .terminal) {
                                        on choose: open_terminal(f, e.path)
                                    }
                                } else {
                                    ui.MenuItem("Open with…", icon: .external_link) {
                                        on choose: find_openers(f, e.path)
                                    }
                                }
                                ui.MenuItem("Copy", icon: .copy, key: "Ctrl+C") {
                                    on choose: carry_row(f, e.path, false)
                                }
                                ui.MenuItem("Cut", icon: .scissors, key: "Ctrl+X") {
                                    on choose: carry_row(f, e.path, true)
                                }
                                ui.MenuItem(
                                    "Move to Trash",
                                    icon: .trash_2,
                                    destructive: true,
                                    key: "Delete",
                                ) {
                                    on choose: trash_row(f, e.path)
                                }
                            }
                            ui.DragSource(
                                "",
                                files: row_paths(chosen, e.path),
                                title: e.name,
                                fill,
                            ) {
                                if e.folder {
                                    ui.DropTarget {
                                        on drop_files(paths: List<Text>): drop_into(
                                            f,
                                            paths,
                                            e.path,
                                        )
                                        // The card opens under a hand that rests on it too, as
                                        // the row does.
                                        on hover: go(f, e.path, carrying: true)
                                        entry_card(s, e)
                                    }
                                } else {
                                    entry_card(s, e)
                                }
                            }
                        }
                    }
                    tools: {
                        ui.Button(
                            if selected { "Deselect {e.name}" } else { "Select {e.name}" },
                            icon: if selected { .circle_check } else { .circle },
                            icon_only: true,
                        ) {
                            on press: choose(f, toggled_paths(chosen, e.path))
                        }
                    }
                }
            }
        }
    }
}

/// A copy or a move from this window: what it does and the entry it is on, how far it has got,
/// and a press that stops it; one that stopped short says why.
view transfer_row(f: Files, t: Transfer) {
    stack(padding: .related) {
        ui.ListRow(
            title: t.label,
            secondary: if t.failed != "" {
                t.failed
            } else if t.total > 0 { "{std.size_of(t.done, t.total, .si)}" } else { t.current },
            mark: if t.failed != "" { .triangle_alert } else { .copy },
        )
        if t.failed == "" {
            ui.ProgressBar(
                value: if t.total > 0 { t.done.to_float() / t.total.to_float() } else { 0.0 },
                label: t.label,
            )
            ui.Button("Stop", icon: .x, role: .plain) {
                on press: stop_transfer(f, t)
            }
        } else {
            row(gap: .related, align: .center, wrap: true) {
                if not t.paths.is_empty() {
                    ui.Button("Start again", icon: .refresh, role: .plain) {
                        on press: retry_transfer(f, t)
                    }
                }
                ui.Button("Dismiss", icon: .x, role: .plain) {
                    on press: dismiss_transfer(f, t)
                }
            }
        }
    }
}

/// One file moving between this device and a nearby one: what it carries and where it stands,
/// with what the person can do about it — save an offer, turn it down, or stop a send.
view nearby_row(f: Files, t: NearbyTransfer) {
    stack(padding: .related) {
        ui.ListRow(
            title: t.name,
            secondary: if t.state == "offered" and t.incoming {
                "From {t.peer}: save it to this device?"
            } else if t.state == "offered" {
                "Waiting for {t.peer} to save it"
            } else if t.state == "sending" {
                "{t.progress}% of the way to {t.peer}"
            } else if t.state == "failed" {
                "Couldn’t move it to or from {t.peer}"
            } else { t.peer },
            mark: if t.incoming { .arrow_down_to_line } else { .arrow_up_from_line },
        )
        if t.state == "offered" and t.incoming {
            row(gap: .related, align: .center, wrap: true) {
                // The folders it may land in, each a choice of its own: saving it takes the
                // folder the person picks.
                for d in f.destinations {
                    ui.Button("Save to {d.name}", icon: .arrow_down_to_line, role: .primary) {
                        on press: accept_nearby(t, d)
                    }
                }
                if f.destinations.is_empty() {
                    text(
                        "No folder on this device can take it yet.",
                        role: .caption,
                        secondary: true,
                    )
                }
                ui.Button("Decline", role: .plain) {
                    on press: decline_nearby(t)
                }
            }
        } else if t.state == "offered" or t.state == "sending" {
            ui.ProgressBar(value: t.progress.to_float() / 100.0, label: t.name)
            ui.Button("Stop", icon: .x, role: .plain) {
                on press: cancel_nearby(t)
            }
        } else if t.state == "failed" {
            ui.Button("Try again", icon: .refresh, role: .plain) {
                on press: retry_nearby(t)
            }
        }
    }
}

/// Use the same kind artwork while the thumbnail is being made and when
/// the device cannot preview the file. Compact cards have one line of space.
view entry_art(e: Entry, zoom: Int) {
    ui.Icon(
        if e.folder { .folder } else { .file },
        file_name: e.name,
        size: if zoom == 0 { .large } else if zoom == 2 { .thumbnail } else { .preview },
        accent: e.folder,
    )
}

/// One entry's card: a picture's preview the device made, or its kind's glyph, and a file's size.
view entry_card(s: Session, e: Entry) {
    let picture = picture_url(s, e)
    let height = if s.zoom == 0 { 3rem } else if s.zoom == 2 { 8rem } else { 5rem }
    stack(fill, gap: .tight) {
        row(height: height, align: .center, distribute: .center) {
            if picture != "" {
                ui.Image(src: picture, alt: e.name, fit: .contain, fill)
            } else {
                entry_art(e, s.zoom)
            }
        }
        ui.Text(
            e.name,
            path: true,
            role: .label,
            lines: if s.zoom == 0 { 1 } else { 2 },
            truncate,
            fill,
        )
        row(gap: .related, align: .center) {
            let ext = extension(e.name)
            ui.Text(
                if e.folder or ext == "" { kind_of(e) } else { ext.upper() },
                role: .caption,
                secondary: true,
                lines: 1,
                truncate,
                fill,
            )
            if not e.folder {
                ui.Text(std.size(e.size, .si), role: .caption, secondary: true, numeric: true)
            }
        }
    }
}

/// A connected cloud account as a panel over the folder: where in the account the person is, what
/// the folder holds, the entries chosen to bring over, and the folder on this computer they land
/// in. A folder opens; a file is chosen, and a press again lets it go.
view cloud_panel(f: Files, s: Session, c: Cloud) {
    stack(padding: .related, gap: .related) {
        row(gap: .related, align: .center, wrap: true) {
            ui.Icon(.cloud, size: .small, secondary: true)
            text("Import from “{c.name}”", role: .label, fill: 1.0)
            ui.Button("Close", icon: .x, role: .plain, size: .small) {
                on press: close_cloud(f)
            }
        }
        if c.error != "" {
            ui.Banner(c.error, kind: .warning, icon: .triangle_alert)
        }
        row(gap: .tight, align: .center, wrap: true) {
            ui.Button("Up", icon: .arrow_up, role: .plain, size: .small) {
                on press: cloud_up(f)
            }
            text(
                if c.folder == "" { "The top of the account" } else { "Inside a folder" },
                role: .caption,
                secondary: true,
            )
        }
        if c.entries.is_empty() and c.error == "" {
            ui.Text("This folder is empty.", role: .caption, secondary: true)
        }
        for item in c.entries {
            if c.chosen.contains(item.key) {
                ui.ListRow(
                    title: item.name,
                    icon: if item.folder { .folder },
                    file_icon: not item.folder,
                    secondary: if item.folder { "Folder" } else { std.size(item.size, .si) },
                    mark: .check,
                ) {
                    on activate: if item.folder {
                        enter_cloud(f, item.key, item.name)
                    } else { choose_cloud(f, item.key) }
                }
            } else {
                ui.ListRow(
                    title: item.name,
                    icon: if item.folder { .folder },
                    file_icon: not item.folder,
                    secondary: if item.folder { "Folder" } else { std.size(item.size, .si) },
                ) {
                    on activate: if item.folder {
                        enter_cloud(f, item.key, item.name)
                    } else { choose_cloud(f, item.key) }
                }
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            text("Imports into “{name_of(s.here)}”", role: .caption, secondary: true, fill: 1.0)
            ui.Button(
                if c.chosen.is_empty() {
                    "Import"
                } else {
                    "Import {c.chosen.len()} into “{name_of(s.here)}”"
                },
                icon: .download,
                role: .primary,
            ) {
                on press: import_cloud(f)
            }
        }
    }
}

/// One entry's row: what it is called, what it holds and when it changed, opening it when pressed.
/// `smaller` draws it as one quiet line, as the smaller zoom step does.
view entry_row(f: Files, s: Session, e: Entry, smaller: Bool, previewed: Bool) {
    ui.ListRow(
        title: e.name,
        emphasized: previewed,
        icon: if e.folder { .folder },
        file_icon: not e.folder,
        picture: if smaller { "" } else { picture_url(s, e) },
        meta: if not space.compact and not s.columns { e.modified },
        value_digits: if not space.compact and not s.columns { 9 } else { 0 },
        wrap_title: space.compact or s.columns,
        value: if e.folder { "" } else { std.size(e.size, .si) },
        dense: smaller,
    ) {
        // A preview of what it is, where the device made one from the entry as it stands: the row
        // leads with it, so a folder of photographs reads as photographs, as the grid does. The
        // smaller step draws one quiet line, so it keeps its glyph.
        on activate: if e.folder { go(f, e.path) } else { open_entry(f, e.path) }
    }
}

/// Opens the app `app_key`, as pressing its row does, and says it started; an app that does not
/// start says so in the system's own notice, where the launch was refused.
action open_app(f: Files, app_key: Text) {
    let s = f.sessions.first() ?? f.sessions.insert(Session())
    let named = match device.apps.installed.find(a -> a.key == app_key) {
        .some(found) => found.name,
        .none => app_key,
    }
    s.notice = "Opening “{named}”…"
    session.open_app(app_key)
}

/// The apps this workspace runs, each opening on its own: what the Applications place shows.
view applications(f: Files) {
    let apps = device.apps.installed
    if apps.is_empty() {
        ui.EmptyState(
            "No apps yet",
            icon: .store,
            message: "An app this workspace installs stands here, one press from opening.",
        )
    } else {
        let pending = apps.filter(a -> a.pending != .none)
        let reason = pending.first()?.pending
        let shared = pending.len() > 1 and pending.all(a -> a.pending == reason)
        if shared {
            ui.Banner("Why is an app pending? {reason ?? ""}", kind: .warning, icon: .cloud_off)
        }
        ui.VirtualList(name: "Applications", in_column: true) {
            for a in apps.sort_by(x -> x.name.lower()) {
                ui.ListItem(value: a.key) {
                    ui.ListRow(
                        title: a.name,
                        secondary: if shared { a.category } else { a.pending ?? a.category },
                        meta: if shared and a.pending != .none { "Pending" },
                        icon: a.icon,
                    ) {
                        on activate: open_app(f, a.key)
                    }
                }
            }
        }
    }
}

/// The files opened recently, each opening again.
view recent_files(f: Files, s: Session) {
    if f.recent.is_empty() {
        ui.EmptyState("No recent files", icon: .clock)
    } else {
        ui.VirtualList(name: "Recent files", in_column: true) {
            for r in f.recent.sort_by(x -> x.opened, desc) {
                ui.ListItem(value: r.path) {
                    ui.ListRow(
                        title: r.name,
                        secondary: if r.gone {
                            "Gone: it was moved, renamed or deleted since you opened it."
                        } else { r.path },
                        icon: if r.gone { .triangle_alert },
                        file_icon: not r.gone,
                        meta: r.opened,
                    ) {
                        on activate: if r.gone { check_recent(f) } else { open_entry(f, r.path) }
                        trailing: {
                            row(gap: .related, align: .center, wrap: true) {
                                if not r.gone {
                                    ui.Button("Containing folder", icon: .folder, size: .small) {
                                        on press: show_containing(f, r.path)
                                    }
                                }
                                ui.Button("Remove", icon: .x, size: .small, role: .destructive) {
                                    on press: forget_recent(f, r.path)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The selection and clipboard stay in reach below the scrolling folder.
view selection_bar(
    f: Files,
    s: Session,
    selected_entries: List<Entry>,
    naming: State<Text>,
    name: State<Text>,
) {
    let roomy = space.width_class == .expanded or space.width_class == .wide
    stack(gap: .none) {
        divider()
        row(gap: .related, align: .center, padding: .related) {
            if not selected_entries.is_empty() {
                stack(gap: .tight, max: if roomy { 10rem } else { 6rem }) {
                    ui.Text(
                        if selected_entries.len() == 1 {
                            "1 selected"
                        } else { "{selected_entries.len()} selected" },
                        role: .label,
                        lines: 1,
                        truncate,
                    )
                    if selected_entries.len() > 1 and roomy {
                        let total_bytes = selected_entries.map(e -> e.size).sum()
                        text(std.size(total_bytes, .si), role: .caption, secondary: true)
                    }
                }
                ui.Toolbar(fill) {
                    ui.ToolbarSpacer()
                    ui.ToolbarButton("Copy", icon: .copy, labelled: roomy, priority: 20) {
                        on press: copy(f)
                    }
                    ui.ToolbarButton("Cut", icon: .scissors, priority: 10) {
                        on press: cut(f)
                    }
                    if not s.carrying.is_empty() {
                        ui.ToolbarButton(
                            if s.cutting {
                                "Move {s.carrying.len()} here"
                            } else { "Paste {s.carrying.len()} here" },
                            icon: .clipboard_paste,
                            priority: 25,
                        ) {
                            on press: paste(f)
                        }
                    }
                    ui.ToolbarButton("Compress", icon: .file_archive, priority: 5) {
                        on press: compress_selection(f, true)
                    }
                    if selected_entries.len() == 1 {
                        if let single = selected_entries.first() {
                            ui.ToolbarButton(
                                "Rename",
                                icon: .pencil,
                                labelled: roomy,
                                priority: 18,
                            ) {
                                on press: set(naming, single.path).then(set(name, single.name))
                            }
                        }
                    }
                    ui.ToolbarButton("Move to Trash", icon: .trash_2, priority: 8) {
                        on press: trash_entries(f, acted_on(f))
                    }
                }
                ui.Button("Clear", icon: .x, icon_only: true, role: .plain) {
                    on press: clear_selection(f)
                }
            } else if not s.carrying.is_empty() {
                spacer()
                ui.Button(
                    if s.cutting {
                        "Move {s.carrying.len()} here"
                    } else { "Paste {s.carrying.len()} here" },
                    icon: .clipboard_paste,
                    role: .primary,
                ) {
                    on press: paste(f)
                }
            }
        }
    }
}

/// Action bar shown when viewing Trash: restore selected items or empty Trash permanently.
view trash_bar(f: Files, s: Session) {
    row(gap: .related, align: .center, padding: .related, wrap: true) {
        if s.selected != "" {
            ui.Button("Restore", icon: .arrow_up_from_line, size: .small, role: .primary) {
                on press: restore_entry(
                    f,
                    if workspace_place(s.selected) { s.selected } else { name_of(s.selected) },
                )
            }
        }
        ui.Button("Empty Trash", icon: .trash, size: .small, role: .destructive) {
            on press: empty_trash(f)
        }
    }
}

view table_excerpt(sample: TableSample, e: Entry) {
    ui.Sheet(
        name: .some(e.name),
        columns: sample.columns,
        rows: sample.rows,
        preview: true,
        row_height: .some(28.0),
        sizes: [],
        cells: sample.cells.map(c -> .cell(cell: c.address, text: c.text)),
        editable: false,
        fill,
    )
}

// Show only the excerpt already read for the current selection. Keep
// source literal and selectable, even for markup and incomplete JSON.
view text_excerpt(s: Session, e: Entry, placement: ExcerptPlacement, room: Float) {
    let canvas = placement == .canvas
    let short = placement == .below_list
    let ext = extension(e.name)
    if ext == "txt" or ext == "md" {
        let words = s.words.replace("\r\n", "\n")
        if short {
            let lines = words.split("\n").len().to_float()
            let columns = (space.width - 3.0).max(1.0) * 1.8
            let measure = (lines + words.len().to_float() / columns) * 1.5
            scroll(height: 1rem * measure.clamp(9.0, room)) {
                prose_excerpt(words, ext == "md")
            }
        } else if not canvas and (words.len() > 240 or words.split("\n").len() > 8) {
            scroll(height: 14rem) {
                prose_excerpt(words, ext == "md")
            }
        } else {
            prose_excerpt(words, ext == "md")
        }
    } else {
        // The editor fits the actual lines up to the available height.
        // Allow for the text insets and 1.5rem per line.
        ui.CodeEditor(
            bind: s.words,
            language: if ext == "rs" {
                .rust
            } else if ext == "tl" {
                .tilolang
            } else if ext == "json" { .json } else if ext == "toml" { .toml } else { .plain_text },
            read_only: true,
            gutter: canvas,
            min_lines: 3,
            max_lines: ((room - 2.0) / 1.5).to_int().max(5),
        )
    }
}

// A short opening line separated by a blank line reads as a title.
// Never interpret file content as UI markup or load embedded links.
view prose_excerpt(words: Text, markdown: Bool) {
    let first = words.slice(0, words.len().min(82)).split("\n").first() ?? ""
    let heading = markdown and first.starts_with("# ") and first.trim() != "#"
    let separated = words.starts_with(first + "\n\n")
    if first.len() <= 80 and first.trim() != "" and (heading or separated) {
        let title = if heading { first.slice(2, first.len()) } else { first }
        let body = words.slice(
            (first.len() + if separated { 2 } else { 1 }).min(words.len()),
            words.len(),
        )
        stack(gap: .sibling) {
            ui.Text(title, role: .heading)
            if body != "" {
                ui.Text(body)
            }
        }
    } else {
        ui.Text(words)
    }
}

/// The inspector and column browser show the same excerpt. A current
/// thumbnail can stand in while the full preview is being read.
view file_excerpt(s: Session, e: Entry, placement: ExcerptPlacement, room: Float) {
    let short = placement == .below_list
    let thumbnail = picture_url(s, e)
    if s.previewed == e.path and s.table != .none {
        if let sample = s.table {
            layers(height: (room * space.rem).min(sample.rows.to_float() * 28.0 + 16.0) * 1dp) {
                table_excerpt(sample, e)
            }
        }
    } else if s.previewed == e.path and s.preview == .none and s.words != "" {
        text_excerpt(s, e, placement, room)
    } else {
        let url = if s.previewed == e.path { s.preview?.url ?? thumbnail } else { thumbnail }
        if url != "" {
            if short {
                layers(height: 1rem * room) {
                    ui.Image(src: url, alt: e.name, fit: .contain, fill)
                }
            } else {
                ui.Image(src: url, alt: e.name, fit: .contain, aspect: 3 / 2)
            }
        }
    }
}

/// Miller-style multi-column view: parent folder on the left, current folder in the center, and
/// selected subfolder or file preview on the right.
view entry_columns(
    f: Files,
    s: Session,
    entries: List<Entry>,
    naming: State<Text>,
    name: State<Text>,
) {
    let parent = parent_of(s.here)
    let parent_entries: List<Entry> = if not at_top(f) {
        if workspace_place(parent) {
            shown(workspace_entries(parent), s)
        } else if let l = s.listings.find(x -> x.path == parent) { folder_shown(l) } else { [] }
    } else { [] }
    let active = active_path(s, selected_rows(s, entries).map(e -> e.path))
    let picked = entries.find(e -> e.path == active)
    let child_entries: List<Entry> = if let e = picked {
        if e.folder {
            if workspace_place(e.path) {
                shown(workspace_entries(e.path), s)
            } else if let l = s.listings.find(x -> x.path == e.path) { folder_shown(l) } else { [] }
        } else { [] }
    } else { [] }
    row(gap: .related, fill: 1.0) {
        if not at_top(f) and not parent_entries.is_empty() {
            stack(fill: 0.85) {
                row(padding: .tight) {
                    text(name_of(parent), role: .caption, secondary: true)
                }
                ui.VirtualList(name: "Parent folder", in_column: true) {
                    for pe in parent_entries {
                        ui.ListItem(value: pe.path) {
                            if pe.path == s.here {
                                ui.ListRow(
                                    title: pe.name,
                                    icon: if pe.folder { .folder },
                                    file_icon: not pe.folder,
                                    mark: .chevron_right,
                                    dense: true,
                                ) {
                                    on activate: if pe.folder {
                                        go(f, pe.path)
                                    } else { open_entry(f, pe.path) }
                                }
                            } else {
                                ui.ListRow(
                                    title: pe.name,
                                    icon: if pe.folder { .folder },
                                    file_icon: not pe.folder,
                                    dense: true,
                                ) {
                                    on activate: if pe.folder {
                                        go(f, pe.path)
                                    } else { open_entry(f, pe.path) }
                                }
                            }
                        }
                    }
                }
            }
        }
        stack(fill: 1.2) {
            row(padding: .tight) {
                text(name_of(s.here), role: .caption, secondary: true)
            }
            entry_list(f, s, entries, naming, name, false)
        }
        stack(fill: 1.0) {
            if let e = picked {
                if e.folder {
                    row(gap: .tight, align: .center, padding: .tight) {
                        text(e.name, role: .caption, secondary: true, fill: 1.0)
                        ui.Button("Open", icon: .folder_open, size: .small, role: .plain) {
                            on press: go(f, e.path)
                        }
                    }
                    if child_entries.is_empty() {
                        ui.EmptyState(
                            "Folder preview",
                            icon: .folder,
                            message: "Open to browse contents.",
                        )
                    } else {
                        ui.VirtualList(name: "Selected folder", in_column: true) {
                            for ce in child_entries {
                                ui.ListItem(value: ce.path) {
                                    ui.ListRow(
                                        title: ce.name,
                                        icon: if ce.folder { .folder },
                                        file_icon: not ce.folder,
                                        value: if ce.folder {
                                            ""
                                        } else { std.size(ce.size, .si) },
                                        dense: true,
                                    ) {
                                        on activate: if ce.folder {
                                            go(f, ce.path)
                                        } else { open_entry(f, ce.path) }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    stack(gap: .related, padding: .related) {
                        text(e.name, role: .label)
                        row(gap: .tight, align: .center) {
                            text(kind_of(e), role: .caption, secondary: true)
                            text(std.size(e.size, .si), role: .caption, secondary: true)
                        }
                        ui.Swapped(shown: e.path) {
                            file_excerpt(s, e, .beside_list, 17.0)
                        }
                        ui.Button("Open", icon: .external_link, role: .primary, size: .small) {
                            on press: open_entry(f, e.path)
                        }
                    }
                }
            } else {
                ui.EmptyState(
                    "Select an item",
                    icon: .columns_2,
                    message: "Choose a file or folder to preview it here.",
                )
            }
        }
    }
}

/// Grants others have shared with this person across connected workspaces.
fn shared_grants() -> List<workspace.AccessEntry> {
    workspace.access.workspaces
        .flat_map(w -> w.grants)
        .filter(entry -> entry.path != "" and not entry.granted_by_you)
        .sort_by(entry -> entry.path)
}

/// Files and folders others have shared with you.
view shared_files(f: Files, s: Session) {
    let grants = shared_grants()
    if grants.is_empty() {
        ui.EmptyState(
            "Nothing shared with you yet",
            icon: .users,
            message: "Files and folders others share with you.",
        )
    } else {
        ui.VirtualList(name: "Shared with me", in_column: true) {
            for g in grants {
                ui.ListItem(value: g.id) {
                    ui.ListRow(
                        title: name_of(g.path),
                        secondary: if g.granted_by_name != "" {
                            "Shared by {g.granted_by_name} ({g.allows})"
                        } else { g.allows },
                        icon: .users,
                        meta: g.path,
                    ) {
                        on activate: go(f, parent_of(g.path))
                        trailing: {
                            ui.Button(
                                "Open folder",
                                icon: .folder_open,
                                size: .small,
                                role: .plain,
                            ) {
                                on press: go(f, parent_of(g.path))
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What is chosen: its kind, its size, when it changed and where it stands, and the picture or
/// the first words a file holds. Small selections show each name alongside their combined size.
view inspected(
    f: Files,
    s: Session,
    picked: Option<Entry>,
    chosen_entries: List<Entry>,
    shown_count: Int,
    breadcrumb_bar: Bool,
) {
    if chosen_entries.len() > 1 {
        let total_size = chosen_entries.map(e -> e.size).sum()
        let folder_count = chosen_entries.filter(e -> e.folder).len()
        let file_count = chosen_entries.len() - folder_count
        stack(gap: .group) {
            text("{chosen_entries.len()} items selected", role: .title)
            ui.PropertyList {
                ui.Property("Total size", std.size(total_size, .si))
                if folder_count > 0 {
                    ui.Property("Folders", "{folder_count}")
                }
                if file_count > 0 {
                    ui.Property("Files", "{file_count}")
                }
            }
            // Keep small selections identifiable even after scrolling away from the files.
            if chosen_entries.len() <= 8 {
                stack(gap: .sibling) {
                    for entry in chosen_entries {
                        row(gap: .related, align: .center) {
                            ui.Icon(
                                if entry.folder { .folder } else { .file },
                                file_name: if not entry.folder { entry.name },
                            )
                            ui.Text(entry.name, path: true, fill, lines: 2, truncate)
                        }
                    }
                }
            }
        }
    } else if let e = picked {
        stack(gap: .group) {
            ui.Swapped(shown: e.path) {
                stack(gap: .sibling) {
                    row(gap: .related, align: .center) {
                        ui.Icon(
                            if e.folder { .folder } else { .file },
                            file_name: if not e.folder { e.name },
                            size: .large,
                            accent: true,
                        )
                        ui.Text(e.name, path: true, role: .title, fill, lines: 4)
                    }
                    // Leave space for Open, the file properties and access.
                    file_excerpt(s, e, .beside_list, (space.height - 30.0).clamp(20.0, 29.0))
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                if s.here == "trash" {
                    ui.Button("Restore", icon: .arrow_up_from_line, size: .small, role: .primary) {
                        on press: restore_entry(
                            f,
                            if workspace_place(e.path) { e.path } else { e.name },
                        )
                    }
                    ui.Button(
                        "Delete permanently",
                        icon: .trash,
                        size: .small,
                        role: .destructive,
                    ) {
                        on press: delete_permanently(f, e.path)
                    }
                } else {
                    ui.Button(
                        if e.folder { "Open folder" } else { "Open" },
                        icon: if e.folder { .folder_open } else { .external_link },
                        size: .small,
                        role: .primary,
                    ) {
                        on press: if e.folder { go(f, e.path) } else { open_entry(f, e.path) }
                    }
                    if not folder_place(s.here) {
                        ui.Button("Copy", icon: .copy, size: .small) {
                            on press: carry_row(f, e.path, false)
                        }
                        ui.Button("Trash", icon: .trash_2, size: .small, role: .destructive) {
                            on press: trash_row(f, e.path)
                        }
                    }
                }
            }
            ui.PropertyList {
                ui.Property("Type", kind_of(e))
                if not e.folder {
                    ui.Property("Size", std.size(e.size, .si))
                }
                if let x = s.facts {
                    if x.width > 0 {
                        ui.Property("Dimensions", "{x.width} × {x.height} px")
                    }
                    if x.duration > 0 {
                        ui.Property("Duration", playing_time(x.duration))
                    }
                    if x.pages > 0 {
                        ui.Property("Pages", "{x.pages}")
                    }
                    if x.codec != "" {
                        ui.Property("Codec", x.codec)
                    }
                    if x.container != "" and x.container != x.codec {
                        ui.Property("Container", x.container)
                    }
                }
                ui.Property("Modified", e.modified)
                ui.Property("Location", parent_of(e.path), copyable: true)
                if e.original != "" {
                    ui.Property("Came from", e.original, copyable: true)
                }
            }
            ui.Section("Access") {
                access_list(
                    entries: access_reaching(e.path),
                    empty: if e.folder {
                        "No app or person was given this folder."
                    } else { "No app or person was given this file." },
                )
                if workspace_place(s.here) {
                    row(gap: .related, align: .center, wrap: true) {
                        ui.Button("Share…", icon: .share, size: .small) {
                            on press: start_share(f, e.path)
                        }
                        ui.Button("Version history…", icon: .history, size: .small) {
                            on press: show_history(f, e.path)
                        }
                    }
                }
            }
            keeping(f, s, e)
        }
    } else {
        stack(gap: .group) {
            if folder_place(s.here) {
                // Describe only the entries already on screen. A first reading can still be
                // in flight, and hidden files and unloaded pages are not part of this count.
                ui.Swapped(shown: s.here) {
                    stack(gap: .group) {
                        // At smaller widths the navigation bar already names the folder.
                        if breadcrumb_bar {
                            row(gap: .related, align: .center) {
                                ui.Icon(.folder, size: .large, accent: true)
                                ui.Text(name_of(s.here), path: true, role: .title, fill, lines: 4)
                            }
                        }
                        if shown_count > 0 or s.here != "" {
                            ui.PropertyList {
                                if shown_count > 0 {
                                    ui.Property("Items shown", "{shown_count}")
                                }
                                if s.here != "" {
                                    ui.Property("Location", s.here, copyable: true)
                                }
                            }
                        }
                    }
                }
                ui.Section("Access") {
                    access_list(
                        entries: access_reaching(s.here),
                        empty: "No app or person was given this folder.",
                    )
                }
            } else {
                text("Select a file to see what it is.", role: .caption, secondary: true)
            }
        }
    }
}
