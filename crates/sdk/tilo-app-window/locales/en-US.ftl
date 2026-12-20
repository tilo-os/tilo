## tilolang app window chrome. Everything a person reads inside an app comes from the app's own source.

tilolang-title = Apps
tilolang-home-heading = Apps
tilolang-home-empty = No apps are installed.
tilolang-open-failed = This app could not be opened.
tilolang-open-write-refused = This workspace blocked a change the app needs to start.
tilolang-save-write-refused = This workspace blocked the change.
tilolang-disconnected = This app stopped responding
tilolang-reopen = Close this window and open the app again.
tilolang-view-failed = This couldn't be shown
# A view whose read the device keeping its data did not answer, read again on the next change.
tilolang-view-unanswered = The device keeping this didn't answer
tilolang-try-again = Try again
tilolang-retry-stale = This change can’t be retried. Review your edits and save again.
tilolang-page-paused = Browser is disconnected. This page is read-only.
tilolang-page-paused-image = Last view of this page
tilolang-page-reopen = This page couldn’t reconnect. Open it in a new tab to continue.
tilolang-seen-failed = What this window showed could not be marked as seen.
tilolang-back = All apps
tilolang-detail = Details
# The page a window showed of a resource the workspace no longer holds, wherever the removal came
# from: another surface, an agent or another device.
tilolang-gone = This was removed.
# The Ask bar's question, naming the action as its package does ("Allow “Search”?").
tilolang-ask-action = Allow “{ $action }”?
tilolang-ask-confirm = Allow
tilolang-ask-decline = Decline
# Who proposes what waits on an item, said in the line that carries what it would do
# ("Scout suggests: set the due date to Sat").
tilolang-suggestion-says = { $name } suggests:
tilolang-suggested-by = suggested by { $name }
tilolang-ask-always = Always allow
tilolang-ask-denied = You don't have permission to make this change here. Ask a workspace owner for access.
# A change that waits for the person's OK in a window with nothing to ask them through (a
# device nobody has signed in to yet): it does not run before they sign in.
tilolang-ask-nobody = This needs your OK. Sign in to allow it.
# A change the person turned off themselves, in Settings' Permissions, which they can turn back
# on there: the control beside it opens that page.
tilolang-ask-denied-own = You turned this off in Permissions.
# The same refusal, naming the workspace's owners who can allow it ("Ask Ada or Bo for access").
tilolang-ask-denied-members = You don't have permission to make this change here. Ask { $owners } for access.
# The link beside a control the person turned off: it opens Settings' Permissions page.
tilolang-open-permissions = Open Permissions
tilolang-ask-needs-approval = That change needs approval first.
# A direct edit of a field only the record's own actions change, refused in words naming it.
tilolang-field-read-only = `{ $field }` is changed only by the record's actions
# A press that needs the person's yes in a window whose device cannot ask them here (a phone):
# the call waits as their asked record, which their computer's shell shows.
tilolang-ask-answer-on-a-computer = Answer this on a computer.
# What else a call writes, one line each, under the question that allows it: the app that keeps
# the record, and what the step does there ("Also writes to Passwords: Record where an entry was
# used").
tilolang-also-writes = Also writes to { $app }: { $what }
# What a change reads as in history, worked out from the field it wrote and what it held before
# and after: a sentence goes on with it after who made it ("You moved this to Friday"). `$field`
# is the field's name in a sentence ("due", "priority").
tilolang-did-changed = changed { $field }
# A write of the field a resource is named by (a task's title), whatever its type.
tilolang-did-renamed = renamed
# A change of when something is, its times told as one span under the sentence.
tilolang-did-rescheduled = rescheduled it
tilolang-did-created = created it
tilolang-did-restored = restored it
tilolang-did-checkpoint = named this version
tilolang-did-created-record = created { $title }
tilolang-did-removed = removed it
tilolang-did-moved = moved it to
tilolang-did-taken-out = moved it out of
# What went into a set or a collection, and what came out of one ("added Friends to groups").
tilolang-did-added-to = added { $what } to { $field }
tilolang-did-removed-from = removed { $what } from { $field }
tilolang-did-assigned = assigned it to
tilolang-did-unassigned = unassigned it
tilolang-did-set = set { $field } to
tilolang-did-cleared = cleared { $field }
tilolang-did-set-date = set the { $field } date to
tilolang-did-cleared-date = cleared the { $field } date
tilolang-did-set-time = set the { $field } time to
# A flag that is now set or cleared: the field it says what it is ("done"), never a value.
tilolang-did-marked = marked it { $field }
tilolang-did-unmarked = unmarked it { $field }
tilolang-did-cleared-time = cleared the { $field } time
# What a change made over many items at once says: the action's own words are written for one
# item ("moved this to"), so the sentence counts what it changed.
tilolang-did-many = changed { $count } { $kind }
# A bound control's edit, where nothing of the field it wrote is left to say what changed.
tilolang-did-edited = edited it
# How one sentence goes on with the next field a change wrote ("… and set priority to High").
tilolang-did-and = and
# A version that wrote more than a sentence reads well: the first fields it changed, then how
# many more stand under the entry for the person to open.
tilolang-did-changed-list = changed { $names } and { $count } more
# What a window of many records says where one of them changed ("Ada changed Design review").
tilolang-did-changed-titled = changed { $title }
tilolang-did-worked-in = worked in “{ $title }”

# The catch-up a window's change mark opens: what changed since the person last looked, item by
# item, and the one move that marks it all seen.
tilolang-since-you-looked = Since you looked
tilolang-mark-all-seen = Mark all seen
# The control that opens an item a change removed, whose title cannot be read: what pressing
# it does, never the id its node stands under.
tilolang-open-item = Open
# What assistive technology calls a catch-up row's item: what pressing it does, the item, and what changed of it.
tilolang-open-named-item = Open { $item }
tilolang-open-changed-item = Open { $item }, { $fields } changed
# What the window says once the person marked a catch-up seen; its Undo takes the marks back.
tilolang-marked-seen = { $count ->
    [one] Marked 1 change seen
   *[other] Marked { $count } changes seen
}
# The people who changed one item since the person last looked, as a sentence names them ("Scout
# and Bo"); past three, the faces beside them count the rest.
tilolang-names-two = { $first } and { $second }
tilolang-names-three = { $first }, { $second } and { $third }
tilolang-names-more = { $first }, { $second } and { $count } others
# The same, offering one of several people who can allow a change ("Ask Ada or Bo").
tilolang-names-or-two = { $first } or { $second }
tilolang-names-or-three = { $first }, { $second } or { $third }
tilolang-names-or-more = { $first }, { $second } or { $count } others

tilolang-invocation-pending = Waiting
tilolang-invocation-done = Done
tilolang-invocation-asked = Waiting for approval
tilolang-invocation-declined = Declined
tilolang-invocation-failed = Failed
tilolang-invocation-denied = Not allowed
tilolang-embed-error = This block could not run
tilolang-all = All { $kind }
# The actor of a history line the person looking made.
tilolang-you = You
# The person looking, where a sentence names them after a verb ("assigned it to you").
tilolang-you-lower = you
# What a view says of a person the workspace's members' record does not name yet.
tilolang-unnamed-member = Unknown member
tilolang-nothing-open = Nothing open
tilolang-empty = Nothing here yet
# What a list says when it lists none of its kind's items: "No notes yet".
tilolang-empty-kind = No { $kind } yet
# What a body says when it holds nothing yet, naming the first thing to make: "Start your first note".
tilolang-empty-start = Start your first { $noun }
# What an empty list says under its title, where the way to start one stands.
tilolang-empty-start-here = Start one here
# What a tree says where it stands when the window's search finds nothing in it.
tilolang-nothing-found = Nothing matches
# What a heading with no words is called in a map of a document's headings.
tilolang-untitled = Untitled
# What a list's entry at its end says while it is empty.
tilolang-add = Add an item

# The title over the items of a list that are done with, folded away after the rest.
tilolang-done = Done
# The heading over the items of a list that name no group of their own.
tilolang-no-date = No date
# Said over the items of a list done with, where every one of them is: the list is not empty, it is finished.
tilolang-all-done = All done
# What one of an app's places says on another app's page when nothing stands in it.
tilolang-all-caught-up = All caught up
# A reference in rich text to something the reader cannot read, as its chip says it.
rich-text-reference-unreadable = Not shared with you
tilolang-none-selected = No { $kind } selected
# How many items a person chose, in the bar that acts on them.
tilolang-selected = { $count ->
    [one] 1 selected
   *[other] { $count } selected
}
tilolang-clear-selection = Clear selection
tilolang-sort = Sort
tilolang-dismiss-notice = Dismiss notice
tilolang-undo = Undo
tilolang-show = Show
# A page an outside call opened without moving the window.
tilolang-opened = Opened { $title }
# Typed while the window was busy with a press that opened no field, and no field had the keyboard.
tilolang-typing-unplaced = Nothing took what you typed: “{ $typed }”
tilolang-stop = Stop
tilolang-did = { $action }: { $title }
tilolang-replying-to = Replying to
tilolang-thread-replies = { $count ->
    [one] 1 reply
   *[other] { $count } replies
}
tilolang-thread-archived = Archived
tilolang-make = Make
# The system's command on every resource's menu that saves it as a file.
tilolang-export = Export…
# The system's command on every resource's menu, and what the window says once it ran.
tilolang-copy-link = Copy link
tilolang-link-copied = Link copied
tilolang-link-not-copied = The clipboard did not take the link
tilolang-from = From
tilolang-linked = Made from this
# A call held on a resource (a voice channel): the person's own controls, and what each person
# in it does.
tilolang-call-join = Join muted
tilolang-call-leave = Leave
tilolang-call-mute = Mute
tilolang-call-unmute = Unmute
tilolang-call-deafen = Deafen
tilolang-call-undeafen = Undeafen
tilolang-call-camera-on = Turn camera on
tilolang-call-camera-off = Turn camera off
tilolang-call-screen-on = Share screen
tilolang-call-screen-off = Stop sharing
tilolang-call-empty = No one is here
tilolang-call-empty-message = Join muted and unmute when you want to talk; whoever joins next hears you.
tilolang-call-speaking = Talking
tilolang-call-muted = Muted
tilolang-call-deafened = Deafened
tilolang-person-agent = Agent
tilolang-person-owner = Owner
tilolang-person-administrator = Administrator
tilolang-person-moderator = Moderator
tilolang-person-member = Member
tilolang-person-commenter = Can comment
tilolang-person-viewer = Can view
tilolang-person-outside = Not in this workspace
tilolang-call-on-camera = Camera
tilolang-call-sharing = Sharing screen
tilolang-call-from-discord = From Discord
tilolang-call-from = From { $service }

# Under a change of the person's own while no other device of the workspace has it yet, and once
# the workspace refused it.
tilolang-reach-pending = Not reached anyone yet
tilolang-reach-refused = The workspace refused this

app-activate-window = Show this window
app-activate-window-description = Bring this app's window to the front.
tilolang-form-cancel = Cancel
tilolang-none-value = None
tilolang-empty-value = Empty
tilolang-yes = Yes
tilolang-no = No
tilolang-history-of = History of { $title }
tilolang-history-changes = { $count ->
    [one] 1 change
   *[other] { $count } changes
}
tilolang-history-show = Show changes
tilolang-history-hide = Hide changes
# Read between what a value held and what it holds now, where an arrow shows it.
tilolang-change-to = to
# A step of the history holds its revert in its own menu, named by what the menu undoes.
tilolang-history-actions = Actions for this change
# Taking an older change back, as a new change that reverses it.
tilolang-history-revert = Revert this change

# Going back to an older version, read as a review before it changes anything.
tilolang-history-restore = Restore this version…
tilolang-history-review-title = Restore this version
tilolang-history-review-body = { $name } goes back to the version you picked. If anything changed here since you looked, refresh the review first.
tilolang-history-review-confirm = Restore version
tilolang-history-review-cancel = Cancel
# What a restore goes back to, and what it takes back: one line per field change.
tilolang-history-review-none = This is how the record stands now.
tilolang-history-review-more = { $count ->
    [one] and 1 more change
   *[other] and { $count } more changes
}
tilolang-history-review-refresh = Refresh review

# Naming the version a resource stands at, and the versions that carry a name.
tilolang-history-name-placeholder = Version name
tilolang-history-name-save = Save name
tilolang-history-name-why = Type a name first
tilolang-history-named = Named “{ $name }”

# Comparing the version a person picked with how the resource stands now.
tilolang-history-compare = Compare with now
tilolang-history-compare-hide = Hide comparison
tilolang-history-before = Before
tilolang-history-after = After
tilolang-history-since-none = Nothing changed since then.
tilolang-history-since = { $count ->
    [one] 1 change since then
   *[other] { $count } changes since then
}

# What History can and cannot show of a record, in words rather than as nothing.
tilolang-history-unsupported = This kind keeps no history.
tilolang-history-unavailable = This version isn't here: { $reason }
# Why the version a person asked for is not in the record: the detail after the sentence above.
tilolang-history-missing = it is not in this record's history

tilolang-call-microphone = Microphone
tilolang-call-camera = Camera
tilolang-call-people = In this call

# The marks a panel sets what someone wrote in when it quotes it (`std.quote`): the reader's
# language's own, so punctuation follows the sentence around it.
quotation-open = “
quotation-close = ”

tilolang-leave-title = Leave without saving?
tilolang-leave-body = Some changes are unconfirmed. Leaving discards your local edits. Cancel to review them.
tilolang-leave-discard = Discard local edits
tilolang-leave-wait = Your input is still pending. Try again after it appears.
