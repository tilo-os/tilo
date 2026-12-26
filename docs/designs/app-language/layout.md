# Layout

The obvious way to write a view gives a modern layout that adapts to every window size, DPI,
aspect ratio and text size. Getting it wrong should take effort. The engine underneath is Taffy
(flexbox and grid); this doc defines the model views are written against.

## 1. Rules

1. **Constraints go down, sizes come up, the parent places.** A child never reads its own final
   size to change its content, so layout never oscillates.
2. **Adapt to the space you're given, not the screen.** A card behaves the same in a library, a
   narrow strip, a dashboard cell and a chat message.
3. **As big as the content by default.** Nothing has a fixed pixel size unless it asks.
4. **No pixel numbers in apps.** Gaps come from the design system's rhythm tokens; content sizes
   are in `rem`, relative to text size, so large text reflows instead of clipping.
5. **Adaptive patterns are primitives:** sidebar, list and detail, inspector, card grid, readable
   page. Nobody hand-writes breakpoints for them.
6. **Layout changes animate:** nodes are keyed, so items move and resize on the platform's
   springs instead of jumping.

## 2. Units and sizes

- Units: `rem` (body text size, after the person's setting), `dp` (a logical pixel, rarely
  needed), rhythm tokens (`tight`, `related`, `sibling`, `section`, `group`, `none`) for every
  gap and every padding, `fr` for shares of space.
- Per axis: `hug` (default), `fill` or `fill(2)`, `min:` and `max:`, `height:` (a fixed
  length), and `aspect:` (e.g. `16/9`). No absolute positions; overlays use `layers`. A layer the
  system places at a point (a surface beside the caret that asked for it) moves from that
  position with `x:` and `y:` in `dp`.
- In a row, `fill` takes a share of the row's width. Across the row a filled part stretches to
  the row's height, unless the row says its `align`: then it stands as the row's other parts do
  (`row(align: .center)` centres a filled name beside a taller button).
- The fit is the view's, wherever it is put: a view that says `fill` fills the slot it is in,
  for a component with a body slot as for a `stack`, `row`, `grid` or `page`. A card's body, a
  window's content and a nav shell's column hold their child at the fit its node wrote, so a
  mailbox or a note placed in a place is the height of the window, never one line. The host
  carries that fit into the component (`ui.widget::Fitted`); the component's slot takes it, so
  no app or shell writes a height to make it so.

## 3. Primitives

| Primitive | Does |
|---|---|
| `stack` | children top to bottom |
| `row` | children leading to trailing (mirrored right-to-left); `wrap: true` flows chips |
| `grid(min: 11rem)` | as many equal columns as fit: one on a phone, five on a monitor; `span: 2` |
| `split` | two panes side by side when both fit, otherwise collapsed: stacked, a drawer, or one at a time with back |
| `page` | a readable width (about 40rem), centered; `page(full)` for tables, maps, media |
| `layers` | children on top of each other, each placed at one of nine positions |
| `scroll` | scrolls on its axis |
| `spacer` | takes leftover space |

Widgets own their padding and size, as the design system says. A container that holds what it did
not draw — a shell's surfaces, a panel's body — keeps a padding of its own (`padding: .section`):
the room it holds back on every side. Text wraps by default; `lines: n` clamps it.

What a `stack`, `row` or `grid` holds moves when it changes, with no code in the view: a child the
person adds fades in while the others slide aside, one they take away fades out where it stood, and
one that moves slides from where it was. `motion:` sets the pace, as it does for a list:
`.standard` (the default), `.brisk`, `.calm`, or `.still`, whose changes land at once. It takes
names only, never timings. A change no hand made (a sync, an agent, a shortcut) and reduced motion
land at once.

A view that shows one page at a time swaps its page whole: `layers(transition: .cross_fade)` (a
`ui.Stage` presenting a slide says the same with its own `transition:`). The page it showed stays
laid out where it was while it fades out, the page that comes fades in over it, and once the swap
has played only the new one stands. `motion:` paces it; a press or a key plays it at `fast`, while
a change no hand made and reduced motion land at once. A change of the same page — a place moved, a
zoom — is reconciled where it stands and never swaps.

A loop over resources follows each resource by ID. For a short, changing list of computed
values, use `for item in running.keyed_by(.key) { dock_tile(item) }` to keep the same control
when a neighbour arrives or leaves. The selector returns a stable, unique `Text` per sibling.
This builds the whole run in place. Use ordinary resource rows for long, virtualized lists.

## 4. Responding to space

The primitives do most of it. For the rest, a view reads `space`, what its container offers:

```
view player_bar(p: Player) {
    if space.compact {
        row(distribute: between) { now_playing_small(p); play_pause(p) }
    } else {
        row(gap: section) { now_playing(p); spacer; transport(p); volume(p) }
    }
}
```

- Size classes in `rem`: `compact` (< 30rem), `medium` (< 52rem), `expanded` (< 75rem), `wide`.
  The boundaries are one token (`tilo_ui_graph::layout`), which the shell's layout reads too, so
  an app and the shell agree on when a window is compact. Large text moves a window into a
  narrower class, which is right.
- The toolkit's own rule for a sidebar follows from the classes: a window stands its sidebar beside
  the content only while the pane beside it keeps the class the content's kind asks for there
  (`ui::widget::ContentKind::beside_sidebar_class`) — a column of text is no phone's screen, so it
  asks for `medium` (`ui::widget::arrange::column_min_width`), where a grid of tiles or a surface
  drawn on works narrower. Below that class the sidebar folds behind the bar's toggle and the
  content takes the window. The window's own width decides it, never the display's: a window in a
  strip, a tiled window and a phone follow one rule.
- Also `space.orientation` (portrait, landscape, ultrawide) and, rarely, `space.width`, `space.height`
  and `space.rem` (what one `rem` is in logical pixels), in `rem`.
- A view re-runs only when a value it read changes, not on every pixel of a resize. Classes have a
  little hysteresis so a window resized right at one doesn't flicker.
- Each view sees its own container's space: a card in a grid cell sees the cell, a row of a list
  sees the row's slot. A view call that takes only values is a boundary of its own and is given
  the room it was placed in; until layout says where that is, it reads its caller's room, as the
  caller's changes. One that takes view state is expanded where it is called (a template, like a
  view taking a `View`), so what it reads is its caller's space — a sheet drawn in a list's row
  reads the row's, and the page above it reads the room the pages area has. Layout tells each
  the room it offers it, as it changes — a window being dragged, a rail folded away, a sidebar made
  wider — so a view that fits something to the room it has (`fit width`, a page whole on screen)
  computes from what it reads and follows live, and nothing polls for it.
- `space` is the room a view is offered, its layout constraint, as a CSS container query reads its
  container; it is never the size of what the view drew. Where the parent decides a view's size
  (a column stretches it across, a row grows it, a grid cell holds it, a size is set), that size
  is its room. Where the view takes the size of what it holds (a part packed into a bar, an item
  in a row that hugs its content), its room is the room its parent has for content. So a part
  that folds when it reads little room never reads less because it folded: drawing less can't
  shrink what it reads, and it unfolds as soon as the bar offers more.

A view that sizes by the space it is given reads `space.width` and `space.height`: an image or a
document page kept whole in the pane beside its tools is the pane's size, not a guessed one.

```
view page_fit(d: Document, zoom: Float, fit: Text) {
    let width = if fit == "width" { space.width * space.rem / d.page_width * 100.0 } else { zoom }
    ui.Image(d.preview, max: d.page_width * width * 1dp, aspect: d.page_width / d.page_height)
}
```

## 5. Every screen

Logical units with edges snapped to device pixels (layout rounds every edge to the display's
pixel grid, at fractional scales too); layouts reflow at 200 % text; sensible on portrait, phone
and ultrawide; hit targets never shrink; leading and trailing instead of left and right.

A page keeps one content gutter, `rhythm.group`, at its sides and its ends at every width: what a
page holds stands one gutter in from the column, the same gutter separates it from what stands
over and under it, and every app's page keeps the same one, so a notice over a list has as much
room above it as below at a phone's width and a monitor's alike.

## 6. Checking

`tilo-layout-check` renders every view headlessly across sizes from 320×568 to 3440×1440,
display scales 1, 1.5 and 2 and text scales 1 and 1.5. It reports overflow, clipped text, overlaps,
hit targets that are too small, pages that scroll sideways and edges between device pixels, each at
a view path. It runs as the `layout-check` t checks, on the build servers, one per scenario: a
check's run reads its scenario, the app's package and the shared toolkit, and the checks run side
by side. A merged run over every scenario's report judges the allow-list and the views no scenario
reaches. Its findings are the verdict, each standard size's dump is
`t outputs` and so are its pictures, which a run takes when it asks for them: rasterising a
picture of every window costs more than the verdict does.

A window that names its places in a sidebar shows one of them, so the check chooses each destination
as a person does and lays the page behind it out at every size and scale: a page only a choice
reaches is checked like the one the window opens on. A window that draws on a surface shows what the
person pointed at, so a finger taps that surface once where nothing else stands, and the page at that
point is checked too. A view that takes nothing and no code of its package calls is a screen its host
shows by name rather than a resource's — a phone's shell's `phone` — so the check opens it as the
window's own: on each scenario that names it, which is how each state it stages becomes a screen of
its own, and once on another where no layout showed it yet.

It reads that a text is not laid out narrower than the longest word it holds while the row it
stands in is wide enough for that word: a label cut inside a word ("Create" over "d") where the
whole fact could have moved down to the next line is a `broken-word` finding.

It also reads what a screen says and how its rows line up: every row at one depth starts its title
at one x, nesting indents by one gutter, a box's rows end at one right edge, one choice is drawn
selected once, a list offers one add entry, a name a screen reader announces is words rather than a
code identifier, a destructive control says "Delete", a surface holds no surface of its own kind,
a narrow window keeps a 16 px gutter, a list beside the page it opens highlights the row that page
shows, a section's heading keeps clearly more room under the block over it than over the content it
opens, the page's own sections stand under a rule that says where the writing they follow ends, and
a surface whose corners round — a card, a notice — keeps a gutter from the edge of the
column or window it stands in, where an edge would cut its shape, and the gap of a sibling from what
stands over and under it, so a list under a notice is not read as a row of it. It reads that an item
stands once: a list folds the branch of a row access open into its item, since the document under
that row lists it, so no step of a task is read both there and again as a row of the list.

It reads a panel or a popover that says what it is for and shows nothing under it: one whose title
stands over an empty body is a `header-only` finding, since the name of a thing stands where the
thing itself cannot be used.

It reads a window as it stands at rest too, its bar hidden over the window's top edge, and holds a
sidebar that declares a header row — the words that name its places and the buttons that add to
them — to drawing it there: what a sidebar says of itself is on the window at every time, never
only once the person reaches for the bar (`sidebar-header-on-reveal`).

It reads a field's line where the field stands it: a field one band tall keeps its one line in the
middle of the control, even where that band grew to a finger's target or a row stretched it to the
face of the button beside it, while text that wraps, a box given rows of its own, a document's page
and a field stretched to fill a pane start at the inset and grow down.

It reads the words a window shows where their ink stands, the bar's own painted labels among
them — the words of its tabs, its location, its pickers and its notices: two words drawn in one
place are a `text-on-text` finding unless a surface of one's own stands between them, since
whatever a person reads there is one run of letters, not two.

It also reads the language a screen speaks: a window has one, so every word it says must resolve in
that language, and a word only another language's catalogue holds is a `mixed-language` finding
(i18n.md §4). `--locale de-DE` stages the person's language for the check, whose default is `en-US`
whatever the machine's own locale is, so a check reads the same everywhere.

`--key Tab`, `--key Down`, `--key Space` press keys into a window before it is read, in the order
given and at the `--dump` size, so a check and a shot show the layout a person reaches by keyboard
rather than only its first frame.

For a quick visual comparison, use `tilolang shot` with the labels a person presses.
For example, open the setup guide from the Assistant window at two sizes.

```sh
tilolang shot apps/tl/assistant --scenario "an assistant window" \
  --press "Help me set up Tilo" --viewport 320x568 --viewport 920x720
```

The command compiles the app once and starts from the scenario at each size.
Repeat `--press` to follow several controls in order. Compare the initial and final
pictures in light and dark under `apps/tl/assistant/target/shots/<width>x<height>/`.

## 7. On the platform

The primitives are shared ui-core layout widgets (`Stack`, `Row`, `Grid`, `Split`, `Page`,
`Layers`, `Scroll`), usable from Rust apps too, built on Taffy. `split` decides its layout
during layout, so collapsing needs no re-evaluation.

## 8. Example

```
view album_page(a: Album) {
    page(full) {
        split(side: leading) {
            primary(min: 18rem) { album_art(a); album_facts(a) }
            secondary(min: 22rem) { scroll { for t in a.tracks { track_row(t) } } }
        }
    }
}
```

Side by side on a wide window, stacked on a narrow one, with no breakpoints.

A `split` whose panes do not both fit `collapse`s: `.stack` (the default) puts the secondary
under the primary, `.navigate` shows one at a time with Back, and `.drawer` keeps the secondary
closed until the view opens it:

```
view editor(d: Deck) {
    state rail_open: Bool = false
    split(collapse: .drawer, drawer: rail_open) {
        primary(min: 18rem) { canvas(d) }
        secondary(min: 14rem) { rail(d) }
    }
}
```

`drawer:` takes a view state: an action, a key or a button that sets it opens or closes the
secondary pane, through the same split widget Rust apps use, and the panes move at the
container's `motion:` (reduced motion lands at once).
