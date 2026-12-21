# Components

There's one set of UI components for every app and the shell (AGENTS.md, principle 5).
tilolang uses exactly those, and anything built from them composes further. The native look
isn't compiler magic: it's `std`, a library written in tilolang on the same components.

## 1. A component is a described widget

Each ui-core widget has a description generated from its Rust definition
(`#[derive(Component)]`, catalogue in `crates/ui/ui-graph/components.json`), so it can't drift:

| Part | Is | Example (`ListRow`) |
|---|---|---|
| Props | typed values | `title: Text`, `secondary: Option<Text>`, `selected: Bool` |
| Slots | typed child content | `trailing: View`, `avatar: View<Avatar>` |
| Events | data, never closures: an action reference or a view-state update | `activate`, `swipe(action)` |
| Bindings | two-way to a field, with the right merge (text is spliced, never replaced) | `TextInput.value <-> Text` |
| Own state | scroll, selection, caret, expansion | becomes view state, so presence and resuming work for every component |
| Semantics | accessibility role, test id, the resource shown | carried through |

The compiler reads the catalogue as the package `ui`:

```
view contact_row(c: Contact) {
    ui.ListRow(title: c.name, secondary: c.email, avatar: { ui.Avatar.person(c.person) }) {
        trailing: { ui.Badge(c.unread) }
        on activate: open(c)
    }
}
```

- Props, slots and events are checked against the real widget, with its doc text in errors.
- A view's fit follows it into a slot: `fill`, `min:`, `max:` and `aspect:` written on the
  call hold in a component's body slot as in a `stack`'s, so `ui.Card { body: { mail.inbox(m,
  fill) } }` is the card's height, not one line (`layout.md` §2).
- Props are the language's values: `List<T>` and `Set<T>` take a list or a set of what they
  hold; `Map<Text, V>` takes a map field read whole (`ui.Reactions(reactions: m.reactions)`).
  An action list is the host's, filled from the type's declarations, and a view never reads one
  back (`actions(r)` is an error there, E047). The wire can splice a list prop in place
  (`SpliceProp`). A collection is not a component's prop yet: it goes to a view's
  `Collection<T>` parameter, live, until the host follows a collection prop item by item.
- A new ui-core widget is usable from tilolang as soon as it lands.
- One generic adapter turns descriptions into widgets and patches. There's no per-widget
  mapping, and Rust apps can use the same descriptions.
- Bindings are the description's, so `bind:` works on any component that declares one
  (`ui.TextInput(bind: t.title)`, `ui.Checkbox(bind: t.done)`, `ui.DatePicker(bind: t.due)`,
  `ui.RichInput(bind: t.notes)`), with the type and the merge it declares; no widget has binding
  code of its own. A component may declare several bindings, and `bind:` takes the one whose
  type the bound place has. A binding a description declares to take a case (`ui.EnumField`'s
  `value`) takes a field of any enum the app declares, whose cases are what the field offers;
  the app names the cases it offers in the description's slot, and a pick is the case's name.
  A primitive that is a component (`text`, `input`, `checkbox`, ...)
  is its shorter name and nothing else.
- `bind:` is the one way a control edits a place: the binding's own name is no argument, so
  `ui.TextInput(value: n.title)` and `input(value: query)` are errors saying to write
  `bind: n.title` and `bind: query`. What a control *shows* is `value:`: the value the view
  gives it, which the control does not write back. A control that shows a value the view does
  not hold declares a `change` event, and the person's change runs the view's own action:
  `ui.Slider(value: volume, label: .some("Volume")) { on change(v): device.set_volume(sound, v) }`.
  The same `value:` shows a read-only `ui.BlockEditor`'s text (`ui.BlockEditor(x.notes)`) and a
  row's trailing figure (`ui.ListRow(title: c.name, value: "12")`).
- A form a view builds from a list binds each row's control to its own place of one
  `List<Text>` of view state: `state typed: List<Text> = []` and
  `ui.TextInput(bind: typed.at(i))` for the row `i`. Each place holds what was typed there,
  whatever order the rows are typed in, and the action the form submits takes the whole list:
  `on press: join(n, typed)`.
- A box bound to a value writes that field when it is pressed, unless the view names what a
  press means: `ui.Checkbox(bind: t.done) { on check: check(t) }` and
  `row(t.title, checkbox: t.done, check: check(t))` show the field and run the app's action,
  so completing a task completes what is under it in the same step, one undo, and history
  records the flag the app's action set.
- The keyboard stays with the field the person put it in until the view moves it. `blur()` is an
  action that ends that field's edit (`on press: blur()`), and an editor the view rebuilds for
  another record — a deck's next slide in its notes editor — lets the keyboard go on its own,
  so what the person types next never lands in a record they did not choose.
- A control takes the key that answers its press, as an action takes the key that runs it:
  `ui.Button("Basic", key: "Ctrl+1") { on press: set(mode, 0) }` fires the same handler a click
  does while the window has the keyboard, and the button shows the shortcut beside its label.
  Only the controls a view draws now answer: one inside an `if` that is false takes nothing.
  Two controls of one view cannot answer the same key, and a control that only sets view state
  cannot answer one an action of the window answers, which the checker refuses.
- A document's running text is placed like any other component:
  `ui.BlockEditor(bind: doc.body, placeholder: "Write")`. It declares a binding to the field as
  a `RichText` (`rich`, its paragraphs) and to a Markdown `Text` field (`markdown`, the same
  text round-tripped), and edits the one the view bound; a change from elsewhere shows when the
  person is not typing there. The view places the editor; no marker on a field says which
  control draws it. `links:` names the resources its `[[` picker offers, which the editor is given
  as the references they are and what each reads as now, so a resource renamed later reads by its
  new title wherever it was linked; choosing one writes a reference in the text, which is what
  `linked(r)` reports the resource by. A picker over a collection reads the resources while it is
  open, and only what it shows: the view keeps the picker's state (`on links_open(open)` and
  `on links_query(text)`) and answers it with a query of what is typed,
  `links: if linking { nb.notes.matching(text).take(48) } else { [] }`, so a keystroke in the
  document reads no note and the picker reads the page it offers. `commands:` adds the view's
  own `/` commands, each reported as `command` by its label when chosen, and `slash:` names the
  ones only the editor can carry out (`image`, `page`), reported as `slash_image` and
  `slash_page`: the view chooses the file, or makes the page the block's words name;
  `headings` is told the document's headings as they change — their words, and the level each
  stands at beside them, so
  a heading reads as its words and never as the `#`s a writer typed — and `reveal` (`"3:1"`: the
  heading's place among the document's headings, then a count the view changes with each ask)
  shows that heading and puts the caret at its start — what a map of the headings
  beside the document (`std.headings`) asks for when a row is chosen; and a picture the body holds (`tilo-blob://…`) shows
  through the window's own content store, as every described component's pictures do.


Some components *attach*: `ui.ContextMenu`, `ui.HoverToolbar` and `ui.Swipe` draw nothing where
a view puts them and give the view they stand in a menu, a toolbar shown on hover and focus, or
a swipe. A layout runs the menu a view places in it, anywhere in that layout and wherever nothing
the press landed on took it; a list item holds its row's three wherever the row's layout puts
them — through its stacks, rows, grids and calls — while what a component of its own meaning holds
(a card, a section) stays that component's. Its menu ends with each of the item's actions the row's menu
did not place, so every action stays reachable, and then the system's Export and Copy link, on
every resource's row, menu and window bar, so no app writes its own. Export saves the resource
as a file where the person says: the Markdown its app says it exports as (a `fn export(x: T) ->
Text` of the type's package, as Chat's conversations say theirs), else its document body (its
rich text) in Markdown under its title, else everything it holds as JSON. Copy link puts the link
other devices and people open the resource by on the clipboard. They all run in the app window.

## 2. Views are components

A tilolang `view` is a component: typed parameters are props (a `Collection<T>`, `Set<T>` or
`Map<V>` parameter is handed the field live, never copied, and a loop over it follows its
inserts and removals), view parameters are parts, action parameters are events, and it declares
its own view `state`. Other packages' views are used like `ui.*` ones.

A caller fills a view the way it fills a `ui.*` component:

- **Options with defaults.** A parameter may take a default (`online: Bool = false`), which a
  call that leaves it out gets; an optional event defaults to `.none`.
- **Parts.** The call's block fills the view's `View` parameters: a section named after one
  (`aside: { ... }`) fills that one, and the rest of the block fills the content parameter (the one
  called `content`, else the first). A part the call leaves out is empty.
- **Events as data.** An `on` clause answers the action parameter it names: `on message: ...`
  gives `on_message`. A clause that takes a value answers a function parameter with it:
  `on pick(x): set(chosen, x)` gives `on_pick: (Text) -> Action` the lambda `x -> set(chosen, x)`.
  The view runs what it was given; it never holds a closure of the caller's.

```
/// A person as a card: what the caller adds under them, and a button to message them.
view person_card(
    name: Text,
    role: Text,
    online: Bool = false,
    extra: View,
    on_message: Option<Action> = .none,
) {
    ui.Card(title: name) {
        row(gap: .related, align: .center) {
            ui.Avatar(name: name)
            ui.Text(role, role: .caption, secondary: true)
        }
        extra
        if let message = on_message {
            ui.Button("Message", icon: .send) {
                on press: message
            }
        }
    }
}

person_card("Ada Lovelace", "Leads the release", online: true) {
    ui.Chip("Design", icon: .tag)
    on message: set(last, "You messaged Ada")
}
```

A view that takes such parameters expands where it is called, as a `template view` does: its
nodes are the caller's, and its own `state` is kept per call. A view of values only is a boundary
of its own, rendered again only when what it read or its arguments changed.

## 3. Native by default, as a library

`std` builds the standard shapes from `ui.*`: lists with headers filled from the resource's
actions, context menus and swipes, undo after destructive actions, empty states, documents,
pages, forms. It relies on general language features any author can use:

- the host's surfaces on what the type declares: the window's bar and its one menu, and an
  item's context menu and swipe, each action with its label, icon and role;
- the viewer's and others' lenses, for presence;
- `open`, `close` and strips;
- resource metadata: title field, type name, icon.

An app that needs something `std` doesn't do composes `ui.*` directly and loses nothing native.

A window that is only a list is `std.browse`: it takes the resource its window is of, the items,
the places and the sorts — the fields the app names as orders, `sorts: [Note.title]` — and writes
that window the standard way: the place and order chosen as its state, the list that one query
finds, the title and count naming the place, the empty state, the entry that adds an item, and the
pane beside the list when the rows open there — the list alone listing for the whole window until
one is opened. The app names a field, never the order's spelling:
the compiler checks the reference, and the order it asks (`sort:title`, `sort:-received`) is
built from the field where the sort is declared, so the menu and the query cannot disagree. It
draws what the caller named and never reads a shell off the type; `opens` is the one fact it takes
from the type, and a window whose rows open in front of it states `opens: false`. An app whose
window is more than this — a sidebar of its own, rows that group or nest — composes `std.list`,
`std.places` and `std.sorts` itself.

A list groups without a second widget: the row a list draws takes `group:`, naming the item's
key, and the list draws a section band for each run of items that names the same key and holds
it at the top while its items scroll past. The heading is the key itself, presented as a value of its kind is
(a day as Today, Tomorrow, a weekday; a word as it is written), never a string an app formats.
Items that name no key stand under `ungrouped:`, in the order the caller gave them; a place that
groups nothing says so per item (`group: x -> if by_day { x.due } else { .none }`), from what the
place says and never a walk over the list. Only the rows in view are built and asked for their
group, so a heading costs nothing on a long list. `tail:` names the items done with: they stand
last under `tail_title`, folded away until the person presses the band, and a list that folds
nothing away answers `tail: x -> false`, giving no heading and no clause. The block names the
item and who else is at it; the row names the item it stands under (`parent:`) and the one just
over it (`above:`), so a child leaves out what its parent already says:

```
std.list(shown, tree: true, ungrouped: .some("No day")) { (t, at) ->
    ui.ListItem(item: t, presence: at, group: t.due, tail: t.folded, parent: t.parent) {
        task_row(t, t.parent)
    }
}
```

A key the platform has no words for — a case of an enum, a resource reference — is grouped by the
text the caller reads off it (`group: x -> .some(x.status.label())`): the heading is the text the
platform draws, so the runs are the runs of that text.

The same bands serve mail and chat grouped by day. `ui.VirtualList` and `ui.ListItem` carry it
(`group:` and `tail:` on a row, `tail_title:` on the list), so a view composed from `ui.*`
groups as `std.list` does: the app names its own grouping, nesting and fold, and `std` adds no
parameters of its own for them.

A list and a card grid hold a selection the keyboard moves: the arrows go a row or a card at a
time, Home and End to the ends and the page keys screen by screen, and the selection stays where
the person can see it. Enter runs the item's own `activate`; the edit key (`F2`) and Delete
report the item through the list's or grid's `edit` and `delete` events, which the view binds to
its own actions, so an app writes no key handler. A reader is told which item is selected while
the control keeps the keyboard.

A row that carries an item's own document says so with `detail:`, and opens where it stands: the
press grows the row into the document under it, the list keeps the scroll and lays out around it,
and the row stays a row of the list it is in. One row stands open at a time, Escape and a press
outside close it, and a row that leaves the list — a place switched, a filter, a sync — closes
with it, so the open item is always one of the items on screen. A window re-renders its list as
its place, its filter or its rows change, and the item stays open across that: `open:` carries
the item access open, `opened:` reports the item the person opened, `closed:` that it closed
(pressing the open row again, Escape, a press beside it, or its item leaving the list), and the
view keeps it as its own state — `std.list` does that for its person.

A list that opens its rows elsewhere instead — in a pane beside it, a window of its own — leaves
`detail:` out and answers its `on activate`. Which rows carry one is the list's: `std.list` sets
it where the view gives one, and `std.browse` puts the pane beside the list when the caller says
its rows have a window of their own: the pane stands there once a row is opened, and until then
the list lists for the whole window.

A window asked to show an item — a reference pressed, an agent's suggestion taken up, a capture
staging what a scenario made — puts the question to its own view: `on show(x: Task): <action>`
states what showing an item of `Task` means here, as the action to apply in the view's state,
computed from the item alone. A list states the two things a person does with it by hand:

```
on show(x: Task): set(place, place_of(x)).then(set(opened, x))
```

`place_of` is the app's own function, answering which of the places the window offers holds the
item; the effect is that the item's row opens where it stands and the window follows it to that
place. A view that states nothing opens the item's own page (`default view`), and a type the view
does not answer for opens there too. The app says what showing an item means in its window; the
shell never guesses a place from a row's shape, so a scenario that returns a task lands in the
list that holds it, not on a page over a place the person was not looking at.

A window's places are opened the same way. `on show week: set(place, "week")` names a place of
the window and the action that takes the view there; `on show inbox "Task inbox": ...` gives it
words of its own where the name does not say them. The action runs over the view's own
parameters, so a place may also act on what the window shows (`on show print: set(place,
"print").then(leave_handed(p))`). The host publishes each place of a type's default view as
an action on every resource of the type (`show-week` on the Calendar's root, `show-merging` on
each comparison of Diff & Merge), labelled in the reader's language, so the launcher, the
palette, an agent and a script open the window at the place by the same address. The action is
the system's `open` of the resource through the place: a window not showing the resource opens
it on its default view first, then goes to the place. An open nobody pressed (an agent's, a
script's) leaves the page the person looks at: the window says what opened, and its Show goes
there. The window answers it by
applying the action in its own view state, the person's alone, so opening Tasks moves nobody
else's window and changes nothing in the workspace. A place is not a view of its own: the
window keeps its sidebar, bar and history, and the person moves on from the place as from any
other.

## 4. Customizing a component: a ladder

How deeply a view may make its UI its own, from saying nothing to shipping Rust. Each rung is a
superset of the one before it: a view that composes `ui.*` directly, or draws a shape itself,
keeps everything the rungs above give it — native behaviour, accessibility, theming, motion and
reduced motion. There is no second rendering path to fall behind. Most needs stop at rung 1 or 2,
and hot paths stay in Rust so Tilo runs well on slow hardware.

| Rung | The view says | Code it writes |
|---|---|---|
| 0 | nothing | none |
| 1 | options on a component | one argument |
| 2 | how the parts are laid out | its own `view` |
| 3 | how a change plays | a `motion:` argument |
| 4 | a shape of its own | a `ui.Drawing` of shapes as values |
| 5 | a widget of its own | Rust, shipped with the package |

### 0. Defaults: nothing said, everything right

`std` and `ui.*` already look, behave and move the way the platform does. An app that writes its
list the obvious way gets motion with no code at all:

```
row view task_row for Task

view task_row(t: Task) {
    row(t.title, checkbox: t.done, secondary: t.project?.name, meta: t.due)
}

default view home for Tasks

view home(tasks: Tasks) {
    ui.NavShell(content_kind: .document) {
        overview: {
            std.list(tasks.items) { (t, at) ->
                ui.ListItem(item: t, presence: at) {
                    task_row(t)
                }
            }
        }
    }
}
```

The shell chooses where its columns stand from `content_kind`. A view can say more:
`sidebar_collapse:` and `inspector_collapse:` decide how a column stands in a window too narrow
to dock it (`.auto`, `.drawer` or `.screen` for the sidebar; `.sheet` or `.drawer` for the
inspector), and `sidebar_open:` and `inspector_open:` bind its open state to a `Bool` view
state, so an action, a key or a button opens and closes it through the same drawer or sheet the
person uses. Both open at the shell's motion, and reduced motion lands them at once.

What that already does, with no option set:
- **Lists move.** A row a person adds by hand arrives at its place and the rows below it make
  room; a row they remove by hand fades where it stood and those below close the gap; a row they
  move glides to where it lands. A change a key or an action makes (Enter, a menu item, an
  assistive technology) lands on the next frame instead, because the eye is already where it
  went: `motion::MotionSource::lands_at_once`. A list the host re-reads whole — its order
  replaced, not edited — lands as a page's worth of rows rather than one change to follow.
- **Marks fill.** A checkbox's mark comes in and goes out over the theme's base motion, and the
  box the next frame builds goes on from where the last one was (`motion::HandOn`), so a host
  that rebuilds rows on every change still shows one continuous mark.
- **Things open and close.** A disclosure row and a tree branch unfold their content, a
  collapsible section's content arrives and leaves, a badge's count cross-fades, a menu, sheet
  and window take the theme's named motion for opening and closing.
- **The person is obeyed.** A theme that holds still, and reduced motion, land every one of these
  on the frame it happens. No component, and no option below, can animate for someone who asked
  it not to.

All of it is ui-core's motion system: `motion::HandOn` for a widget a host rebuilds,
`motion::CheckMotion` for marks, `motion::RowMotions` and `collection_transition` for lists,
`Disclosure` and `Appear` for reveals and arrivals, `MotionSpec` for what a named motion becomes
at a given moment and source. tilolang has no animation machinery of its own, and `std` writes no
motion code: a rung is a way to describe a component, never a second engine.

### 1. Options: the component's own props

The first thing a view can say is an option on the component it already uses: emphasis, density,
which motion, how many lines. Options are typed, checked against the real widget, and bound to
the theme and its tokens — never to a colour, a duration or a curve.

```
ui.ListRow(title: t.title, checkbox: t.done, secondary: t.project?.name, motion: .brisk)
```

`motion:` takes `.standard` (the theme's pace, and what a component does anyway), `.brisk`
(0.7× the theme's durations: dense, repetitive work where the eye is already where the change
will be), `.calm` (1.5×: a surface a person reads or watches) and `.still` (every change on the
next frame). It changes *how long* the design system's named motions take, never what they do:
the curve stays the theme's spring, reduced motion and a still theme pass through untouched.

The components that own motion take it: `ui.VirtualList`, `ui.ListRow`, `ui.Checkbox`,
`ui.Badge`, `ui.Section`, `ui.DisclosureRow`, `ui.TreeView`, `ui.Drawing`, and a `ui.Stage`
swapping its page whole. A list's own pace is the pace of the
rows it builds (rung 1 example above), so one option covers a whole list; a row says its own when
it needs to differ from the list's. `std`'s shapes take the platform's pace — a view that wants
its own either names the row it builds or composes the list itself (rung 2).

### 2. Compose `ui.*` into views

When an option is not enough, the view says how the parts are laid out, still from components:

```
view task_list(tasks: Tasks) {
    ui.VirtualList(selection_follows_focus: true, in_column: true, motion: .brisk) {
        on activate(x: Task): open(x)
        for x in tasks.items {
            ui.ListItem(item: x) {
                ui.ListRow(title: x.title, checkbox: x.done, secondary: x.project?.name) {
                    trailing: { ui.Badge(x.project?.name ?? "Inbox", tone: .neutral) }
                }
            }
        }
    }
}
```

Nothing is lost by leaving `std`: the list still virtualizes, rows still carry their menus,
swipes and presence, selection and scrolling stay the list's, and everything from rung 0 keeps
moving. `std` is a library of such views; a package's own views are the same kind of thing and
compose with them.

### 3. Motion and state: how a change plays

Rung 1's `motion:` is also the smallest way to say how a *state* change plays, because the
component that owns the change is the one that knows what it means:

- **check-off** — `ui.Checkbox`, `ui.ListRow`'s leading box;
- **reveal** — `ui.Section(collapsible: true)`, `ui.DisclosureRow`, a `ui.TreeView` branch;
- **reorder** — `ui.VirtualList`, including a move the view state drives (`items.move(x, before: y)`);
- **emphasis** — `ui.Badge`'s changed count;
- **a new reading** — `ui.Drawing`'s shapes moving to it (rung 4).

So the whole rung costs an argument:

```
view inbox(tasks: Tasks) {
    state open: Option<Task> = .none
    page {
        ui.Section("Inbox", collapsible: true, motion: .calm) {
            for x in tasks.items {
                ui.ListRow(title: x.title, checkbox: x.done, selected: open == .some(x), motion: .brisk) {
                    on activate: set(open, .some(x))
                }
            }
        }
    }
}
```

What it does *not* let a view say, and this is deliberate: no duration, no cubic-bezier, no
per-property easing, no keyframes. An app's motion comes from which named motion plays and at
which pace, so every app accelerates, settles and respects reduced motion the same way, and a
theme change reaches all of them. A figure a view draws moves with its drawing (`ui.Drawing`,
rung 4). A view that shows one page at a time says what it swaps whole with
`transition: .cross_fade` on its stage (`ui.Stage`, or `layers`): the old page stays laid out while
it fades out and the new one fades in over it, and a change of the same page — a place moved, a
zoom — is reconciled where it stands and never swaps. One thing is specified and not in the
language yet, and it would be a `motion:` on the view rather than a new syntax:

- a transition on a written value a component does not own (a figure that changes when a filter
  does): today that text lands on the next frame, and the smallest form it will take is the same
  `motion:` on the `ui.Text` that shows it.

### 4. Draw with the design system

A view may draw shapes of its own: paths, arcs, washes, strokes and text. It is one described
component, `ui.Drawing`, so it stays on the same paint path, in the same widget tree, with the
same damage accounting.

`ui.Drawing` draws a list of shapes held as values. The shapes are values, so a drawing is a pure
function of what the view reads, it is retained like any other node, and the compiler checks it
like any other prop. There is no paint callback and no new syntax.

```
/// How full a disk is, as a ring with its figure inside.
view usage_ring(used: Float, caption: Text) {
    ui.Drawing([
        .arc(cx: 0.5, cy: 0.5, radius: 0.42, from: 0.0, to: 1.0, stroke: .track, weight: .strong),
        .arc(cx: 0.5, cy: 0.5, radius: 0.42, from: 0.0, to: used, stroke: .accent, weight: .strong),
        .text(x: 0.5, y: 0.45, text: percent(used), role: .title, strong: true),
        .text(x: 0.5, y: 0.62, text: caption, role: .caption, ink: .muted),
    ], meaning: .progress, value: .some(used), label: .some("Disk"), height: .some(132.0), motion: .calm) {
        on press(at): open_details()
    }
}
```

- **Shapes** are the toolkit's enum `ui.Shape`: `.rect(x, y, w, h, round)`, `.ellipse(cx, cy,
  rx, ry)`, `.arc(cx, cy, radius, from, to)` (fractions of a turn from the top), `.line(x1, y1,
  x2, y2)`, `.path(points, smooth, closed, wash)` and `.text(x, y, text, role, ink, anchor,
  strong)`. Coordinates are fractions of the drawing's box, so a drawing scales with its layout
  and never names pixels. A field with a default (`round`, `fill`, `weight`, the path's flags, a
  text's role and ink) may be left out, as a resource's may.
- **Shapes are computed like any list.** A function returns `List<ui.Shape>`, and `map` and
  `flat_map` give their lambda the item's place as a second name, so a bar stands where its
  reading does: `xs.map((x, i) -> ui.Shape.rect(x: i.to_float() * w, y: 1.0 - x, w: w, h: x))`.
- **Looks come from the theme only.** A fill or stroke is an ink, `ui.Ink`: a role of the
  theme (`.accent`, `.ink`, `.muted`, `.track`, `.success`, `.warning`, `.danger`, `.info`,
  and the theme's own ground `.base`, `.surface` and `.sidebar`, so a drawing shows a theme's
  desktop, its windows and their sidebars). For media artwork, pair the dark
  `.media_ground` with `.media_ink` for marks, `.media_guide` for guides and
  `.media_sheen` for subtle reflections. These keep their contrast in both appearances.
  `wash` fades a path's fill out downward. A stroke's `weight` is a token (`.hairline`,
  `.regular`, `.strong`) multiplied from the theme's border width, and strokes end round. A text
  is set in one of the theme's type roles (`.title`, `.caption`, ...), `strong` heavier than its
  role, with its `anchor` (`.start`, `.middle`, `.end`) at its point. There are no raw colours,
  sizes or fonts, so a drawing reads right in every theme.
- **What it means is required:** `meaning: .progress | .chart | .picture | .decoration`, with
  `label` and, for progress, `value`. Screen readers and agents read that, not the shapes; a
  decoration is not in the accessibility tree.
- **It draws in the running theme, or in one it names:** `theme:` takes a shipped theme's id or
  name, so a view can show a theme the person is not using, as Settings' previews do; nothing,
  or a name no shipped theme has, draws the running theme.
- **Motion:** when a shape's numbers change between two readings (an arc's end, a bar's height,
  a path's points), the widget moves them from where they are drawn to the new reading on the
  platform's `Reading` motion, in Rust, at native refresh: a reading taken mid-flight goes on from
  where it is drawn, never jumps or queues, whoever's change it is (the person's, another
  member's, an agent's). A change of form lands at once. `motion:` sets the pace (rung 3); reduced motion and a still theme land every
  reading at once. A view never animates; a Rust widget drawing a number takes it as a
  `motion::ReadingValue` (Calculator's zoom, the volume bar).
- **Retained and idle-free:** the shapes are props of a retained node, so a change of them is a
  patch of that node, and the widget paints them when its frame is drawn, like any widget. It
  asks for frames only while a reading moves, so an idle drawing costs nothing.
- **Events are data:** `press` carries the index of the topmost shape under the pointer, so a
  chart's bar or a map's region is pressable without a closure; `hover` carries the index of the
  shape under the pointer as it moves, or none when it leaves them, for the view to keep as state
  (a bar lifted, its figure shown).
- **A press says which keys were held.** Where the index goes to a parameter that takes a
  `host.Press`, of an action or of a function a `set` computes with, the runtime fills it with
  the index and the modifier keys held with it: `shift`, `command` (Ctrl, or ⌘ on a Mac) and
  `alt`. Any event that carries an index can be read so. A timeline adds a clip to its selection
  with Shift and toggles one with the command key:
  `on press(i): set(selected, picked(i, drawn.owners, selected))`, with
  `fn picked(pressed: host.Press, owners: List<Text>, selected: List<Text>) -> List<Text>`.

Underneath, `ui.Drawing` is a ui-core widget (`#[derive(Component)]`) that lowers shapes to the
same `kurbo` paths, fills, strokes and gradients the toolkit's own `Chart` and `Sparkline`
paint with, resolving each role against the current theme. Its shapes are a closed set of cases
*with fields* in the component description (`Type::Cases`, as a tilolang `enum` with payloads).

The same description gives the toolkit's drawn components their values: `ui.Chart` plots
`ui.Series` lines (`.series(values: xs, label: "Reads", ink: .warning)`), and `ui.GraphCanvas`
places `ui.GraphNode` views and draws the `ui.Connection`s between them
(`.connection(from: "fetch", to: "build")`).

### 5. Native: a widget of its own

The last rung is Rust: a ui-core widget shipped with the package, or the platform's heavy
surfaces.

- **A widget written in Rust** is a component like any other once it is described (`#[derive(Component)]`,
  catalogue in `crates/ui/ui-graph/components.json`): it appears in `ui` for every tilolang
  package as soon as it lands, with its props, slots, events and defaults, and needs no adapter.
  That is also how `std` and the shell are built.
- **A render graph** — declared shader and compositing nodes over textures, run by the platform
  — is for video previews and image layers.
- **A WebGPU-shaped API** — validated WGSL, rendering into a texture slot inside the app's
  window — is for 3D and heavy work: never raw Vulkan, never outside the slot.

The last two produce a texture placed in the normal widget tree, with layout, focus and
accessibility.

### Climbing down

Dropping a rung never loses what the rungs above gave: a view that composes `ui.*` keeps
virtualization, selection, presence and motion; a view that draws a shape keeps theming,
reduced motion and accessibility through its role; a native widget is a component like any
other. The ladder is about how much a view says, never about a faster but poorer path.

Motion costs no frame. A mark, a row's arrival and a reveal are drawn as part of the frame that
shows them, so a frame while something moves costs what a still frame costs; `tilolang-process`'s
motion suite measures it, and the same suite pins the behaviour of every rung above (a row's
mark filling over frames, a row arriving, rows leaving, a still theme and reduced motion landing
at once).

## 5. Efficiency is enforced

- Counts, filters and queries come from the index, never a loop in a view. The compiler warns
  when a view iterates a whole collection outside a virtual list.
- Every app gets a performance matrix from its scenarios (open, scroll, keystroke, peer edit,
  filter at 1k, 10k and 100k items), guarded by counted work: boundaries rendered, items built,
  pages read, repainted area.
- Widgets report exactly what changed and damage only their own area; the test harness handles
  changes exactly as the live host does.

## 6. What stays out

Closures and Rust callbacks (events are data), raw painting or GPU access outside the ladder,
raw colours, sizes, fonts, durations, curves and easing, and widgets that are only internals of
other widgets. A view picks a named motion and its pace; the platform owns what they are.

## 7. Order

1. Description format, derive, generic adapter, the compiler reading `ui` (done for the first
   set).
2. Action reflection and view state access in the language.
3. `std` in tilolang instead of hard-coded frames.
4. The remaining widgets one by one, each with its closures turned into data events. This is
   real redesign per widget, and it improves the Rust API too.
5. The first app composed straight from `ui.*`: an ebook reader.
