# The words the documented examples declare. A declaration names its records
# and actions by the catalogue beside its crate, so an example that declares
# one reads them here: it builds, and a `compile_fail` example fails for the
# mistake it shows rather than for a key this file lacks.

doc-shelf = Shelf
doc-shelf-lend = Lend a book
doc-shelf-loans = Return a loan
doc-shelf-clear = Clear the shelf
example-note = Note
example-note-edit = Edit the note
example-todo = Todo list
example-todo-add = Add an item
example-todo-set-done = Mark an item done or not done
example-backups-back-up = Back up now
example-backups-restore = Restore a snapshot

# The name an item nobody named is offered under: the label field it has none of is the record's
# own, so the word stands in wherever the item is listed, in the reading person's language.
resource-unnamed-item = Untitled

# What every record's own actions are called: reading it, changing a field, applying a typed
# change, and applying several as one. { $kind } is the record's name in the reader's language.
record-read = Read
record-apply = Change { $kind }
record-group = Make several { $kind } changes at once
record-field-edit = Change a { $kind } field
