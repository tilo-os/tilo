//! The package the host itself provides: the types that exist in every module. `Invocation` records
//! what happened to an action a block applied: the host creates and changes these resources, and code
//! only reads them. Every module sees the package as `host`.

use crate::meta::{
    ActionMeta, DefaultMeta, EnumMeta, FieldMeta, PackageMeta, ParamMeta, TypeMeta, VariantMeta,
};
use crate::types::{EffectClass, MergeKind};

pub const HOST_APP: &str = "tilo.host";
pub const INVOCATION_TYPE: &str = "host-invocation";
/// The name a module calls the host's invocation type by (`host.Invocation`).
pub const INVOCATION_NAME: &str = "Invocation";

/// Whether `ty` is the host's invocation type: by its id, as the store keeps a record of it, or
/// as another package names it (`tilo.host#Invocation`), as `resource(key, of: host.Invocation)`
/// addresses one.
#[must_use]
pub fn is_invocation_type(ty: &str) -> bool {
    ty == INVOCATION_TYPE
        || ty
            .split_once('#')
            .is_some_and(|(app, name)| app == HOST_APP && name == INVOCATION_NAME)
}
pub const NOTICE_TYPE: &str = "host-notice";
pub const NOTICE_TO: &str = "notice-to";
pub const NOTICE_TITLE: &str = "notice-title";
pub const NOTICE_BODY: &str = "notice-body";
pub const NOTICE_OPENS: &str = "notice-opens";
pub const NOTICE_SEEN: &str = "notice-seen";
pub const NOTICE_DEVICE: &str = "notice-device";
pub const NOTICE_ACTIONS: &str = "notice-actions";
pub const LINK_HOW_TYPE: &str = "host-link-how";
/// The action a person answers an asked invocation with.
pub const RESOLVE_ACTION: &str = "resolve";

/// What another app's listing of its records of a type is named by in place of a record's id:
/// what `query(T)` over that app's type reads, and what a scenario's `stage([...])` stands in.
pub const LISTING: &str = "*";
/// The action a person stops a running invocation with.
pub const CANCEL_ACTION: &str = "cancel";
/// The action a person runs an invocation again with, on the same arguments.
pub const RETRY_ACTION: &str = "retry";
/// The action a person takes back what an invocation changed with.
pub const UNDO_ACTION: &str = "undo";

/// The ids of the built-in enum `Result<T, E>`: its type, its variants and their payload fields. `try
/// act(args)` builds one from an invocation's outcome.
pub const RESULT_TYPE: &str = "result";
pub const RESULT_OK: &str = "ok";
pub const RESULT_ERR: &str = "err";
pub const RESULT_VALUE: &str = "value";
pub const RESULT_ERROR: &str = "error";

/// A type of the host whose values are made by the host and read by code, field by field: what the
/// platform says about a resource, an action or a lens. Such a value is not a resource and is never
/// stored; it is held as a tuple of its fields, in this order.
pub struct ValueType {
    pub name: &'static str,
    pub id: &'static str,
    pub doc: &'static str,
    pub fields: &'static [(&'static str, &'static str, &'static str)],
}

/// A closed set of the host's surface: a type whose values code names by case, so that a case the host
/// never answers is a compile error.
pub struct HostEnum {
    pub name: &'static str,
    pub id: &'static str,
    pub doc: &'static str,
    pub variants: &'static [(&'static str, &'static str, &'static str)],
}

pub const HOST_ENUMS: &[HostEnum] = &[
    HostEnum {
        name: "LinkHow",
        id: LINK_HOW_TYPE,
        doc: "How a resource is linked to another, as `linked(r)` answers: made from it, naming it in a field, or mentioning it in its rich text.",
        variants: &[
            (
                "created_from",
                "Made from it",
                "An action made it from the resource it links to.",
            ),
            (
                "field",
                "Named in a field",
                "A reference field of it points at the resource it links to.",
            ),
            (
                "mention",
                "Mentioned in its text",
                "Its rich text names the resource it links to.",
            ),
        ],
    },
    HostEnum {
        name: "JobState",
        id: JOB_STATE_TYPE,
        doc: "Where a job of the device's engine stands, as `host.Job.state` says: waiting its turn, running, or ended one of three ways.",
        variants: &[
            ("queued", "Waiting", "It waits for the device to run it."),
            ("running", "Running", "The device is doing it."),
            (
                "done",
                "Done",
                "It finished, and its answer is in its detail.",
            ),
            (
                "failed",
                "Failed",
                "It ended without finishing; its error says why.",
            ),
            (
                "cancelled",
                "Cancelled",
                "Someone stopped it before it finished.",
            ),
        ],
    },
];

/// The ids of the host's `JobState` enum and `Job` value type: what `engine.job(path)` reads and
/// what a job's `done:` and `progress:` actions are handed.
pub const JOB_STATE_TYPE: &str = "host-job-state";
pub const JOB_TYPE: &str = "host-job";
/// The id of the host's `SaveOutcome` value type: what `file.save`'s `then:` action is handed.
pub const SAVE_OUTCOME_TYPE: &str = "host-save-outcome";
/// The id of the host's `Chosen` value type: what `file.choose`'s and `file.choose_folder`'s
/// `then:` action is handed.
pub const CHOSEN_TYPE: &str = "host-chosen";

pub const VALUE_TYPES: &[ValueType] = &[
    ValueType {
        name: "Job",
        id: JOB_TYPE,
        doc: "A job, as the device that runs it records it: what `engine.job(path)` reads, and what the `done:` and `progress:` actions `engine.start` names are handed as it moves. Its work is the device's engine, or one of the app's own actions run in batches in the background.",
        fields: &[
            (
                "id",
                "Text",
                "The job's path, `devices/<device>/jobs/<job>`: what `engine.start` answered and `engine.job` and `engine.cancel` take.",
            ),
            ("op", "Text", "The op it runs, as the app asked for it."),
            ("state", "enum JobState", "Where it stands."),
            (
                "done",
                "Int",
                "How much of it is done, in the op's own steps; 0 when it does not say.",
            ),
            (
                "total",
                "Int",
                "How many steps the whole of it is; 0 when it does not say.",
            ),
            ("error", "Text", "Why it failed; empty unless it did."),
            (
                "detail",
                "Text",
                "What the op says of itself, as JSON: its answer once done (the file it made, the lines it read).",
            ),
        ],
    },
    ValueType {
        name: "SaveOutcome",
        id: SAVE_OUTCOME_TYPE,
        doc: "What a save came to, as `file.save`'s `then:` action is handed it: where it was written, or that the person closed the chooser, or why it was refused.",
        fields: &[
            (
                "at",
                "Text",
                "Where it was written, as the person reads it; empty when this host keeps the file without a path of its own (a page's download), or when nothing was written.",
            ),
            (
                "cancelled",
                "Bool",
                "Whether the person closed the chooser without saving.",
            ),
            (
                "refused",
                "Text",
                "Why the save was refused; empty unless it was.",
            ),
            (
                "file",
                "Text",
                "The place that reopens the file for saving again, once it is saved: what a page \
                 bound to it writes back to. Empty when this host keeps the file without such a \
                 place (a page's download), or when nothing was saved.",
            ),
        ],
    },
    ValueType {
        name: "Chosen",
        id: CHOSEN_TYPE,
        doc: "What asking for a file came to, as `file.choose`'s and `file.choose_folder`'s `then:` action is handed it: that a file was chosen, that the person closed the chooser, or why it was refused.",
        fields: &[
            (
                "cancelled",
                "Bool",
                "Whether the person closed the chooser without choosing.",
            ),
            (
                "refused",
                "Text",
                "Why the chooser was refused; empty unless it was.",
            ),
        ],
    },
    ValueType {
        name: "Action",
        id: "host-action",
        doc: "An action offered on a resource to the person looking, as the platform presents it.",
        fields: &[
            (
                "label",
                "Text",
                "What it does, as a button or a menu names it.",
            ),
            (
                "icon",
                "Option<Text>",
                "The name of its icon, when it declares one.",
            ),
            ("role", "Text", "`primary`, `destructive`, or empty."),
            (
                "primary",
                "Bool",
                "Whether it is the resource's primary action.",
            ),
            (
                "destructive",
                "Bool",
                "Whether it takes something away: it is undone, not confirmed.",
            ),
            (
                "on",
                "Option<Bool>",
                "Whether the state it toggles is on for the resource, when it says.",
            ),
            (
                "key",
                "Option<Text>",
                "The plain key that runs it while its window has the keyboard (and, on a row's \
                 action, while that row is selected), when it declares one. A control declares \
                 the key of its own press the same way.",
            ),
            (
                "params",
                "List<Param>",
                "What it takes besides the resource, each with its default.",
            ),
            (
                "run",
                "Action",
                "The action applied to the resource: what a control runs.",
            ),
            (
                "group",
                "Option<Text>",
                "The run of the resource's actions it stands in, as the app names it \
                 (`group: \"Reply\"`); empty for one in no run.",
            ),
            (
                "available",
                "Bool",
                "Whether it can run on the resource now: the requirements its target decides \
                 hold. A control for one that cannot is disabled, and says `reason`.",
            ),
            (
                "reason",
                "Text",
                "Why it cannot run now, as the `require` or `applies` that does not hold says \
                 it, in the person's language; empty while it can.",
            ),
            (
                "applies",
                "Bool",
                "Whether it can apply to the item where it is offered at all: the `applies` \
                 conditions its target and place decide hold. A menu leaves one that does not \
                 apply out; a palette lists it, disabled with `reason`.",
            ),
            (
                "open",
                "Option<Text>",
                "Where the person can allow the action themselves, when they turned it off: the \
                 Settings page a link beside the control opens, in `settings://` form. Empty \
                 when nobody here can name a page.",
            ),
        ],
    },
    ValueType {
        name: "Param",
        id: "host-param",
        doc: "A parameter of an action.",
        fields: &[
            ("name", "Text", "Its name."),
            ("type_name", "Text", "Its type, as source writes it."),
            (
                "default",
                "Option<Text>",
                "Its default as written, when it has one.",
            ),
        ],
    },
    ValueType {
        name: "Version",
        id: "host-version",
        doc: "A version of a resource, as history keeps it: who made it, when, by which action, in which run, and what it did.",
        fields: &[
            ("who", "Actor", "Who made it: a person, or an agent."),
            ("at", "Time", "When it was made."),
            (
                "what",
                "Text",
                "The action that made it, by its label, or by its name read as words when it declares none.",
            ),
            (
                "run",
                "Option<Run>",
                "The run that made it; `.none` for a change made outside a run.",
            ),
            (
                "kind",
                "Text",
                "What it did to the resource: `created`, `changed` or `removed`. A removed resource keeps its versions, so who removed it stays answerable.",
            ),
            (
                "fields",
                "List<Text>",
                "The fields it changed, by name; empty for one that made or removed the resource.",
            ),
            ("of", "Resource", "The resource it is a version of."),
            (
                "from",
                "Option<Resource>",
                "The resource it was made from, for the version that made it: the invocation that made it was made from that resource. `.none` for a change that made none.",
            ),
            (
                "mine",
                "Bool",
                "Whether the person looking made it, outside any run: one they may undo on its own.",
            ),
            (
                "actor",
                "Text",
                "Who made it, as a sentence names them: you for the person looking, everyone else by their name.",
            ),
            (
                "did",
                "Text",
                "What it did, in words a sentence goes on with after who did it \
                 (`moved this to`): the sentence of the fields it changed, derived from the \
                 change itself; what its action declares (`did:`); or, for one that made or \
                 removed the resource, `created this` or `removed this`. Empty when there is \
                 nothing to say but what its action is called (`what`).",
            ),
            (
                "icon",
                "Option<Text>",
                "The icon of the action that made it, when it declares one.",
            ),
            (
                "changes",
                "List<Change>",
                "Each field it changed, with what the field held before and after, read from the change itself; empty for one that made or removed the resource.",
            ),
            (
                "suggested",
                "Text",
                "Who proposed the action the change made, as a sentence names them, when the person making it accepted their suggestion; empty for a change made on its own.",
            ),
            (
                "count",
                "Int",
                "How many items the change was made over: `1` for an action applied to its \
                 target, and for one action applied to many items at once (`many`), as many \
                 as the items it changed.",
            ),
            (
                "owner",
                "Actor",
                "Whose what it made is, which a check of who may change it compares with \
                 `invoker`: whoever made it, except that a Shortcut's run writes for its person, \
                 and an app writes a record only its author reads for its person, so what either \
                 made is that person's. `who` still names the run or the app.",
            ),
            (
                "line",
                "Text",
                "What it did as one sentence after who did it, its values read as words \
                 (`rescheduled it`, `added Sam Rivera to guests`, `created Design review`): what \
                 its history entry says, and what a mark of it says with who made it.",
            ),
            (
                "named",
                "Text",
                "The name a checkpoint gave the version it stands at, when it is one; empty for \
                 a version with no name.",
            ),
        ],
    },
    ValueType {
        name: "Link",
        id: "host-link",
        doc: "A resource linked to another, as `linked(r)` answers: what links to it and how.",
        fields: &[
            (
                "of",
                "Resource",
                "The linked resource: one made from the resource the query named, one whose text mentions it, or one whose field refers to it.",
            ),
            (
                "how",
                "enum LinkHow",
                "How it is linked: `created_from`, `field` or `mention`.",
            ),
        ],
    },
    ValueType {
        name: "Step",
        id: "host-step",
        doc: "A step of a resource's history as people read it: consecutive versions by the same person, or by the same run, folded into one.",
        fields: &[
            ("who", "Actor", "Who made it: a person, or an agent."),
            ("at", "Time", "When its last version was made."),
            (
                "run",
                "Option<Run>",
                "The run that made it; `.none` for changes made outside a run.",
            ),
            ("versions", "List<Version>", "Its versions, oldest first."),
            (
                "mine",
                "Bool",
                "Whether the person looking made it, outside any run.",
            ),
            (
                "changes",
                "Int",
                "How many changes it folds: one for one command, however many items it \
                 changed at once, and more for a step of several.",
            ),
            (
                "opens",
                "Bool",
                "Whether it opens a visit: the newest step, or one whose hand, or the moment \
                 it was made at, is not the step above it's. A history draws the face of the \
                 step that opens a visit, and the steps below it that open none join it.",
            ),
            (
                "latest",
                "Bool",
                "Whether it is the newest step: the change whose result the page shows.",
            ),
            (
                "said",
                "Text",
                "The step in the words its changes read with, where every change it folds is \
                 the same action's and that action's words say how many (`wrote 7 messages`): \
                 the count stands in the sentence, so no count stands beside it. Empty where \
                 the step reads its newest change's words instead, and says how many changes it \
                 folds beside them.",
            ),
        ],
    },
    ValueType {
        name: "Review",
        id: "host-review",
        doc: "What restoring a version would change, read before the person confirms it: the version, the heads it pinned, and the resources that differ.",
        fields: &[
            ("of", "Resource", "The resource the restore would change."),
            (
                "version",
                "Text",
                "The version it goes back to, as history names it.",
            ),
            (
                "heads",
                "List<Text>",
                "The heads of the documents it read, pinned: the restore is refused once any of them moved, and reviewed again.",
            ),
            (
                "paths",
                "List<Text>",
                "The resources that differ from that version, by id: what the restore would change.",
            ),
        ],
    },
    ValueType {
        name: "Change",
        id: "host-change",
        doc: "A field a version changed: which, what it held before and after, each shown as the field's type shows it, and the words history says it with.",
        fields: &[
            ("field", "Text", "The field, by its name in the source."),
            ("label", "Text", "The field, in words: `Due` for `due`."),
            (
                "before",
                "View",
                "What the field held before the change, shown as its type shows it: a day as a day, a person as a person.",
            ),
            (
                "after",
                "View",
                "What the field holds after the change, shown as its type shows it.",
            ),
            (
                "said",
                "Text",
                "The change in words a sentence goes on with (`moved this to`, `assigned this \
                 to`), decided by the field's type and by what it held before and after, from \
                 the words the platform keeps; empty when the field reads as nothing of its \
                 own. Who made it stands in the version, not in each change; a change after \
                 the first of its version opens with `and`.",
            ),
            (
                "shows",
                "Text",
                "Which of the two values the words speak of: `after` (`assigned this to`), \
                 `before` (`moved this out of`), or empty when they speak of neither \
                 (`unassigned this`).",
            ),
        ],
    },
    ValueType {
        name: "Run",
        id: "host-run",
        doc: "One run: what an agent or a script did for the person who started it, kept and undone as one unit.",
        fields: &[
            (
                "id",
                "Text",
                "The run's group, which every change it made is stamped with.",
            ),
            (
                "of",
                "Text",
                "The id of the work it is a run of, which its group opens with.",
            ),
            (
                "title",
                "Text",
                "What the run was asked, as it was titled when it ran.",
            ),
        ],
    },
    ValueType {
        name: "EntryPart",
        id: "host-entry-part",
        doc: "One thing the text of an entry will make of the action it runs, as `entry_parts` \
              read it: a day, a time, a person or a record, taken out of the title.",
        fields: &[
            (
                "label",
                "Text",
                "What it says: `Fri 30 Oct`, `10:00`, `@Bo`, `#Move flat`.",
            ),
            (
                "icon",
                "Option<Text>",
                "Its icon, a kebab-case name of the platform's icon set.",
            ),
            (
                "without",
                "Text",
                "What is typed once it is removed: the text without its words.",
            ),
        ],
    },
    ValueType {
        name: "Delivery",
        id: "host-delivery",
        doc: "How an outside effect a resource's action queued stands: a mail being sent.",
        fields: &[
            (
                "state",
                "Text",
                "`waiting` (to go online), `sending`, `sent`, `rejected` or `unknown` (the device \
                 stopped while handing it over, so it is not tried again).",
            ),
            (
                "reason",
                "Text",
                "Why it waits or was rejected, as the service said; empty otherwise.",
            ),
        ],
    },
    ValueType {
        name: "Reach",
        id: "host-reach",
        doc: "How far this device's own changes of a resource have gone, as `reach(r)` answers: \
              what a message shows while nobody else has it yet.",
        fields: &[(
            "state",
            "Text",
            "`pending` (no other device that keeps the workspace has taken it in yet; it waits on \
             this device while they are all offline), `reached`, or `refused` (the workspace \
             refused it for good).",
        )],
    },
    ValueType {
        name: "Lens",
        id: "host-lens",
        doc: "Someone's lens on a resource: a person or an agent whose window shows it now.",
        fields: &[
            ("who", "Actor", "Whose lens it is."),
            (
                "composing",
                "Bool",
                "Whether they are typing a message in it now: a draft under way, never what \
                 it says (what a conversation shows as typing).",
            ),
            (
                "mine",
                "Bool",
                "Whether it is the lens of the person looking.",
            ),
        ],
    },
    ValueType {
        name: "Spot",
        id: "host-spot",
        doc: "Where a member is at work in a document a view draws: the point they are at and the \
              rectangle they selected around it, in the document's own units. What `spots(r)` \
              reads: a view declares its own with `presence`, and the surface showing the document \
              places everyone's.",
        fields: &[
            ("who", "Actor", "Whose place it is."),
            (
                "x",
                "Float",
                "Across the document, in its own units: where they point.",
            ),
            ("y", "Float", "Down the document, in its own units."),
            (
                "sx",
                "Float",
                "Across the document: where what they selected begins.",
            ),
            (
                "sy",
                "Float",
                "Down the document: where what they selected begins.",
            ),
            (
                "wide",
                "Float",
                "How wide what they selected is, in the same units; zero with `tall` for none.",
            ),
            (
                "tall",
                "Float",
                "How tall what they selected is, in the same units.",
            ),
        ],
    },
    ValueType {
        name: "Meta",
        id: "host-meta",
        doc: "What the platform shows of a resource or of its type.",
        fields: &[
            (
                "title",
                "Text",
                "Its title: the first line of its first text field; else its app's title for a root, or its type's name.",
            ),
            (
                "type_name",
                "Text",
                "Its type's name, in words: `New note` for `NewNote`.",
            ),
            ("noun", "Text", "What one is called in a sentence: `note`."),
            (
                "plural",
                "Text",
                "What several are called in a sentence: `notes`.",
            ),
            ("icon", "Option<Text>", "The name of its app's icon."),
            (
                "opens",
                "Bool",
                "Whether it opens in a window of its own: its type has a default view.",
            ),
            (
                "row",
                "Bool",
                "Whether its type declares a row view, the one a list of its type draws each item through.",
            ),
        ],
    },
    ValueType {
        name: "Filter",
        id: "host-filter",
        doc: "A filter a type declares, as code names it and as a list's places and search's chips show it: one per case of an enum's.",
        fields: &[
            ("key", "Text", "What a query names it by: `done`, `status`."),
            ("label", "Text", "What its control shows."),
            (
                "icon",
                "Option<Text>",
                "The name of its icon, when its case declares one.",
            ),
            (
                "query",
                "Text",
                "What choosing it asks, as people type it in search: `is:done`, `status:open`, `project:<id>`; empty for a filter whose value is still to be picked.",
            ),
            (
                "toggle",
                "Bool",
                "Whether it is on or off: a place of a list, a chip of search.",
            ),
        ],
    },
    ValueType {
        name: "Sort",
        id: "host-sort",
        doc: "The order by one field of a type, as code names it and as a window's sort menu shows it: `Note.title` where the window's sorts are declared.",
        fields: &[
            (
                "label",
                "Text",
                "What its menu entry says: the field's label.",
            ),
            (
                "query",
                "Text",
                "The order it asks, as people type it in search: `sort:title`, `sort:-received`.",
            ),
        ],
    },
    ValueType {
        name: "Match",
        id: "host-match",
        doc: "A match of `grep` in the text of a resource: where it is, what it says, and the facts the system knows of it.",
        fields: &[
            (
                "doc",
                "Resource",
                "The resource whose text holds it: a note, a todo, a message's part.",
            ),
            (
                "anchor",
                "Text",
                "Where in it: the paragraph (`¶4`, `¶2.1` for a list's first item), or the field (`title`).",
            ),
            ("text", "Text", "What matched."),
            ("line", "Text", "The whole paragraph or field it is in."),
            (
                "groups",
                "List<Text>",
                "The regular expression's groups: the whole match first, then each group, empty where one took no part.",
            ),
            (
                "kind",
                "Text",
                "The kind of block it is in: `paragraph`, `heading`, `quote`, `list`, `code`, or `field` for a text field of one line.",
            ),
            (
                "written_by",
                "Option<Actor>",
                "Who wrote that run of text, when the system knows: an authored run, or a resource only one person changed.",
            ),
            (
                "changed",
                "Option<Time>",
                "When the resource last changed, from the log.",
            ),
        ],
    },
    ValueType {
        name: "Code",
        id: "host-code",
        doc: "The one-time code a vault item's seed makes now, as `vault.code` reads it: its digits, how long it lasts, and how its service makes it.",
        fields: &[
            ("code", "Text", "Its digits."),
            ("until", "Time", "The instant the code stops being good."),
            ("period", "Int", "How many seconds one code stands."),
            ("digits", "Int", "How many digits it has."),
            (
                "algorithm",
                "Text",
                "The hash it is made with: `SHA1`, `SHA256` or `SHA512`.",
            ),
        ],
    },
    ValueType {
        name: "ImageInfo",
        id: "host-image-info",
        doc: "What an image's own container says, as `File.image_info()` reads it: its upright size, when it was taken, which way it is turned, and where it was taken.",
        fields: &[
            (
                "width",
                "Int",
                "Its upright width: the stored width, swapped with the height when the orientation turns the picture on its side.",
            ),
            ("height", "Int", "Its upright height."),
            (
                "captured_at",
                "Option<Text>",
                "When the camera says it took the picture, as EXIF stores it (`2026:07:12 18:16:00`).",
            ),
            (
                "orientation",
                "Option<Int>",
                "Its EXIF orientation, 1 to 8, when the container states a valid one.",
            ),
            (
                "latitude",
                "Option<Float>",
                "Where the camera says it took it, in WGS-84 degrees.",
            ),
            ("longitude", "Option<Float>", "The longitude of that place."),
        ],
    },
    ValueType {
        name: "FileEntry",
        id: "host-file-entry",
        doc: "One entry of a folder on this device, as `File.list` and `File.stat` answer it.",
        fields: &[
            ("name", "Text", "What it is called, as its folder shows it."),
            ("path", "Text", "The path that reaches it."),
            ("folder", "Bool", "Whether it is a folder."),
            ("size", "Int", "Its size in bytes; 0 for a folder."),
            (
                "modified",
                "Time",
                "When its content last changed; the epoch when the disk does not say.",
            ),
            ("hidden", "Bool", "Whether its name starts with a dot."),
        ],
    },
    ValueType {
        name: "DocumentApp",
        id: "host-document-app",
        doc: "An app that opens a file on this device, as `tool.document_apps` answers the list: the one it opens with today first.",
        fields: &[
            ("id", "Text", "The app's id, which `tool.open_with` names."),
            (
                "name",
                "Text",
                "What the app is called, in the person's language.",
            ),
            (
                "is_default",
                "Bool",
                "Whether this is the app the file opens with today.",
            ),
            (
                "icon",
                "Text",
                "The app's glyph, as its rows wear it; empty when it has none.",
            ),
        ],
    },
    ValueType {
        name: "TrashEntry",
        id: "host-trash-entry",
        doc: "One entry of this device's trash, as `File.trash_entries` answers it.",
        fields: &[
            ("name", "Text", "What it is called in the trash."),
            ("path", "Text", "The path the trashed file has now."),
            ("original", "Text", "Where it stood when it was trashed."),
            (
                "deleted",
                "Time",
                "When it was trashed; the epoch when the trash does not say.",
            ),
        ],
    },
    ValueType {
        name: "CallMember",
        id: "host-call-member",
        doc: "Someone in the system's call held on a resource: who is in a voice channel, a person of the workspace or someone a bridge carries in from another service.",
        fields: &[
            (
                "who",
                "Actor",
                "Who it is: for someone a bridge carries in, the person the bridge speaks for.",
            ),
            (
                "mine",
                "Bool",
                "Whether it is the person looking, from this device.",
            ),
            ("speaking", "Bool", "Whether they are heard talking now."),
            ("muted", "Bool", "Whether their microphone is off."),
            (
                "deafened",
                "Bool",
                "Whether they hear nothing of the call, which mutes them too.",
            ),
            ("camera", "Bool", "Whether their camera shows in the call."),
            (
                "screen",
                "Bool",
                "Whether they share their screen in the call.",
            ),
            (
                "volume",
                "Int",
                "How loud this device plays them, in percent of as they arrive: 100 unless the person set them otherwise here.",
            ),
            (
                "service",
                "Text",
                "The service a bridge carries them in from (`discord`); empty for someone in the call here.",
            ),
            (
                "name",
                "Text",
                "What that service calls them; empty for someone in the call here, whose name is their own.",
            ),
            (
                "avatar",
                "Text",
                "The address of their picture on that service; empty when it has none, or for someone in the call here.",
            ),
            (
                "handed",
                "Bool",
                "Whether it is the person looking, whose call another of their devices handed to this one and who took it here: the call view joins it the way its app joins a call.",
            ),
        ],
    },
    ValueType {
        name: "CallInput",
        id: "host-call-input",
        doc: "A microphone or camera this device's call can send from, as `call_inputs(r)` answers them.",
        fields: &[
            ("id", "Text", "Its id, as `select_call_input` names it."),
            (
                "label",
                "Text",
                "What it is called where the person chooses between them.",
            ),
            ("current", "Bool", "Whether the call sends from it now."),
            (
                "camera",
                "Bool",
                "Whether it is a camera; it is a microphone otherwise.",
            ),
        ],
    },
    ValueType {
        name: "Invoked",
        id: "host-invoked",
        doc: "An invocation on the system's dispatch as its record reads now: an agent's turn, one step of it, a question it waits on a person's answer to, or a line a person ran. Read by its id with `invoked(id)`; the view runs again as it moves.",
        fields: &[
            (
                "record",
                "Invocation",
                "Its record, which `host.cancel`, `host.retry` and `host.resolve` act on.",
            ),
            (
                "state",
                "Text",
                "running, waiting (a person is asked), ended, failed, cancelled or undone; empty until its record is read.",
            ),
            (
                "action",
                "Text",
                "What it calls, `<app>#<action>`, while the dispatch remembers it.",
            ),
            (
                "title",
                "Text",
                "What it was called when it was started; empty when it was named nothing.",
            ),
            (
                "summary",
                "Text",
                "What its newest change did, by the action's label.",
            ),
            (
                "failure",
                "Text",
                "Why it failed, typed (`confirmation_required`); empty when it did not.",
            ),
            (
                "calls",
                "List<Text>",
                "The ids of the invocations it made, oldest first: its steps.",
            ),
            (
                "provider",
                "Text",
                "The model provider its model call went to; empty for a step that called no model.",
            ),
            (
                "model",
                "Text",
                "The model its model call asked; empty for a step that called no model.",
            ),
            (
                "cost",
                "Float",
                "What its model call cost, in US dollars; 0 when it called none.",
            ),
            (
                "made",
                "List<Resource>",
                "What it made or revealed, as its answer named it when it ended well: the task a step added, which `session.open` opens in its app.",
            ),
            (
                "duration_ms",
                "Int",
                "How long it ran, in milliseconds; 0 while running or unknown.",
            ),
            (
                "output",
                "Text",
                "A readable summary of what the invocation answered; empty when none.",
            ),
            (
                "changes",
                "Int",
                "How many changes it made to the workspace's records.",
            ),
            (
                "undone",
                "Int",
                "How many of its changes were taken back since.",
            ),
            (
                "undoable",
                "Bool",
                "Whether its changes can still be taken back cleanly.",
            ),
            (
                "tokens",
                "Int",
                "Total tokens used by its model calls; 0 when none were counted.",
            ),
            (
                "input_tokens",
                "Int",
                "Input/prompt tokens counted by the model provider; 0 when unknown.",
            ),
            (
                "output_tokens",
                "Int",
                "Output/answer tokens counted by the model provider; 0 when unknown.",
            ),
            (
                "started_ms",
                "Int",
                "When the invocation started, in milliseconds since the Unix epoch; 0 when unknown.",
            ),
        ],
    },
    ValueType {
        name: "LineRun",
        id: "host-line-run",
        doc: "A tilolang line the person ran from this window as their own step (`run_line`), and what it answered.",
        fields: &[
            ("line", "Text", "The line, as they typed it."),
            ("running", "Bool", "Whether it runs still."),
            (
                "said",
                "Text",
                "What it answered, in the person's words; empty while it runs.",
            ),
            (
                "failed",
                "Bool",
                "Whether it failed: what it answered says why.",
            ),
        ],
    },
    ValueType {
        name: PRESS_TYPE,
        id: "host-press",
        doc: "A press as the person made it: what was pressed (a drawing's shape index) and the modifier keys held with it. An action whose parameter takes it gets it from a press event, so Shift can add to a selection and the command key toggle one.",
        fields: &[
            (
                "index",
                "Int",
                "What was pressed: the index of the shape, or the row.",
            ),
            (
                "shift",
                "Bool",
                "Whether Shift was held: extend the selection.",
            ),
            (
                "command",
                "Bool",
                "Whether the command key was held (Ctrl, or ⌘ on a Mac): toggle one in the selection.",
            ),
            ("alt", "Bool", "Whether Alt (Option on a Mac) was held."),
        ],
    },
];

/// The value type a press carries with its modifier keys.
pub const PRESS_TYPE: &str = "Press";

/// The type that stands for any resource, of whatever app: what `find` and `grep` answer when they read
/// across apps. `.of(T)` keeps those of one type.
pub const RESOURCE_TYPE_NAME: &str = "Resource";

/// The declared id of the host's `Resource` ([`RESOURCE_TYPE_NAME`]).
pub const RESOURCE_TYPE_ID: &str = "host-resource";

#[must_use]
pub fn value_type(name: &str) -> Option<&'static ValueType> {
    VALUE_TYPES.iter().find(|t| t.name == name)
}

/// Whether the record type `key` is a value type of the host: held as a tuple, never a resource, so it
/// has no id.
#[must_use]
pub fn is_value(key: &crate::types::TypeKey) -> bool {
    key.app == HOST_APP && value_type(&key.name).is_some()
}

#[must_use]
pub fn value_field(ty: &str, field: &str) -> Option<usize> {
    value_type(ty)?
        .fields
        .iter()
        .position(|(name, ..)| *name == field)
}

/// The value types that name an action, `Version` (the one that made it) and `Action` (the one offered),
/// which `v.is(edit)` asks about by the action itself rather than its label.
pub const NAMES_AN_ACTION: &[&str] = &["Version", "Action"];

/// Where the tuple of the value type `ty` holds the id of the action it names: after its fields, which
/// code reads by name, so the id is compared only through `.is(action)`.
#[must_use]
pub fn action_id_at(ty: &str) -> Option<usize> {
    NAMES_AN_ACTION
        .contains(&ty)
        .then(|| value_type(ty).map(|t| t.fields.len()))
        .flatten()
}

fn field(name: &str, ty: &str, doc: &str) -> FieldMeta {
    FieldMeta {
        id: format!("inv-{name}"),
        name: name.to_string(),
        ty: ty.to_string(),
        merge: MergeKind::Register,
        secret: false,
        readonly: false,
        label: None,
        changed: None,
        doc: doc.to_string(),
        default: None,
    }
}

fn notice_field(id: &str, name: &str, ty: &str, merge: MergeKind, doc: &str) -> FieldMeta {
    FieldMeta {
        id: id.to_string(),
        name: name.to_string(),
        ty: ty.to_string(),
        merge,
        secret: false,
        readonly: false,
        label: None,
        changed: None,
        doc: doc.to_string(),
        default: None,
    }
}

/// An action of an invocation record. The host declares it and runs no code of it: a call is the
/// record's own verb, sent to the app its workspace publishes, which answers it there
/// (`tilolang_runtime::published`).
fn record_action(id: &str, label: &str, doc: &str, rest: Vec<ParamMeta>) -> ActionMeta {
    let mut params = vec![ParamMeta {
        name: "i".to_string(),
        ty: "Invocation".to_string(),
        default: None,
        place: false,
        entry: false,
        secret: false,
        label: None,
    }];
    params.extend(rest);
    ActionMeta {
        id: id.to_string(),
        name: id.to_string(),
        doc: doc.to_string(),
        verb: String::new(),
        params,
        result: Some("Text".to_string()),
        class: EffectClass::Outside,
        leaves: false,
        reaches: Vec::new(),
        label: label.to_string(),
        icon: None,
        role: None,
        scenario: false,
        did: None,
        did_many: None,
        did_by: None,
        keywords: Vec::new(),
        present: None,
        toggles: None,
        settles: None,
        field: None,
        key: None,
        group: None,
        export: None,
        uses: Vec::new(),
        guard: false,
        applies: false,
        invokes: false,
        calls_by_address: false,
        outside: Vec::new(),
        notice: false,
        waits: false,
        search: None,
        opens: Vec::new(),
        shows: Vec::new(),
        takes: Vec::new(),
    }
}

/// The action a person answers an asked invocation with, on its record: `approve`, `always`
/// (approve, and stop asking) or `decline`.
fn resolve_action() -> ActionMeta {
    let param = |name: &str, ty: &str, default: Option<DefaultMeta>| ParamMeta {
        name: name.to_string(),
        ty: ty.to_string(),
        default,
        place: false,
        entry: false,
        secret: false,
        label: None,
    };
    record_action(
        RESOLVE_ACTION,
        "Resolve",
        "Answer an invocation that waits on you: approve it, approve it and stop asking, or \
         decline it. A press with Shift held approves it once, whichever allow it names.",
        vec![
            param("resolution", "Text", None),
            param("choice", "Option<Int>", Some(DefaultMeta::none())),
            // What else an approve answers with: the choices picked together, what was typed
            // (handed to the asker and kept nowhere) and the files chosen.
            param("chosen", "Option<List<Int>>", Some(DefaultMeta::none())),
            param("typed", "Option<List<Text>>", Some(DefaultMeta::none())),
            param("files", "Option<List<Text>>", Some(DefaultMeta::none())),
            // What the person changed in the call before approving it: a list of
            // `{path, text}`, each a field of the form its ask offers.
            param("edits", "Option<json.Value>", Some(DefaultMeta::none())),
        ],
    )
}

/// The action a person stops an invocation that runs with: the dispatch's cancel of it.
fn cancel_action() -> ActionMeta {
    record_action(
        CANCEL_ACTION,
        "Stop",
        "Stop an invocation that runs: what it did so far stays, and it ends as cancelled.",
        Vec::new(),
    )
}

/// The action a person runs an invocation again with: the same call, on the same arguments, as a
/// new invocation the dispatch answers with.
fn retry_action() -> ActionMeta {
    record_action(
        RETRY_ACTION,
        "Retry",
        "Run an invocation again, on the same arguments, as a new invocation.",
        Vec::new(),
    )
}

/// The action a person takes back what an invocation changed with.
fn undo_action() -> ActionMeta {
    record_action(
        UNDO_ACTION,
        "Undo",
        "Take back what this invocation changed in the workspace's records.",
        Vec::new(),
    )
}

pub fn host_meta() -> PackageMeta {
    PackageMeta {
        app: HOST_APP.to_string(),
        title: "Host".to_string(),
        types: std::iter::once(TypeMeta {
            id: INVOCATION_TYPE.to_string(),
            name: INVOCATION_NAME.to_string(),
            doc: "An action a block applied, or one that waits for a person's answer, and what became of it.".to_string(),
            fields: vec![
                field("action", "Text", "The id of the action."),
                field("name", "Text", "Its name."),
                field("app", "Text", "The app that declares it."),
                field("args", "Text", "The arguments, as JSON."),
                field("author", "Actor", "Who wrote the block."),
                field(
                    "state",
                    "Text",
                    "done, asked, declined, failed or denied.",
                ),
                field("result", "Text", "The result, or why it failed."),
                field(
                    "run",
                    "Text",
                    "The call the run waits on, for one that waits.",
                ),
                field(
                    "target",
                    "Option<Resource>",
                    "The resource the action is about, for a call that asks a person: the resource it waits on.",
                ),
            ],
            ..TypeMeta::default()
        })
        .chain(std::iter::once(TypeMeta {
            id: RESOURCE_TYPE_ID.to_owned(),
            name: RESOURCE_TYPE_NAME.to_owned(),
            doc: "Any resource of the workspace, of whichever app: what `find` and `grep` answer across apps. `.of(T)` keeps those of one type.".to_owned(),
            fields: Vec::new(),
            ..TypeMeta::default()
        }))
        .chain(std::iter::once(TypeMeta {
            id: NOTICE_TYPE.to_string(),
            name: "Notice".to_string(),
            doc: "Something a person is told: the record `notify` writes in the change that tells them, addressed to them alone, and kept until they have seen it. Every device of theirs shows it through its notifications; one of them dismissing or opening it marks it seen for all.".to_string(),
            fields: vec![
                notice_field(NOTICE_TO, "to", "Actor", MergeKind::Register, "The person told."),
                notice_field(NOTICE_TITLE, "title", "Text", MergeKind::Text, "What the notification shows: a line."),
                notice_field(NOTICE_BODY, "body", "Text", MergeKind::Text, "What it shows below that line, empty for nothing."),
                notice_field(NOTICE_OPENS, "opens", "Resource", MergeKind::Register, "The resource choosing the notification opens."),
                notice_field(NOTICE_SEEN, "seen", "Bool", MergeKind::Register, "Whether the person has opened or dismissed it."),
                notice_field(NOTICE_DEVICE, "device", "Text", MergeKind::Text, "The device it is for: one device's id, or empty for every device of the person's. A device that is not the one named shows nothing of it."),
                notice_field(NOTICE_ACTIONS, "actions", "List<Text>", MergeKind::Register, "The actions it offers, by name: each one of the app's actions, run on what it opens when the person chooses it."),
            ],
            ..TypeMeta::default()
        }))
        .chain(VALUE_TYPES.iter().map(|value| {
            TypeMeta {
                id: value.id.to_string(),
                name: value.name.to_string(),
                doc: value.doc.to_string(),
                fields: value
                    .fields
                    .iter()
                    .map(|(name, ty, doc)| FieldMeta {
                        id: format!("{}-{name}", value.id),
                        name: (*name).to_string(),
                        ty: (*ty).to_string(),
                        merge: MergeKind::Register,
                        secret: false,
                        readonly: false,
                        label: None,
                        changed: None,
                        doc: (*doc).to_string(),
                        default: None,
                    })
                    .collect(),
                ..TypeMeta::default()
            }
        }))
        .collect(),
        actions: vec![resolve_action(), cancel_action(), retry_action(), undo_action()],
        enums: HOST_ENUMS
            .iter()
            .map(|e| EnumMeta {
                id: e.id.to_string(),
                name: e.name.to_string(),
                doc: e.doc.to_string(),
                tag: None,
                variants: e
                    .variants
                    .iter()
                    .map(|(name, label, doc)| VariantMeta {
                        id: (*name).to_string(),
                        name: (*name).to_string(),
                        doc: (*doc).to_string(),
                        label: (*label).to_string(),
                        icon: None,
                        tone: None,
                        fields: Vec::new(),
                    })
                    .collect(),
            })
            .collect(),
        ..PackageMeta::default()
    }
}
