# The resource log

How every change to a resource is written, ordered, checked, kept and sent
between devices, from a note on one laptop to a workspace of petabytes, thousands
of members and many servers. The engine is `crates/core/resource-log`.

## 1. Principles

- **An action is the change.** The log keeps who invoked which action on which
  resource with which arguments. What the action wrote is computed again by every
  device that reads the resource, with the same code, so a grant on an action
  means exactly that action.
- **One order per log.** Every resource is in one log, and each log has one origin
  that orders it. Nothing is ordered across logs.
- **State is derived.** A resource's fields, its history sentences, indexes and
  search all come from the log and can be rebuilt from it.
- **Big bytes are blobs.** File contents, images, video and large web responses are
  content-addressed blobs a field names. They never enter the log.
- **A device keeps what it uses.** It keeps whole logs, some resources of a log, or
  only a resource's name in its parent; everything else is fetched when a view,
  a search or an action needs it.
- **Costs follow what a device keeps, never the size of the workspace.** Opening,
  catching up, writing and searching cost what they touch.

## 2. Logs

- Every resource is in exactly one log. A resource whose type has its own readers,
  sharing or history (a note, a document, a channel, a folder tree, a tracker)
  starts a log; resources inside it share its log unless their type starts one.
  A paragraph is in its document's log; an issue is in its tracker's log.
- A log's id is the id of the resource that starts it, its root.
- The root names where it sits in the workspace tree (`ancestors`: the ids from
  the workspace down to its parent). Moving a root to another parent is a call
  (convergence §6): the parent log changes its list of children, and the moved
  log records its new ancestors.
- An invariant covers resources of one log. Anything across logs is a call, each
  part final in its own log.
- The **workspace log** holds the workspace's members, their devices, roles,
  grants, reader sets and servers. Every device that reads anything in the
  workspace keeps it whole. It is ordered like any other log.
- A log has no size limit. A device that keeps part of it keeps only the
  resources it uses (§10).

## 3. Entries

An entry is one invocation. It has a clear envelope, which anyone who stores or
forwards it can check, and a sealed body, which only the log's readers open.

### 3.1 Envelope

| Field | What it is |
|---|---|
| `version` | the entry format |
| `workspace` | the workspace id |
| `log` | the log the entry is for |
| `device` | the signing device's public key |
| `member` | the member the device writes for |
| `for` | when an agent acts, the person it acts for |
| `seq` | the device's own count of entries in this log, from 1, without gaps |
| `body` | BLAKE3 hash and length of the sealed body |
| `signature` | the device's Ed25519 signature over all of the above |

The entry's id is the BLAKE3 hash of the signed envelope.

### 3.2 Body

| Field | What it is |
|---|---|
| `target` | the resource the action is on |
| `action` | the action: a field edit (§4) or a verb (`app`, `name`) |
| `package` | the hash of the package version whose code runs the verb |
| `args` | the arguments, including everything that would differ on replay: the time, random values, a web response or its blob, and what the person saw (`done = true`, a neighbour, a character) |
| `lamport` | one more than the highest `lamport` the author's device had seen in this log |
| `touches` | the ids of the resources the action changes |
| `approval` | when the grant says Ask, the asked person's device signature over the entry's envelope without it |
| `task`, `gesture` | the run or task, and the gesture keystrokes are coalesced by |

Ids an action makes are `BLAKE3(log, device, seq, n)` for its n-th new resource.
Every device computes the same ids, the author before the entry is ordered, and no
two entries make the same one because a device never repeats a `seq` in a log.

`touches` names resources, never values. A replay that changes a resource the entry
does not name refuses the entry. It lets a device that keeps part of a log know
which entries concern it (§10.3) without running them.

### 3.3 Not stored

The values an action wrote, what it read, an entry's outcome when its origin can
read the log (§5.2), indexes, search, history sentences, presence and cursors.

### 3.4 Encoding

Postcard, positional; no field is ever skipped. Hashes are BLAKE3, signatures
Ed25519. The sealed body is a `tilo-seal` envelope under the log's reader group
key, bound to the entry's workspace, log, device and seq.

## 4. Fields and their edits

A resource has a type, a placement and fields. Field edits are built-in actions:
the platform runs them, not app code.

| Field type | Edits | How two edits combine |
|---|---|---|
| value (bool, number, text value, id, blob) | `set` | the later in the order wins; the argument is the value the person chose, never "toggle" |
| counter | `add` | additions add up |
| set | `insert`, `remove` | per element |
| text | `splice` | a sequence of characters with ids; see below |
| children | `create`, `move`, `remove`, `restore` | per child; see below |

**Text.** Every character has an id `(lamport, device)`. A splice says "insert
this text after character c" and "delete these character ranges". An insert after
c is placed after every character already after c whose id is greater, so the
result does not depend on the order the inserts arrive in, and a person's own
typing shows final as soon as they type it. Deleted characters stay as
tombstones until a checkpoint past every device's last seen position folds them.

**Children.** A child's placement is its parent, the parent's field and an order
key between its neighbours (ties by id). A move writes the placement. A move that
would put a resource inside itself is refused when it is applied: the order
decides which of two crossing moves comes last, and that one is refused on every
device. Removing a resource marks it removed with all it holds; restoring brings
all of it back.

**Blobs.** A blob field holds `(hash, length)`, the hash being the plain BLAKE3
hash of the bytes. The bytes never enter the log. They move as verified ranges in
the format iroh-blobs uses: the bytes of whole 16 KiB groups plus the inner hashes
that prove them, 0.4 % more than the bytes. A receiver checks each group against the
hash before it counts as held, so a device can take any range from any device that
has it. On disk a blob is its bytes, its tree of inner hashes, and, for a blob held
in part, the list of ranges held. Adding a file reads it once, copying and hashing
in the same pass.

A server that orders or stores an entry naming a blob it lacks fetches it from the
device that sent the entry, and from the entry's author when that device does not
have it yet: a second server can hear of an entry before the origin holds its bytes.
Each range moves on to the next device by itself. A device reading part of a large file fetches that part
from the servers placing the log, the next server when one does not answer. Blobs
are served only to the workspace's devices. A device that keeps a resource pins the
blobs it names; a blob nothing pins is dropped.

A verb is app code. It reads and writes through the same field edits, so
everything it does is one of the rows above. Its type's `check` runs after it on
every resource it changed.

## 5. Order

### 5.1 Origins and batches

Each log has one origin: a device, normally a server of the workspace (§9). The
origin gives each entry it accepts the next position and signs batches:

| Field | What it is |
|---|---|
| `log`, `epoch` | the log and the origin's term |
| `first` | the position of the first entry |
| `entries` | the entry ids, in order |
| `grants` | the workspace log's position the origin had applied when it ordered them |
| `prev` | the hash of the previous batch of the log |
| `signature` | the origin's |

The batches chain by `prev`. A device that has one batch hash it trusts can check
every entry after it. Two batches of one origin with the same log, epoch and
position but different contents prove the origin lied, and every device that sees
both stops taking that origin's batches.

The origin keeps each device's entries in `seq` order and drops a repeated `seq`.

A log with nothing ordered yet knows its origin only from placement, which a device
that has not caught up with the workspace can get wrong. It takes its first batch's
origin when the workspace, at that batch's grants stamp, names it a server.

### 5.2 Admission

The origin checks the signature, that the device is certified for the member, and
that `seq` follows the device's last. An origin that can read the log (a server,
which is a member device) then applies the entry: if it is refused, it gets no
position and its author is told why. So every entry in such a log applies on every
device. An origin that cannot read the log orders what passes the clear checks, and
every device refuses a bad entry at its position, the same way, with the same
reason.

### 5.3 Provisional, then final

The author's device applies its entry at once, as provisional, and sends it. When
the origin's batch comes back, the device applies the ordered entries and applies
its remaining provisional ones on top again. An entry that is refused at its
position is taken back and its author is told. Field edits that combine by the
table in §4 (text, counters, sets, children) give the same result in any order, so
they show as final at once.

When a batch opens with the device's own provisional entries, in the order it made
them and checked under the same grants, nothing came before them: they are already
applied as ordered, and the device confirms them without running anything again.

Text splices commute: a character's place comes from its id and its anchor, not from
when it arrives. So when every provisional entry and every entry of the incoming
batch is text splices, no two of them delete the same character, and no type they
touch has a `check` that reads text, the device applies the batch on top of its
provisional entries without taking them back, and moves them to their new
positions. The result is the order's, down to when each resource last changed. Two
people typing into one text replay nothing; a device replays its own entries only
when a non-text entry, an overlapping delete or a change of grants lands between
them. An app declares whether its type's check reads text; the default is that it
does.

### 5.4 Grants stamp

Every batch carries the workspace log position its origin had applied. Every device
checks the batch's entries against the grants, members and devices at that
position, so a revoked grant or device stops counting at the same entry everywhere.

### 5.5 Epochs

An origin's term is an epoch. The workspace log names each log's origin through
its placement (§9). Changing a log's origin is an epoch certificate: the new epoch,
the new origin, the last position and batch hash it continues from, signed by a
majority of the workspace's servers. A device that sees a certificate takes only
the new origin's batches after that position; entries the old origin ordered
past it go back to provisional and are sent again.

## 6. Who checks what

| Who | Reads the log | Checks |
|---|---|---|
| author's device | yes | the grant when the action is invoked, `require`, invariants, `check` |
| a device that stores or forwards without reading | no | signature, certificate, `seq`, size and rate |
| origin | usually | the same, then applies the entry (§5.2) |
| every device that reads the log | yes | replays at the position: grants at the batch's stamp, approval, `touches`, `require`, invariants, `check` |

One bad entry is refused on its own; the log stays readable.

## 7. Identity and permissions

- **Members.** A person is one identity key. A member is a person or an agent
  acting for a person. The workspace log lists members and their roles.
- **Devices.** A device has its own key, certified by its person's identity key.
  The workspace log lists the certificates it accepts and their revocations. An
  entry counts only if its device was certified for its member at the batch's
  grants stamp.
- **Grants.** A grant gives a member or role Allow, Ask or Deny on a scope (a
  resource, its children, or everything below it), optionally one resource type
  and one action. The most specific grant wins: a deeper scope, then a named type,
  then a named action, then a person's own grant over their role's, then Deny over
  Allow. No grant means no. A field edit is an action too (`title#set`).
- **Ask** is answered at invocation: the entry carries the asked person's approval
  (§3.2), so a replay accepts it without asking again.
- **Agents** act for a person: an entry with `for` needs the agent's grant and the
  person's.
- **Reading** is holding the reader group's key. A log names its reader set; logs
  with the same reader set share a key group; removing a reader rekeys it. A server
  reads a log only if the workspace made it a reader.
- **The workspace log checks itself.** Its first entry, by the founding member's
  device, makes the founder a member with every grant. Every later entry is checked
  against the workspace log's own state before it.
- **The directory over time.** A device keeps the workspace's members, devices,
  grants and servers as one list of versions per key, each with the position it took
  effect at, and appends to them with the resources each workspace entry touched.
  Reading at a position ignores later versions, so a batch is checked at its stamp
  however far the workspace has moved since. The size is the number of changes. A
  grant is found through its scope, so a check reads only the grants on the
  resource's own chain, whatever the workspace's other grants.
- **A directory that starts late.** A device that took the workspace as a `State`
  has versions only from that position on, and cannot check a batch stamped before
  it. It says where its directory starts when it follows a log, and a server whose
  stored batches carry an older stamp answers with a `State` instead.

## 8. State, history and retention

- **State.** For each resource: its type, placement, fields, and `changed`, the
  position that last changed it. For each parent and field: its children by order
  key. A device's state of a log is a position plus what it keeps at that position.
- **Checkpoints.** A device writes its state of a log at a position, to restart
  without replaying and to let history before it go to colder storage. A checkpoint
  holds no entries.
- **History** is the entries. A sentence ("Ada moved *Plan* to Done") is rendered
  from an entry. Values before and after come from replaying from a checkpoint
  before it, on whichever device keeps that history.
- **Undo** is a new action whose arguments are the values before, checked like any
  action.
- **Retention.** Servers keep every entry. A device keeps what it opened, within a
  byte budget. A workspace can name a retention period after which servers keep
  entries only in cold storage.
- **Redaction.** An entry's sealed body can be dropped while its envelope and hash
  stay, so the chain still checks; replays past it start from a checkpoint after it.

## 9. Servers and placement

- A server is a device of a member the workspace names in its servers list, with a
  replication factor. Servers read the logs the workspace makes them readers of.
- **Placement.** A log's servers are the first `r` servers by rendezvous hash of the
  log id over the servers list. The first is its origin; the others follow the log
  whole and take over through an epoch certificate (§5.5).
- Adding or removing a server changes the list; each log moves to its new servers by
  their fetching it whole, then the new origin's epoch certificate.
- **The change feed.** Each server keeps a feed of `(log, position)` for the logs it
  orders, with its own cursor. A device reads the feeds of the servers placing the
  logs it keeps.
- Every server keeps the workspace log whole.

## 10. Sync

### 10.1 What a device keeps

For each log, one of:

| Keeps | What it has |
|---|---|
| nothing | the log's root as a child of its parent (id, type, label) |
| part | some resources of the log at a position, and the batches after it |
| all | every resource of the log, and the batches after it |
| history | all, and every entry from the start |

What views show, what searches and agents read, and what the person pins decide
it. A byte budget drops what was used longest ago, never a provisional entry and
never anything a server has not confirmed it stores.

### 10.2 Messages

| Message | Answer |
|---|---|
| `Submit(entries)` | `Accepted(log, positions)`, `Refused(entry, reason)`, or `Redirect(log, origin)` from a server that does not order the log |
| `Fetch(log, resources)` (by id, or a parent's children in a range) | `State` holding those resources |
| `Follow(log, from, keeps, stamps_from)` | the batches after `from` when there are at most 1,024 positions to cover, the server stores them, and none is stamped before `stamps_from` (where the device's directory starts); else a `State` holding what the device keeps that changed after `from`; then batches as they come, with entry bodies for every entry if it keeps all, else for those whose `touches` it keeps |
| `History(log, range)` | entries and batches |
| `Feed(since)` | `(log, position)` for the logs the device follows that moved, and the next cursor |

A `State` answer carries the log's head, the resources, and what it covers, signed
together by the answering server:

| Covers | What the device concludes about resources it keeps and the answer leaves out |
|---|---|
| whole | there are none: these are every resource of the log |
| since `p` | when the device is at `p`, they did not change and are current at the head |
| asked | they may have changed, and are fetched again |

A device asks the log's server; a server that does not place the log answers with
the servers that do. Two member devices sync with the same messages, so a laptop
on the same network serves a phone without any server.

### 10.3 Keeping part of a log

A device that keeps part of a log applies an entry whose `touches` name nothing it
keeps by skipping it, and applies the rest. An entry it cannot run because the
action reads a resource it does not keep marks the resources it touches as stale;
the device fetches them again at a later position and goes on from there. What a
device shows is always either computed by itself or signed by a server, at a
stated position, and a view shows what is still missing as missing.

### 10.4 Catching up

A device back from offline reads the feeds of its servers and follows each log that
moved from its own position. For a short gap the answer is the batches; for a long
one it is a `State` covering what changed since that position. Neither costs more
than what changed, and a long gap replays no entry.

### 10.5 Speed

- Entries, batches and state travel as postcard frames, many per message; one
  signature covers a batch or a `State` answer, never each resource.
- Applying an entry costs its action plus its touched resources. A text splice
  changes the text in place and records how to take itself back, so its cost is the
  runs it walks, not the length of the text.
- Blob bytes go from disk to the network and back as verified ranges (§4); the log
  carries only their hashes.
- Measured on one core, release build, every device and server simulated in one
  process with every entry signed and checked:
  - typing 4,400 entries per second end to end through three servers, the text
    staying one run, and 3,800 per second into a text of a million characters;
  - creating 60,000 to 79,000 resources per second in groups;
  - opening a log of 20,000 paragraphs whole at 114 MB/s;
  - the file store appending at 770 MB/s and reading back at 400 MB/s;
  - adding a 1 GiB file at 750 MB/s (copy, hash, sync), and moving it between two
    devices at 685 MB/s with both ends checking;
  - a workspace of 10,000 members, 10,050 grants and 5,000 logs on 20 servers: a
    grant check takes 125 ns, opening a document costs 716 bytes as it does with
    1,000 members, and origins spread 217 to 281 logs per server.
- Measured with every device and server on its own thread, talking TCP on
  localhost, release build, on a shared build machine: a 1 GiB file reached both
  servers placing its log 3.3 to 5.9 s after it was added, and a phone fetched it
  whole at 330 to 720 MB/s; two devices typing into one text at once made 2,900
  entries per second between them, and all four copies were equal 14 ms after the
  last key.

## 11. Opening a file

Opening `projects/plan.odt`, which the device has never had, in a workspace placed
on six servers:

1. The path resolves through the folder tree log. The device keeps the folders it
   browsed; otherwise it fetches the path's folders' children.
2. The tree names the document's log. The workspace log's servers list and the
   rendezvous hash give its two servers.
3. `Fetch` the document's root and its first paragraphs; `Follow` from that
   position. One round trip; the document's history is never sent.
4. Pictures in view come as blob ranges.
5. The rest of the document comes behind, so search and editing anywhere work.
6. Typing is splices; each is final at once on screen, ordered by the document's
   origin, and sent to the other server and the devices following the log.

An `.odt` file read through the mount is the document exported at a position; a
program writing it back is an import that turns the difference into actions, so it
merges with what others typed meanwhile.

## 12. Targets

- An action is local work plus at most one round trip, with no fixed waits.
- Bulk writes run at 1,000 actions per second or more on one log; costs are the
  same at 0, 1k and 25k resources.
- Opening a resource costs what its first view shows, whatever the log's history.
- Files move at the speed of the disk and the network.

## 13. In Tilo

This replaces Automerge documents as the store of resources: their change graph,
the whole-document load, the worker that sandboxes peer bytes, and resources split
into chained parts. Reading and verb replay through the app's model module, sealed
signed frames, key groups, the action policy, iroh-blobs and the resource store's
index stay, and take their input from the log.
