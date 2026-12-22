# Tilo: layout on device pixels, flex items measured as laid out

Source: crates.io `taffy` 0.10.1, carried as it ships apart from the changes below.

- Registry checksum: `aea22054047c16c3f34d3ac473a2170be1424b1115b2a3adcf28cfb067c88859`
- Repository: https://github.com/DioxusLabs/taffy
- Upstream revision: `639f0acdd20f914f847abffbeaa903d66cae4882` (the archive's `.cargo_vcs_info.json`)
- License: MIT (the manifest's `license`; the published archive carries no license file).
- Only the library is vendored: the manifest drops the example targets, and the
  archive's `examples/` and `Cargo.lock` are omitted.

Taffy rounds a solved tree to whole units. Tilo lays out in logical pixels and
draws them at the display's scale, so whole logical pixels are device pixels
only at whole scales: at 1.5 every odd edge fell between two device pixels and
was drawn blurred across both. Layout's rule is "logical units with edges
snapped to device pixels" (docs/designs/app-language/layout.md §5).

- `src/compute/mod.rs`: `round_layout_to_grid(tree, node, steps_per_unit)`
  rounds as `round_layout` does (cumulative positions, sizes as differences of
  rounded edges) to the nearest `1 / steps_per_unit`; `round_layout` is it at 1,
  unchanged.
- `src/tree/taffy_tree.rs`: `TaffyTree::set_rounding_scale` /
  `rounding_scale`; `compute_layout_with_measure` rounds on that grid.
- `src/lib.rs`: exports `round_layout_to_grid`.

The toolkit sets the grid from the display's scale where it solves a tree
(`ui-core` `widget::layout::solve_layout` and `widget::solve_layout`).

Remove this part once upstream rounds to a configurable grid.

## Flex items are measured at the cross size they are laid out at

`determine_flex_base_size` (and the intrinsic main size of a flex container)
measured an item with a definite cross size (`width: 100%`) at that size as it
stands, while `determine_hypothetical_cross_size` lays it out at that size
clamped by its `min-` and `max-` cross sizes. A page's readable column
(`width: 100%; max-width: 40rem` in a column container) was measured at the
window's width and laid out at 40 rem: its text wrapped into fewer lines when
measured than when laid out, and a page under a hugging parent was sized lines
short of its content (13 px past it in Mail's conversation at text 1.5 on an
ultrawide window).

- `src/compute/flexbox.rs`: both measurements clamp the item's known cross
  size by its min and max cross sizes first, as the layout does.

Remove this part once upstream clamps the known cross size there.

## A measurement answers another constraint only when its content gives it back

`Cache::get` answered a query that knows a dimension with any entry that came to
that same size, whatever space the entry was measured under. Under a min-content
constraint a block of text wraps into its narrowest lines, so a card holding it
comes to the height of that wrapping; a card whose content names a width it will
not go under (`min-width: 400px`) comes to that same width there. The solve then
asks for the card at 400 px wide and is handed the min-content height: the card
stood 393 px tall in the 87 px row of a transcript that centres it, its content
87 px at its top and the rest past both edges of the row.

Answering only the space an entry was measured under fixes that, and costs every
nested grid or flex container a fresh solve of its subtree for each constraint
its parents probe it under: a page of forms solved its tree thousands of times
over. So each entry records, per axis, whether laying the node out at the size it
came to would give it back (`Taint`), and an untainted entry answers as upstream:

- width: a leaf measured with its width open is measured again at the width it
  came to (that answer is cached too); another height there taints it. A
  container that came to a minimum width of its own above zero, or that holds a
  child whose width, minimum, maximum or basis is relative, is tainted, and a
  width taint travels to every node solved from the tainted one: against an
  indefinite width a percentage hugs its content, so a body that hugs what it
  holds must not answer with the width it was laid out at elsewhere.
- height: a container that came to a minimum height of its own above zero, or
  that holds a child whose height, minimum, maximum or basis is relative, is
  tainted (laid out at a height, it spreads free space or resolves the child
  against it).

- `src/tree/cache.rs`: `Taint`, `Cache::get_tainted`, `Cache::store_tainted`;
  `answers` relaxes an axis only for an untainted entry. `Cache::store` (other
  trees) stores fully tainted entries, which answer only their own space.
- `src/tree/taffy_tree.rs`: `TaffyView::compute_child_layout` caches with the
  taint it works out and passes width taints up.

Remove this part once upstream compares the available space there too.

## A node styled for the width it is solved at

Some layouts change with the width they get: a form's label stands beside its
control or above it, a grid has as many columns as fit, a board's lists share
the row. Upstream can only learn that width from a finished solve, so such a
node was styled after the solve and the tree solved again, up to once per
decision in the window.

A node marked with `TaffyTree::set_restyled_for_width` is handed to a
`RestyleFunction` each time it is solved and its cache does not answer, before
its algorithm reads its style: with its border-box width when its parent
decided it, else the space it may take. The function gets a `Restyle`, which
reads the node's and its children's styles and where the last solve put them,
and sets them. The node may change only what its own algorithm reads (its
tracks, gaps, alignment), since its parent has read the rest; a child may
change any of its style, and its cache is cleared when it does.

The function is called a second time once the node's algorithm laid it out
(`Solving::Laid`), with what that layout answered and where each child landed:
a view that learns only from its laid content whether it overflows sets its
gutter there, and a list places the rows it just measured. When the function
answers true the node is laid out again, at most twice. Its parent recorded
the node's padding and border before this, so a node that changes them reads
them back from its style.

- `src/tree/taffy_tree.rs`: `NodeData::restyled_for_width`,
  `TaffyTree::set_restyled_for_width`,
  `TaffyTree::compute_layout_with_measure_and_restyle`, `Restyle` (with
  `parent` and `laid`), `Solving`, `RestyleFunction`;
  `TaffyView::compute_child_layout` calls the function on a cache miss, before
  and after the node's algorithm.
- `src/tree/mod.rs`, `src/lib.rs`: export `Restyle`, `RestyleFunction` and
  `Solving`.

Remove this part once upstream lets a node choose its style from the size it
is offered within a solve.

## A node that has left the tree marks nothing

`TaffyTree::mark_dirty` indexed `nodes[node]`, so marking a node retired between
the build that gave out its id and the frame that marks it (a widget that left
while a surface was being laid out) panicked inside taffy. A node the tree no
longer holds is skipped: it has no layout to forget, and a retired widget must
never take a frame down.

- `src/tree/taffy_tree.rs`: `mark_dirty` returns early when the node is not in
  the tree.

## A grid measures only the items it can grow a track for

The intrinsic track sizing steps that size tracks to content-based minimums,
max-content minimums and max-content constraints measured every item of a batch
before distributing its contribution, and the distribution then gave nothing to
an item that spans no track the step affects. A `minmax(0, 1fr)` cell (the
toolkit's `layers`, which the shell stacks every window strip in) has no such
track, so each of its items was measured under a min-content and a max-content
constraint for nothing: the item's whole subtree solved twice more, at every
level such a cell nests. Placing the first window strip in the shell spent
most of its layout there.

- `src/compute/grid/track_sizing.rs`: `affects_any`; the three steps skip an
  item whose spanned tracks the step would not grow, before measuring it.

Remove this part once upstream skips the measurement there.

## A block container can stand its children on the rounding grid

A virtual list hugs its rows: its height is the sum of their heights, and its
model of where each row stands has to agree with where the rows are drawn. A
row is drawn at its height rounded to the device-pixel grid, but block layout
advanced by the unrounded height, so a column of rows with fractional heights
drifted against the drawn rows by up to a pixel and the hugged height was off by
a fraction until the next solve. A flex column could not stand in: it measures
each row twice per solve.

`Style::pitch_on_grid` makes a block container advance each in-flow child by its
height rounded to `rounding_scale`, and makes it a formatting context of its
own whose children's margins never collapse together or through it, so a row's
margin is exactly the gap the list placed.

- `src/style/mod.rs`: the `pitch_on_grid` field; `src/style/block.rs`:
  `BlockContainerStyle::pitch_on_grid`.
- `src/tree/traits.rs`: `LayoutBlockContainer::rounding_scale`, which
  `TaffyView` answers from the tree's config.
- `src/compute/block.rs`: a pitched container is a scroll-container-like root,
  its children are never collapsed through, the committed offset advances by
  the rounded child height, and its children are laid out under a max-content
  height rather than a min-content one: under a min-content height a grid's
  flexible rows resolve to their minimum, so a row that layers its parts in one
  grid cell (`minmax(0, 1fr)`) came to no height at all.

A pitched column can be measured at a different width after its rows have
been placed. During a size probe, measure in-flow rows without writing their
positions or laying out their descendants. Otherwise a cache hit at the
original width restores the size of the column while leaving the rows at
the probe width.

Remove this part once upstream can lay out a column on the rounding grid.

## A node keeps the sizes of the last few widths it was solved at

The cache kept one final layout and one size per kind of query, so a node its
parents probe at several widths in turn (its min-content width, the width
offered, the width it is laid out at) was solved again each time the probes
came back to a width: every row of a list and every line of text under a probed
column was measured three or four times for each width in one solve. The
gallery's page switches measured their leaves about 7,700 times a round; with
three sizes kept per kind of query they measure about 4,200.

- `src/tree/cache.rs`: `WAYS` entries per measure slot, the most recent first;
  `remember` keeps an entry in place of one for the same inputs, or before the
  others. The final layout keeps one entry, as upstream: a final layout read
  from the cache lays none of the node's children out again, so only the
  layout its children were last laid out at can answer.

Remove this part once upstream keeps more than one entry per slot.
