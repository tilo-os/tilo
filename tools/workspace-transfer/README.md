# Copy selected historical workspace content

This is a partial, owner-operated recovery tool. Keep the historical server, API, identity,
workspace and independent backup together. Never start a new daemon on their storage.
The destination gets new records with new IDs and history. Membership, ownership, signatures,
grants, authors, timestamps, issue numbers, comments, links and credentials stay on the source.
No sign-in or group migration is performed.

Use Python 3 and the matching authorized Tilo CLI in each environment. Use only a newly created,
isolated offline destination that you own. Keep other writers paused for a consistent snapshot.
Files uses `files#write-file` with `replace=false` for every creation, including retries.
If a name is taken during import, inspect the destination before retrying. Upgrade both
the CLI and service if this action is unavailable. Never substitute `files put`.
The reader needs the selected-workspace content fix and headless record export support.
Keep the plaintext archives private. Only use archives you made and reviewed yourself.

Choose a private output directory on a filesystem that supports hard links. Use a new
filename and a path without symlinks. For both export and inspection, the tool finishes
and syncs a private file in that directory before publishing the final name. If two
copies race for one name, only one can create it. A failed write leaves that name free
for retry unless another writer took it. After a power loss or forced termination,
a hidden `.tilo-transfer-*.tmp` may remain. Never import a staging file.

## What can move

- Tasks carries backlog or completed issue titles and completion state. Bodies, labels,
  projects, attachments, comments, assignments, parent relationships, links and other
  non-default details require manual export. Original issue numbers and ranks are not restored.
- Notes carries uniquely titled, single-block Markdown notes. Readback uses Markdown export
  so emphasis is checked. Nested notes must follow their parent in depth-first order. Tags, pictures, links and multi-block notes require
  manual export. Block identifiers and edit history remain on the source.
- Files carries complete UTF-8 text up to 256 KiB per file, including relative paths.
  It checks all pages of a folder listing or long document and the final byte count.
  Binary files, larger documents, incomplete reads and empty folders need separate review.
  File metadata and old content references are not restored.
- Other applications, discussions, membership and cross-resource relationships require separate
  review on the old system. The tool only inspects the requested collection. Review inbound
  references and any associations outside these views before using the copies.

## Copy only the text files you need

Use this when an unrelated binary file or empty folder prevents a whole-tree export.
You need a working native source that you own and keep locally. If startup refused
the profile, [preserve the complete profile and backups](../../docs/recovery.md#when-workspace-membership-fails-verification-after-an-upgrade).
This tool uses the authorized CLI. It cannot open the underlying store.

Pause other writers and sync. Confirm the source UUID with `tilo --json do account/workspaces#list`.
Use the exact relative paths shown in Files. Repeat `--only-file` for every document you
want together in one archive. For example, from this directory run the following review.

```sh
python3 transfer.py inspect files "$SOURCE" review.json --native-source \
    --only-file 'Studio/Brief.md' --only-file 'Studio/Costs.csv'
```

Check the selected paths and count in the private report. The tool lists their containing
folders and reads only the named files. A directory does not select its contents. A missing,
unreadable or changed selection stops the export. Both reads must agree on the path,
file ID, modification time, byte size and text. A replacement with identical text still
stops the copy. The archive contains only each path and its text alongside the archive
header. Check the path, access and file format on the source. Keep unsupported documents
there. To copy a smaller set, explicitly review that set again. Omitting every
`--only-file` requests the entire tree.

```sh
python3 transfer.py export files "$SOURCE" selected.json --native-source \
    --only-file 'Studio/Brief.md' --only-file 'Studio/Costs.csv'
```

Use new filenames and keep both outputs private. Review the paths and text in the archive
before moving it. In a separate, empty destination that you own, confirm the destination UUID
independently and import the same archive as a unit.

```sh
python3 transfer.py import files "$DESTINATION" selected.json --confirm-destination "$CONFIRMED_UUID"
```

After an interruption, retry this same import with the unchanged archive. Matching copies
are left in place. The importer checks visible names, types and sizes before reading
file bodies, after each creation and at final verification. An extra file or folder
stops the import without opening the extra file. Check the copies before relying on
them. Retain the original workspace, including all unselected data.

## Native content from a recent workspace

With the original matching CLI and daemon running on their own storage, choose the local
workspace you own from `tilo --json do account/workspaces#list`. Select one collection
at a time. For example, review Notes first, then export to a new file.

```sh
python3 transfer.py inspect notes "$SOURCE" notes-review.json --native-source
python3 transfer.py export notes "$SOURCE" notes --native-source
```

Repeat with `tasks` or `files` and separate filenames as needed. Use the ordinary import
commands below in the separate destination. Omit `--native-source` for the historical
Issues and Pages interfaces. There is no automatic fallback between formats.

The native reader follows the app listing and each collection to its last page on both
sides of the copy. When a full page of 25 records has no continuation, the reader
asks for one record after the last ID. An empty answer confirms the end, including
at 25 or 50 records. An extra record or a failed check stops the copy. Pause writers
and sync throughout the transfer. These checks do not lock the collection.

If a previous archive has exactly 25 records, check it against the
source. Older tools could stop at the first page and still report success. Keep that
archive and the original workspace. Inspect again, export to a new name and check the
last records before relying on the copy. Use a fresh destination for a new archive.

The reader uses record fields and each note's Markdown action. When a collection shows
only a preview of a note, the reader checks the full note against that preview. If
the full text is still cut or the remaining pages are unavailable, keep the source.
It accepts backlog and done tasks with priority and uniquely titled notes in tree order
with their pins. Keep archived notes, rich embeds, other task details, projects, tags and unfamiliar fields
on the source. Review empty, multiline, padded or title-prefixed note bodies manually
because the Markdown action can trim text or omit a repeated heading. Check the exported
Markdown against the original before importing. Discussions and inbound relationships
outside these views cannot be inventoried. Files use the same complete text reads as below.

The fictional native check used 477e1436bbd8 with a separate d6fc96f9bca development
destination. This covers those interfaces only. To check the two-record sample in
`check.py`, create its tasks and nested notes with `so.tilo.tasks#new_tasks` and
`so.tilo.notes#new_note`, passing the first note's item address as the second note's
parent. Create the files as below. Export all three collections into a new directory
as `tasks`, `notes` and `files`. Restart the source and run
`python3 check.py "$SOURCE" "$ARCHIVE_DIRECTORY" --check-source` to compare fresh
exports with both the original bytes and the expected sample. Then follow the destination
interruption and restart check below.

## Run

On the historical side use the workspace UUID and a new output filename. Each command exports
one collection. If it fails, retain the source and review that collection manually.

```sh
python3 transfer.py export tasks "$SOURCE" tasks
python3 transfer.py export notes "$SOURCE" notes
python3 transfer.py export files "$SOURCE" files
```

Move only the reviewed archives. In the separate destination profile check the exact UUID using
`tilo --json do account/workspaces#list`. Enter the selected UUID independently for confirmation.

```sh
python3 transfer.py import tasks "$DESTINATION" tasks --confirm-destination "$CONFIRMED_UUID"
python3 transfer.py import notes "$DESTINATION" notes --confirm-destination "$CONFIRMED_UUID"
python3 transfer.py import files "$DESTINATION" files --confirm-destination "$CONFIRMED_UUID"
```

Native version 1 archives can include a boolean `pinned` or a task `priority` of
`none`, `low`, `medium`, `high` or `urgent`. Older rows without these fields match only
unpinned notes and tasks with no priority. Unknown values or fields stop the copy.

For pins or nondefault priorities, append `--writers-paused` to the import command only
after isolating the destination and pausing every other writer, including sync. This flag
expresses your confirmation only. It neither pauses writers nor acquires a lock. Creation
and the metadata action are separate. The CLI offers no conditional write or atomic
transaction. An edit after the last read could be overwritten. If exclusive access is
unavailable, keep the collection on the source.

Each creation must return one ID per new record in order. The importer checks those
IDs against the destination before attaching a child, setting metadata or reporting
success. If the reply is missing or ambiguous, or the IDs differ, stop and inspect
the destination. A creation may already have succeeded. Keep the records intact.
A later run can compare an existing prefix with the archive but cannot recover a
lost creation receipt. If you cannot establish which records are yours, use a fresh
destination.

Only a record just created by this invocation can receive a metadata action. If interrupted
between actions, retry stops on the mismatch. When only the last record's pin or priority
is missing, the message gives its position in the archive, counting from one. A deliberate
edit can look the same. Inspect the new record against the archive.
If you can establish it is your unfinished copy, set its pin or priority in Notes or Tasks
and retry. Otherwise keep the original and use a fresh destination.

Retry the same archive in the same workspace. Existing tasks and notes must match an ordered
prefix, and existing file paths must match their text. A mismatch stops the import. Successful
earlier actions remain visible. If verification fails, keep the old environment and inspect the
new records before deciding whether to continue. No rollback step writes to the source.

## Product check

Run `t test policy/unit/workspace_transfer` from the repository root for the offline transfer checks.
They use fictional CLI replies. The following product check requires separate disposable workspaces.

The fictional source used the CLI, API and server from 0e60744816d on loopback. In a fresh
disposable workspace the following actions prepare the fixture before export.

```sh
tilo -w "$SOURCE" do tasks#create title=Maple
tilo -w "$SOURCE" do tasks#create title=Elm status=done
tilo -w "$SOURCE" do notes#import-markdown title=Birch 'images=[]' 'markdown=Morning **dew**'
tilo -w "$SOURCE" do notes#import-markdown title=Pine 'images=[]' 'markdown=Café on the *hill*'
for folder in North South; do
    printf '%s woodland 🍁\n' "$folder" > Oak.txt
    tilo -w "$SOURCE" files put --to "$folder" Oak.txt
done
```

Restart both source services with the same disposable state and export to new names.
Compare each archive with its original using `cmp`. The checked native reader pair was
ecdfca601c5 with the selected-workspace fix c0da4b7c560. Use a new second workspace created
by `account/workspaces#create` in a different disposable profile. Run
`python3 check.py "$DESTINATION" "$ARCHIVE_DIRECTORY" --interrupt`, restart the daemon,
then repeat without `--interrupt`. This test deliberately stops after each collection's first
successful write, retries through the CLI, checks conflicting archives and missing confirmation,
and verifies the resulting records. It assumes the two tasks have different completion states.

## Review before copying

Run `python3 transfer.py inspect files "$SOURCE" files-review.json` with a new filename.
Repeat for notes and tasks. A nonzero exit means keep that collection on the source and
review the report. Files lists paths that could not be read completely as text and their
byte sizes when known. A failed text read can mean binary data, a format limitation or
missing access. Keep those files separately on the original system.

Native Notes and Tasks list the positions of unsupported records, counting from one,
with attachment or picture counts when the app exposes them. The report omits attachment
contents and addresses. No partial archive is created. A failed collection read, a
collection-wide constraint or a historical-format check can stop inspection early.
The report covers only the requested view.
It cannot inventory hidden relationships or detect secrets in free text. Review content
before transfer. Keep reports private alongside the archives.

Export compares two reads. Keep both workspaces quiescent throughout. Matching reads
cannot establish an atomic snapshot. Use a fresh destination and retry only your own
unchanged archive. Identical pre-existing records cannot be distinguished from a retry.
The importer rejects ambiguous file paths and requires printable NFC names.
A note's optional parent is the zero-based position of an earlier ancestor in the archive.
The importer resolves it against the verified destination prefix and checks the parent on
readback. Keep issue links on the original. The destination relation action needs a specific
task reference and title matching cannot establish the identity of a linked issue.

For a reader-only check without a historical service, pass `--fixture --interrupt` to
check.py with a new directory and a fresh disposable destination. Restart the daemon and
repeat without either flag. This creates fictional input with a nested note and exercises
the reader only. Add `--details` when creating the fixture to exercise a pinned child,
an urgent completed task and conflicting older archives. This check does not establish
historical export compatibility.
