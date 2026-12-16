# Tilo patch: keep each text object's mark changes in its own patch

`PatchLog::mark` (`src/patches/patch_log.rs`) extends the previous event when
that event is a mark change, without checking which object it belongs to. A
diff that walks several text objects whose formatting changed therefore folds
the mark changes of every later object into the patch of the first one: one
`PatchAction::Mark` on the first object carrying every object's ranges, and no
patch at all for the others.

Tilo reverts an action by replaying the diff from after it back to before it,
so undoing one `SetMark` over spans in several paragraphs (each paragraph its
own text object) cleared the mark from the first paragraph only, and reapplied
the other paragraphs' ranges to the first.

The patch makes a mark event extend the previous one only when both are on the
same object; everything else is crates.io `automerge` 0.12.0, verbatim. It is
pinned by `crates/core/tilo-automerge/tests/diff_marks.rs`. Upstream `main`
has the same code; remove this copy once a release carries the fix.

Three `#[allow]`s (the `log!` macro's import, `GenericColIter::try_next` and
`ValueRange::try_splice`) silence warnings the current compiler raises in the
upstream code, since CI builds path dependencies with `-D warnings`.

# Tilo patch: read committed history through a shared reference

`AutoCommit::get_heads`, `diff` and `document` take `&mut self` because they
close the open transaction first. Tilo hands widgets the document read-only
and commits before every frame, so `committed_heads`, `committed_diff`,
`committed_fork_at` and `committed_document` read the committed document
from `&self` (an open transaction is not part of it). Pinned by
`crates/core/tilo-automerge/tests/committed_readers.rs`.

# Tilo patch: an idle sync message does not walk the whole history

Receiving a sync message trims the hashes sent so far to those the peer has
not seen (`Automerge::filter_changes` → `ChangeGraph::remove_ancestors`), by
walking every ancestor of the peer's heads. Between two peers that resume
from persisted sync states and have nothing to send, that set is empty, yet
the walk visited the document's whole change graph on every message: about
2 ms at 50,000 changes, more than the rest of the exchange together. tilo-fs
runs such an exchange with every peer every few seconds. `remove_ancestors`
now returns at once for an empty set and stops walking once it has removed
everything; the set it leaves is unchanged. Pinned by
`crates/core/tilo-automerge/tests/idle_sync.rs`.

# Tilo patch: list the change log's hashes without rebuilding any change

A history reader that keeps what it read of a document (the shell's activity
pane, refreshed on every desktop change) has to know which changes are new
and that the ones it read are still the start of the log. `get_changes(&[])`
answers both by rebuilding every change from the op set, and
`get_changes_meta(&[])` by building every change's metadata: either is
O(history) per refresh. `Automerge::change_hashes` borrows the change graph's
own hash list, which is in the order `get_changes(&[])` lists the changes and
to which adding a change only appends. Pinned by
`crates/core/tilo-automerge/tests/change_hashes.rs`.

# Tilo patch: a change to a map does not walk the whole map

`BatchApply::apply` (`src/op_set2/change/batch.rs`) merges the ops of incoming
changes into each object they touch with one walk over every op of that
object, from its first. A map keeps every value ever written to it (an
overwritten value stays, with a successor), so one change that rewrites one
key cost about 0.09 µs per op the map ever held: 437 µs per change once a
key had been rewritten 5,000 times, 1.7 ms at 20,000. Every replica that
takes remote changes as they arrive paid that per change.

`MapWalker` now seeks over the ops a batch cannot affect: those that are
neither overwritten by the batch (in its pred cache) nor visible in a key
the batch writes or overwrites. Walking such an op changes no state and
logs no patch, so the walk visits the same ops in the same order and leaves
the document, its patches and its errors byte for byte as before; where the
walk would stop is found with the key and id columns, and checked against
the ops either side of it (anything unexpected walks op by op). A map change
now costs what it costs on a short history, 10–20 µs, at 1,000, 5,000 or
20,000 changes alike. The skip is used only when the object holds at least 32 ops per
incoming op, so loading a large batch takes the walk it always did. The
apply also no longer copies the index of every object in the document to
record the few objects a batch creates.

The marked spots are `TILO(map-apply-skip)` in `batch.rs` and the lookups
it adds to `src/op_set2/op_set.rs`. Lists and text are the next section.
Pinned by `crates/core/tilo-automerge/tests/map_apply.rs`, which
compares documents, heads and patches with crates.io `automerge` 0.12.0
over randomised histories (including changes that overwrite an op under
another key) and checks the cost does not grow with history. Upstream
`main` walks the same way; the patch applies there unchanged in substance
and is upstreamable.

# Tilo patch: a change to a list or text does not walk the whole sequence

The same apply merges a change into a list or a text by walking every op
the sequence ever held, deleted characters included (`walk_list` and its
`Untangler`): a remote keystroke cost about 0.09 µs per op of the text,
1.8 ms once 20,000 keystrokes had been typed into it and 9 ms at 100,000.
Every collaborator's replica paid that per keystroke.

`walk_list` now seeks over runs of elements the batch cannot affect: no op
of the element is overwritten by the batch, no incoming op inserts after it
or updates it, no incoming insert is still waiting for its place, and (in a
text) the marks before and after the batch are the same. Walking such an
element only advances the walk's visible index by the element's width and
feeds its mark ops to the mark state; it logs no patch and changes no
conflict. The seek adds the run's width from the op set's `top` (list) or
`text` (text) index column, and replays the run's mark ops, found through
the action column, into the mark state. The walk therefore visits the same
elements with the same state and leaves the document, its patches and its
errors byte for byte as before. A change that names an element the object
does not hold (or one by an op that is not an insert) walks op by op, as
always. A remote keystroke now costs 6–8 µs at 1,000, 20,000 or 100,000
keystrokes of history alike, as do a list insert and delete. The
`MapSkip` guard applies here too: the object must hold at least 32 ops per
incoming op, so large batches walk as before (a 100,000-change load is
unchanged at about 260 ms).

The marked spots are `TILO(seq-apply-skip)` in `batch.rs` and the lookups
it adds to `src/op_set2/op_set.rs`. Pinned by
`crates/core/tilo-automerge/tests/sequence_apply.rs`, which compares
documents, heads and patches with crates.io `automerge` 0.12.0 over
randomised three-actor histories of text and list edits (multi-unit
characters in every text encoding, marks and unmarks, block markers,
counters, nested maps, racing inserts, changes that overwrite an op of
another element or object), shares its harness with `map_apply.rs`, and
checks the cost does not grow with history. Upstream `main` walks the same
way; the patch is upstreamable.

# Tilo patch: load with the change hashes the saver listed

A compacted document chunk stores each change's metadata but not its hash,
so `Document::reconstruct` re-encodes every change from the op set and
SHA-256s it to build the change graph: about 45 % of loading a large
document, to learn hashes the program that saved it had in memory.
`LoadOptions::known_change_hashes` takes them instead, in the order
`Automerge::change_hashes` listed them at the save. The load then builds only
the op set's indexes (one pass over the ops, noting each actor's lowest
counter) and `ChangeGraphCols::finalize_known` builds the same graph
`finalize` does: op counts from the dependencies' maximum op, where Automerge
starts every change that has some, and from the actor's lowest counter for a
first change without any; authors from the stored extra bytes.

Hashes are used only if they are one per change, all distinct, the ones no
change depends on are exactly the document's stored heads, and no change
after an actor's first lacks dependencies; otherwise the changes are rebuilt
as before. They are not checked against the changes themselves, so a caller
must pass only hashes it listed for exactly these bytes (Tilo's load hint,
`crates/core/tilo-automerge/src/load_hint.rs`, binds them to the document chunk
by digest and never takes them from peers).
Without the option nothing changes. Pinned by
`crates/core/tilo-automerge/tests/known_hashes.rs`.

# Tilo patch: no hash lookup per op on an empty map

Reconstructing a document looks every op's id up in the change collector's
`preds` map and the index builder's `counters` map, both of which are empty
for nearly every op (they hold only ops still waiting for a successor or an
increment). Skipping the SipHash when the map is empty saved 8–10 % of
loading a large document; the maps' contents and the result are unchanged.
Covered by the same test.

# Tilo patch: check a peer's change before applying any of it

Automerge only ever makes changes the apply can place, but a peer can send
any change that parses. `BatchApply::apply` (`src/op_set2/change/batch.rs`)
trusted every one, and wrote each change into the history before walking
its ops. Hand-built single-op changes therefore either panicked the apply
(an insert after an element the sequence never held, an update of an
unknown element next to another op on that sequence, an op in an object the
document does not have, a sequence key in a map, an op naming an actor the
document has never seen, a gap in an actor's sequence numbers), or were
taken without an error while their op was dropped or recorded where the
saved document cannot hold it (an update of an unknown element on its own,
a map key in a list, a delete that overwrites nothing, a predecessor in
another key, element or object, ops numbered at or below their
dependencies'). The document then saved, but the save no longer loaded
("missing ops", "mismatching heads", or a panic in the loader).

The apply now builds and orders the batch's ops first and checks them,
writing nothing until the check passes:

- each change is its actor's next one, has the actor's previous change
  among its ancestors (every change Automerge makes depends on it
  directly), and numbers its ops after every op of its direct dependencies,
  which is where a saved document, storing no start op, takes them to
  begin; a change without ops numbers exactly up to them;
- each op is in an object the document or the batch holds, keyed as that
  object is keyed, does not insert into a map, names only ops with lower
  counters than its own, overwrites only ops in its own object and key or
  element (a delete overwrites at least one), and, in a list or text,
  names an element the walk will meet: HEAD, an insert earlier in the
  batch's ordering, or an insert op of that object in the document
  (`check_sequence_span` follows `Untangler::new`'s own classification).

A batch that fails returns `AutomergeError::InvalidChange` naming the
change, and leaves the document byte for byte as it was: the actors the
batch would have added are removed again and the patch log is not touched.
If the refused change, or one depending on it, came with this call, the
queue is put back as it was; a refused change that waited in the queue for
a dependency from an earlier call is dropped, with what depends on it, and
the rest of the batch is applied, so that it cannot hold back the changes
arriving after it. Changes Automerge makes pass the check unchanged, so the
apply's documents, patches and errors for them are byte for byte upstream's.
The internal assertions and `unwrap`s along the walk (`Untangler::finish`,
`untangle_inner`, `update_history`, the object lookup) now hold by the
check rather than by trust, which also covers builds that abort on panic,
where catching an unwind would not help.

One more apply path read peer data it never recorded: when a text element
holds a value that a batch deletes and a second, later value it does not
(a peer can add one without overwriting the first), `OpValueOption::set`
flagged the later value as exposed without recording the value it
replaces, and the text patch panicked on the missing value, whether or not
anyone read patches. The later value was already the element's value
before the batch (values come in id order), so it now records itself; the
patch replaces the character with itself, as a list's `put_seq` does.

The marked spots are `TILO(peer-change-check)` in `batch.rs`, `error.rs`,
`change_queue.rs`, `change_graph.rs` and `src/op_set2/op_set.rs`. Pinned
by `crates/core/tilo-automerge/tests/crafted_changes.rs` (each class above
refused with the document unchanged and still loading; the forged value
and the honest delete applied in either order, with patches that replay to
the text; a refused change taking its delivery with it; a refused queued
change holding nothing back; and randomly mutated valid changes, which the
fork never panics on and either takes exactly as crates.io `automerge`
0.12.0 does, into a document that saves, loads and replays, or refuses
where upstream panics or leaves a document that does not). `map_apply.rs`
and `sequence_apply.rs` hold their forged cross-key and cross-element
changes apart from the histories they compare and check the same of them.
Upstream `main` applies the same way; the patch is upstreamable.

# Tilo patch: find an op by its id without searching the document

`OpSet::get_op_id_pos` (`src/op_set2/op_set.rs`) finds an op by searching
the `id_ctr` column for its counter. The column's B-tree skips slabs whose
counters cannot hold it, which works while counters rise along the
document. A text that collaborators typed into at scattered places holds
old and new counters side by side in every slab, so the search decoded
nearly every slab: about 0.25 ms per lookup at 80,000 ops. Taking in one
remote keystroke looks up the element it goes after twice (the peer-change
check and the sequence walk's seek, both patches above), so it cost 39 µs
at 1,000 changes of such history, 128 µs at 5,000 and 504 µs at 20,000,
on the worker and again in the caller; cursors and patch paths pay the
same per lookup.

`OpIdIndex` (`src/op_set2/op_set/op_id_index.rs`) holds where every op was
when it was built, per actor sorted by counter (8 bytes per op), and
follows the document from there: `OpSet::splice` records where each splice
went, ops spliced in since sit in the gaps between the built ops, and a
Fenwick tree over blocks of gaps counts them, so a lookup and a splice are
O(log n). It is built only for a document whose searches have been slow:
each search counts the slabs it may decode, and once those would have
paid for building the index (a slab costs about as much as 16 ops of the
build), the next apply builds it (2.5 ms at 80,000 ops) if the `id_ctr`
column spans at least 64 slabs and at least half as many counters are
lower than the one before them. A text typed in order has next to none
and packs thousands of ops into a slab, and an import searches little, so
they hold nothing more (`patch_log_memory.rs` and `tilo-doc-codecs`'
`import_memory.rs` pin that); a scattered document loaded is indexed at load
(see "a loaded document is indexed at load" below). A replica taking remote keystrokes
into a scattered text builds it on the third: the 80,000-op document
above holds 4.4 MB, and the index adds 0.65 MB. A document found not
worth it is looked at again once it has grown by an eighth. The index is
dropped, to be rebuilt by the next apply, when ops it was built with leave
the document, a gap grows past 4,096 ops, or more
ops have been spliced in than a quarter of those built (ops spliced in
since and taken out again, as a rolled back transaction's are, leave
their gap instead: next section).

A position the index gives is used only once the id read there is the one
asked for; otherwise, or with no index, the column is searched as before,
so the index decides how fast an op is found, never which. A one-letter
remote change now costs 11–15 µs at 1,000, 5,000 or 20,000 changes alike
(release, p50 of 500).

The marked spots are `TILO(op-id-index)` in `op_set.rs`, `op_id_index.rs`
(with unit tests checking it against a model under random splices) and
`batch.rs`. With `slow_path_assertions` (or in the crate's own tests)
every lookup is also checked against the search. Pinned by
`crates/core/tilo-automerge/tests/scattered_apply.rs`, which compares
documents, heads and patches with crates.io `automerge` 0.12.0 over
three-actor histories typed at scattered places and checks that what a
remote letter costs does not grow with such a history. Upstream `main`
looks ops up the same way; the patch is upstreamable.

# Tilo patch: a rolled back transaction keeps the op index

`OpSet::undo_op` dropped the op index of the section above for every op a
rolled back transaction took out, so the next apply built it again over the
whole document. `tilolang-tilo`'s store keeps its runtime's writes as an
open transaction in its replica of the room and rolls it back before taking
in each change of the room: with the index dropped at every keystroke, the
apply after it cost about 10 ms at 10,000 notes (release), where the same
apply without the rollback took 0.1 ms.

A transaction's ops are always ops spliced in since the index was built
(the index is only built by an apply, which no open transaction spans), so
taking one out is the inverse of splicing it in: `OpIdIndex::removed` takes
it out of its gap and the gap's block count, in O(log n). An op the index
was built with leaving the document still drops it. Delete ops, which the
op columns do not store, are not looked for. The marked spot is
`TILO(op-id-index)` in `undo_op`; the unit test
`taking_back_spliced_ops_keeps_the_index` checks the index against a model
through random transactions committed or taken back. Pinned by
`crates/core/tilo-automerge/tests/speculative_writes.rs`: taking back a letter
before a remote letter adds 3.4 ms to the remote letter at 80,000 letters of
scattered history without the patch (test profile, the fork optimised),
16 µs at 4,000; with it the test holds the long history to twice the short
one's cost plus 0.1 ms. The index decides how fast an op is
found, never which, so documents and patches are unchanged. Upstreamable.

# Tilo patch: an empty commit opens no transaction

`AutoCommit::commit_with` opened a transaction even when none was open, only
to commit it empty and return `None`. Opening it adds the document's actor
when that actor has not written yet, renumbering the actor of every op, and
the empty commit removes it again, renumbering them back (and dropping the
op index). Tilo's hosts commit after every executor dispatch, whose change
is already committed under the action's own actor, so each keystroke paid
both: 6.6 ms at 10,000 notes (release). With no transaction open,
`commit_with` now returns `None` at once. The document, its heads, actors
and patch log are as the empty commit left them; the one difference is that
an empty commit no longer drops queued changes of the document's own actor
at or after its next sequence number (`transaction_args` does that for a
change about to claim that number, and an empty commit claims none). The
marked spot is `TILO(empty-commit)` in `autocommit.rs`. Pinned by
`crates/core/tilo-automerge/tests/speculative_writes.rs`: an empty commit
cost 1.3 ms at 80,000 letters of scattered history and 37 µs at 4,000
without the patch (test profile); with it the test holds the long history
to ten times the short one's cost plus 50 µs.
Upstreamable.

# Tilo patch: a loaded document is indexed at load; a new actor keeps the index

Two ways the op index of the sections above was built again in the middle
of editing, each a pause on one keystroke of a large room (release, 10,000
notes, about 400,000 ops):

* A replica that loaded a scattered document built the index on whichever
  apply first found its searches slow: 10.8 ms on that change. A loaded
  document is one a replica keeps taking changes into, so `load` now looks
  at it once (`OpSet::index_op_ids_at_load`): built if the `id_ctr` column
  spans at least 64 slabs and its counters are scattered (the same test as
  at an apply), searched or not. The index costs 8 bytes per op, only for
  such documents; `import_memory.rs` still holds.
* An actor sorting before the document's others renumbers every op's actor,
  which dropped the index, so the next apply built it again: 12.6 ms on a
  new peer's first change, on top of the 2 ms the renumbering itself costs.
  `OpIdIndex::actor_inserted` now follows the renumbering: an empty list of
  ops for the new actor, and the ops spliced in since the build renamed.
  `actor_removed` does the same for an actor whose ops it holds none of (a
  transaction's actor that wrote nothing); one whose ops it holds still
  drops it.

The marked spots are `TILO(op-id-index-load)` in `automerge.rs`, `op_set.rs`
and `op_id_index.rs`, and `TILO(op-id-index-actors)` in `op_set.rs` and
`op_id_index.rs`, with the unit test
`a_new_actor_renumbers_the_index_rather_than_dropping_it`. Pinned by
`crates/core/tilo-automerge/tests/speculative_writes.rs`: of 24 remote
letters taken in by a replica that loaded 80,000 letters of scattered
history, the slowest took 3.4 ms more than the median without the patch
(test profile, the fork optimised) and 0.4 ms with it; the test allows
1.5 ms. The index decides how fast an op is found, never which.
Upstreamable.

# Tilo change: count the work an apply, a lookup and a sync walk do

The tests that pin the patches above (`map_apply.rs`, `sequence_apply.rs`,
`scattered_apply.rs` and `idle_sync.rs` in `crates/core/tilo-automerge`)
compared wall-clock times of a change into a long history and a short one,
so a loaded machine could fail them. `automerge::work()` returns what this
thread has done: the document ops an apply stepped over one at a time
(`walk_list`, `MapWalker::next_doc_op`), the `id_ctr` slabs searches for an
op by its id may have decoded (`OpSet::get_op_id_pos`), the changes
ancestry walks visited (`ChangeGraph::traverse_ancestors`), the changes
rebuilt from the op set (`ChangeCollector::from_build_meta_inner`), and the
ops of incoming changes checked as they were parsed
(`Change::new_from_unverified`). The tests compare
those counts. A count is one thread-local add next to work that decodes an
op or a change, and does not change what any of these do. The marked spots
are `TILO(work-count)` in `src/work.rs`, `batch.rs`, `op_set.rs`,
`change_graph.rs`, `collector.rs`, `change.rs` and `lib.rs`.

# Tilo change: the fork's own tests run in CI

The workspace builds this crate as a path dependency and never runs its
tests, so `tools/ci/test-vendored-crates.sh` runs them: t's `vendored`
check whenever this directory or `vendor/automerge-test` changes, and the
nightly. The manifest therefore declares its own `[workspace]` (so
its tests run from this directory however the checkout is nested) and
restores upstream's `automerge-test` dev-dependency, which crates.io
publication drops and `tests/test.rs` needs, from `vendor/automerge-test`
(see its `PROVENANCE.md`). The test run starts from a copy of the workspace
lock, so the fork is tested at the dependency versions Tilo ships.

# Tilo patch: tell which history a waiting change belongs to

A room governor starts a room's document over from a base and writes the new
history under its own actor again, so a change of the history the base
replaced can hold an actor's sequence number that the new history uses too.
Waiting in the queue for what it builds on, such a change made the fork
refuse the new history's change at that number as a duplicate. Only one
change can hold an actor's sequence number in a history, so the receiver
(`tilo-peer-state`'s `room::base::lineage`) drops the waiting one once a
change built on the base it holds claims that number. For that it reads
`Automerge::applied_seq` and `Automerge::queued_changes` (a history entry
finds its writer's previous change by `Automerge::hash_of_actor_seq`), and drops with
`Automerge::discard_queued` / `AutoCommit::discard_queued`, which remove the
named queued changes and those queued on them (`ChangeQueue::
remove_with_dependents`, which `remove_actor_branch_from` now uses too).
Applied changes are never touched. The marked spots are
`TILO(history-of-a-change)` in `automerge.rs`, `autocommit.rs` and
`change_queue.rs`. Pinned by `tilo-peer-state`'s `room::base` tests.

# Tilo patch: a rolled back transaction leaves in blocks

Rolling back took a transaction's ops out one at a time, last first, each
with a splice of every op column (about twenty): a hundred or more
allocations per op, more the larger the document. `tilolang-tilo`'s store
rolls its writes back before taking in each change of the room, so a
window that sends a message (a new object of some fifty ops) paid about
6,000 allocations for the rollback at 1,000 messages and 8,400 at 10,000.

`TransactionInner::rollback` now collects ops whose undoing touches no other
op (no successor to restore, no register to reset, not a delete) into a
run while each sits right before or right after the run's block, and
takes the block out with one splice per column (`OpSet::undo_run`). Every
op after the one collected next is undone already or in the run, so the
document is the one that op was spliced into plus the block, and the
op's position says where it sits beside it. Any other op flushes the run
and is undone alone, as before. A new object's fields and letters leave in
a few blocks: the send above now pays 2,800 at 1,000 and 4,000 at 10,000.
The document after a rollback is unchanged, column for column. The marked
spots are `TILO(batched-rollback)` in `transaction/inner.rs` and
`op_set.rs`, with the unit test
`rollback_random_transactions_restores_every_column` (random transactions
of new objects, letters at any place, list items, overwrites, deletes and
marks: every column as before, and the next writes give the same document
as a copy that never saw them). Pinned by `tilolang-tilo`'s `budgets`
test, which holds a send's allocations at 10,000 messages to those at
1,000. Upstreamable.

# Tilo patch: an apply does not check the whole document's op order

`BatchApply::apply` ended with `debug_assert!(doc.ops.validate_op_order())`,
a walk over every op of the document. Debug and test builds of everything
that applies changes (the fork itself is optimised there, assertions on)
paid it on every change: about 1 µs per card of a 2,000-card board per
apply, more than the rest of taking the change in. The check now runs where
the crate's other whole-document checks run: its own tests and
`slow_path_assertions`. Release builds are unchanged. The marked spots are
`TILO(apply-cost)` in `batch.rs` and `op.rs`. Upstreamable.

# Tilo patch: a new actor renumbers only what it moves

Automerge keeps a document's actors sorted and numbers each op's actor by
its place, so an actor that sorts before others renumbers every op of
theirs. Tilo commits each action as an actor of its own (`tilo-actions`'
`ActionId`), so every change a replica takes in brings a new actor. Beside
the op columns (renumbered run by run), `OpSet::rewrite_with_new_actor` and
`remove_actor` rebuilt the whole object index, a hash map of every object
the document holds, whatever the new actor's place: about 0.4 ms per
change at 2,000 objects, twice per change taken in.

Only the objects made by an actor at or above the new one change their
key: those are taken out and put back renumbered, and the parents of the
rest are renumbered in place. Removing the last actor (a rolled back
transaction's, which holds no op) renumbers nothing. `tilo-actions` mints
action ids ordered by time, so a new action's actor sorts after those
before it and most changes renumber nothing; `Work::renumbered_objects`
counts the objects that moved. The index, documents and patches are as
before. The marked spots are `TILO(actor-renumber)`, `TILO(actor-at-end)`
and `TILO(work-count)` in `op_set.rs` and `work.rs`. Pinned by
`tilolang-tilo`'s `chunks` budget test, which holds what a card added to a
board renumbers at 4,000 cards to what it does at 1,000. Upstreamable.

# Tilo patch: save the committed document while a transaction is open

A transaction's ops sit in the op set from the moment they are made, so
`committed_document().save()` stored them, and the overwrites they make,
without the change that would hold them. `AutoCommit::save_committed` saves
what is committed and leaves the transaction open: a disk writer that shares
a document with code holding a transaction never stores, or commits, that
code's pending writes. Pinned by
`crates/core/tilo-automerge/tests/committed_readers.rs`.

# Tilo patch: a deletion of many elements is one walk and few splices

Deleting `n` elements sought each one by index again and wrote its successor
with a splice of seven columns: taking back a paste of a mebibyte of text was
a million seeks and seven million splices, ten seconds in a debug build where
the paste itself, written as one batch, took one.

`TransactionInner::inner_splice` now finds the elements once
(`OpSet::seek_run_by_index`: the first as before, the rest by walking on
from it), makes each delete as it did (its id counts the ones before), and
writes the successors with `OpSet::add_succ_run_with_undo`: side-by-side
elements of one live op each, as a paste leaves them, take one splice per
column; any other element is written alone, as before. Each element's
successors are placed as though those before it had theirs, so each delete
holds the undo it held before and a rollback takes them back one by one.
The change is the one deleting the elements one at a time makes. The marked
spots are `TILO(run-delete)` in `transaction/inner.rs` and `op_set.rs`.
Pinned by `collaboration`'s
`a_run_deleted_at_once_is_the_change_one_at_a_time_makes` (tombstones, a
list element two writers set, characters wider than one unit, a rollback).

# Tilo patch: a diff between two versions walks what differs

`diff(before, after)` walked every object of the document, and every op of
each, to find the few that differ: taking back one word in a record that
holds a mebibyte of text read the whole text twice (forward and back),
about 220 ms in a debug build. An object holds a difference only if it holds
an op that one version has and the other lacks, or one such an op
succeeds. `OpSet::objects_changed` finds those objects from the ops whose
counters lie between the two clocks (the column search a change's export
uses), adds every object above them, and `DiffIter` descends only into
those, and into everything under an object that appears in the later
version, as before. An object it leaves out is in both versions with the
same ops visible, as is everything under it, so the walk logs the same
patches. A diff of the current state (`ClockRange::Current`) walks
everything, as it must. Pinned by
`crates/core/tilo-automerge/tests/diff_walks_what_differs.rs`, and what an undo
pays for it by `collaboration`'s `undo_of_a_small_step_costs_the_step_not_the_record`.

# Tilo patch: read a past version without moving the view

`AutoCommit::read_at(heads, read)` hands `read` the document as an isolated
document reads it at `heads`, and puts the view back. `isolate` and
`integrate` do the same reads but log the patches between the two views,
which a diff cursor's index then holds: a reader of history that peeks at a
past version must not hand a rendering host's `diff_incremental` the way
there and back. The marked spot is `TILO(read-at)` in `autocommit.rs`. Used
by `tilo-ui`'s history log to read a change's before and after.

# Tilo patch: what last wrote in an object, from its own ops

Notes shows when a note was created and last edited. It found that by
decoding every change of the notebook and following which objects each one
touched: 12.6 s on a page for a notebook of a thousand long notes, before
the open note could show either date. Every op's id names the change that
made it (`ChangeGraph::opid_to_hash`), so the same answer is in the note's
own ops. `Automerge::latest_changes_within(obj)` reads the id and successor
columns of `obj` and of every object made inside it, deleted ones included,
keeps each actor's newest counter there (the op that made `obj` counts), and
answers the changes those counters belong to: per actor, the newest change
that made, set, overwrote or deleted anything in the object. It reads only
those objects' ops, whatever else the document holds; `work().object_ops`
counts them. `Automerge::change_writes_within(hash, obj)` tells whether one
change wrote in `obj` or below it from that change's own ops (the search
`objects_changed` makes for a diff, factored into `objects_written`) and
the objects' parents, so a reader that already knows the answer follows new
changes without reading the object again. The marked spots are
`TILO(object-history)` in `automerge.rs` and `change_graph.rs`. Pinned by
Notes' `metadata_reads_the_open_note_alone`.

# Tilo patch: load a document a number of ops at a time

A page has one thread to draw, answer input and load records on. Once a
record's change hashes are known (a page verifies them in a worker), what is
left of loading it is building the op set's indexes from its ops
(`reconstruct_known`): about half of a load, over a second on a page for a
company's tracker, in one call. `Automerge::load_in_slices(bytes, hashes)`
takes exactly one document chunk and the hashes a verified load of those
bytes listed, and `LoadInSlices::step(ops)` indexes that many more ops, so
the caller can stop between frames. `reconstruct_known` is now the same
`KnownLoad` stepped once over every op; a step that resumes re-reads the op
before it to tell whether the index flushes, so the indexes, change graph
and saved bytes are the ones a single load builds. `LoadInSlices::finish`
returns the document, and `AutoCommit::from_document` wraps it as
`load_with_options` would. Bytes that are not one document chunk, or hashes
that do not fit them, answer `None` and load as before. The marked spots are
`TILO(load-in-slices)` in `automerge.rs`, `autocommit.rs` and
`storage/document.rs`. Pinned by
`crates/core/tilo-automerge/tests/load_in_slices.rs`.

# Tilo patch: a text made in a batch is made with its marks

A new record's texts and a document's new paragraphs are made in one batch
(`batch_create_object`), but each mark over them (who wrote a text, a bold
run, a link) was a `mark` after it: two inserts, each a query for its
anchor and a splice of every op column. A record with a few marked texts
paid more for its marks than for the rest of it.

`hydrate::Text::with_mark` adds a mark, with how it expands, to a text
being made, and the batch writes the marks with the text
(`BatchInsertion::splice_marked_text`): the same ops `mark` would add, one
after another once the text is written, under the same keys (each anchor
found as `OpSet::query_insert_at` finds it, sticky anchors included) and in
the same op-set order, with the ids those calls would give them, after the
text's letters. A mark's ends must fall between the text's elements; the
batch checks every text's marks before it makes any op
(`check_written_marks`), so a refused batch leaves nothing half written. The
marked spots are `TILO(batched-marks)` in `transaction/inner.rs` and
`hydrate/text.rs`. Pinned by `tests/batch_marks.rs`: random texts with
marks of every expand kind save byte for byte as the same text marked
after; edits and marks made alongside merge alike; a rolled back batch
leaves the document as it was. Upstreamable.

# Tilo patch: read back the change just made, and where a change writes

Everything that follows a local write reads the change it just made: the
view of the record refreshes from what it touched, the write answers the
items it made, a worker hands the change on. `get_change_by_hash` and
`get_changes` built that change again from the op set each time, and each
reader decoded every operation into a legacy op (an actor id cloned per
object, key and predecessor, a string per inserted character) only to learn
which objects and keys it touched. The document now keeps the change it last
made locally as the transaction built it (`Automerge::local`), and hands it
back for its hash, or as the changes since the version it was made on while
it is the only head. `Automerge::change_touches(change)` names where a change
the document holds writes, read from the operations' object, key and action
columns alone (`iter_touches`): each object once per map key it writes there
(`None` for a position in a list or text), and each object it makes with
where it makes it, as ids of this document. The marked spots are
`TILO(local-change)` and `TILO(touches)` in `automerge.rs`,
`transaction/inner.rs`, `change.rs`, `storage/change.rs` and
`storage/change/change_op_columns.rs`. Pinned by
`crates/core/tilo-automerge/tests/change_touches.rs`.

# Tilo patch: ask whether a document holds a change without rebuilding it

`get_change_by_hash` rebuilds the change from the op set, which walks the
whole document: about 50 ms on a document of a thousand tracker issues. Tilo
asked it only to learn whether a document holds a change (whether a reader's
heads are still in it) many times per received write, so a page catching up
on a large record spent seconds rebuilding changes it threw away.
`ReadDoc::has_change`, with `Automerge::has_change` and `AutoCommit::has_change`,
answers from the change graph's hash index. Pinned by
`crates/core/tilo-automerge/tests/has_change.rs`.

# Tilo patch: a text written at once goes into the op set as runs

Writing text makes one op per letter, and the op set took each op into each
of its twenty-odd columns one value at a time: a list of 200 tracker issues
with a 2 KB description each spliced 400,000 ops value by value, more than a
third of the time it took to write them. `Columns::splice` now hands each
column the ops' values as runs of equal values (and runs of equal steps in a
delta column, such as the letters' counters), so a text's letters cost each
column a comparison per letter and one write per run. A letter's op is made
straight from its slice of the text, an ASCII letter borrowing its string
from a static table. `hydrate::Text` keeps a text made from a string as that
string until a patch edits it, so writing a new text builds no tree of its
letters to read them back out of. The op set, the changes and the saved
document are byte for byte the ones made before. The marked spots are
`TILO(run-splice)` and `TILO(written-text)`; `Work::column_runs` counts the
runs. Pinned by `crates/core/tilo-automerge/tests/new_text.rs`.

# Tilo patch: objects made side by side go into the op set together

A rich text written from markdown makes each paragraph as an object under its
own key of the text's map of paragraphs, and each made object cost two
splices into the op set: one for the op making it, one for what it holds.
A splice costs every column a seek to its place and a rewrite of the slab
there whatever it carries, so a list of 200 issues of five paragraphs each
spent a third of its time on 2,000 splices of next to nothing.
`AutoCommit::batch_create_objects` makes several objects under keys of one
map at once: the keys' ops go in with one splice wherever they sit side by
side (always, under a map just made), and everything the objects hold with
one more. A key that already holds something, a key given twice, or a
transaction reading an older document puts each key's op in as before. The
document is the one making each object in key order gives, byte for byte.
The marked spot is `TILO(batch-siblings)`; `Work::op_set_splices` counts the
splices. Pinned by `crates/core/tilo-automerge/tests/new_text.rs`.

# Tilo patch: a change takes its ops' values a run at a time

Committing a transaction encodes its ops into the change's columns, and
each column took the ops' values one at a time: committing a list of 200
issues encoded 300,000 letters value by value into a dozen columns, a
tenth of the time the list took. `write_change_ops` now hands each column
runs of equal values (a text's letters share their object, action, key
and value kind), so a column pays a comparison per op and one append per
run. The change is byte for byte the one made before. The marked spot is
`TILO(change-runs)`; `Work::change_runs` counts the runs. Pinned by
`crates/core/tilo-automerge/tests/new_text.rs`.

# Tilo patch: a patch's path does not list its parents

`PatchBuilder::get_path` found where an object sits by listing every entry
of its parent (`map_range`, `list_range` or `spans`) and noting each child
object's place, the first time any child of that parent was asked for. A
patch log is built afresh for each apply, so taking one change to one
entry of a map of N entries listed all N: a synced folder's record holds
an entry per file, and recording a change to it with patches grew with
every file the folder held, about a tenth of the time a device spent
moving 1,500 files to a server. It now looks up the object's own op
(`OpSet::parent_object`, which `Automerge::parents` uses too) for its
parent, its key or index and whether it is visible, and remembers that
place in the same map. The patches are the same; an object whose op is
not visible still gives no path. The marked spot is
`TILO(patch-path-lookup)`. Pinned by
`crates/core/tilo-automerge/tests/patch_paths.rs`, which compares patches
with crates.io `automerge` 0.12.0 for changes deep in maps, lists and texts
of thousands of entries while entries are inserted before them, deleted
under a concurrent edit and delivered out of order.

# Tilo patch: a change is built once and signed after

A workspace signs every change with the device that wrote it, in a footer of its own, and a
change's hash covers that footer, so signing it the ordinary way built each change twice.
`AutoCommit::pending_change` exports the open transaction's change, `Change::signed_body` is the
part a signature is over, and `Change::with_signature_footer` with `AutoCommit::commit_pending`
commit that change with the footer spliced on. The marked spots are `TILO(pending-change)` and
`TILO(commit-built)`. Pinned by `crates/core/tilo-peer-state`'s workspace admission tests.

# Tilo patch: a copied document keeps room for its next footers

A workspace writes each change on a copy of the document it holds, and every change carries its
device's signature in a footer. The change graph keeps all footers in one buffer, which a copy
took at its exact length, so the next change's footer copied the whole buffer a second time. A
copy now keeps room for a few thousand bytes more. The marked spot is `TILO(extra-headroom)` in
`change_graph.rs`. Measured by `crates/core/tilo-peer-state`'s `workspace-change-cost` check.
