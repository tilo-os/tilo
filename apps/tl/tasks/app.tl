app so.tilo.tasks "Tasks" (
    icon: .list_checks,
    category: .office,
    tagline: "Issues of the workspace, on a list and a board",
    keywords: ["tasks", "issues", "issue tracker", "kanban", "board", "to-do", "todo", "tickets", "projects", "agent tasks"],
    splash_budget: 250,
)

use so.tilo.contacts as contacts
use so.tilo.lang.discussion as discussion
use so.tilo.notes as notes
use tilo.workspace as workspace

/// How much a task matters, most urgent last.
enum Priority {
    /// No priority
    none
    /// Low
    low
    /// Medium
    medium (icon: .flag, tone: .info)
    /// High
    high (icon: .flag, tone: .warning)
    /// Urgent
    urgent (icon: .triangle_alert, tone: .danger)
}

/// Where a task stands in its work: a board's columns, fixed so that every task of the workspace
/// reads in the same place in the same column. Backlog is written down and not planned yet; todo
/// is the next thing to pick up; in progress is being worked on; in review is done by whoever
/// worked on it and waits for a person to look; done is checked by its person; cancelled is not
/// to be done.
enum Status {
    /// Backlog
    backlog
    /// To do
    todo (icon: .circle)
    /// In progress
    in_progress (icon: .circle_dot, tone: .info)
    /// In review
    in_review (icon: .eye, tone: .info)
    /// Done
    done (icon: .circle_check, tone: .success)
    /// Cancelled
    cancelled (icon: .ban)
}

/// Whether a task is finished, one way or the other.
fn closed(s: Status) -> Bool {
    s == .done or s == .cancelled
}

/// Which kind of project this is: a finite goal whose work ends with it, or an ongoing
/// responsibility that has no end, only what is done next.
enum Kind {
    /// Project
    project
    /// Area
    area
}

/// Whose budget a task's work spends: its person's, or the agent working on it.
enum BudgetBy {
    /// Its person
    person
    /// Its agent
    agent
}

/// What a wait waits for: the kinds a session of an agent tells apart. A moment ends at its
/// time; a reply in a mail thread or a conversation; a change in a resource of the workspace; an
/// answer of the person the work is for; answers of several people; and its pieces, the tasks
/// under it, which let it go on when none of them is still to be worked on.
enum WaitKind {
    /// A moment
    time
    /// A reply
    reply
    /// A change
    change
    /// An answer
    answer
    /// Answers
    people
    /// Its pieces
    pieces
}

/// Someone involved in a project, with the role they have there: who a task can be given to
/// without typing them in again. Being named here gives nobody access.
type Person {
    name: Text
    role: Text
}

/// A project or an area: the outcome tasks work towards, and who is involved in it.
type Project {
    name: Text
    kind: Kind = .project
    /// What it is for, and anything worth remembering about it.
    notes: RichText
    people: Collection<Person>
}

/// What a task waits for, in a few words.
type Wait {
    kind: WaitKind = .reply
    /// What it waits for: a reply, a moment, a resource, the pieces.
    what: Text
    /// The latest moment the wait ends, whether or not what it waits for came.
    until: Option<Time> = .none
    /// The automation that ends the wait early when it runs, by its id.
    event: Text = ""
}

/// Why a task's work stopped: it could not go on, its budget in money or in working time is
/// spent, its agent sessions were interrupted and did not come back, or a person stopped it.
enum StoppedWhy {
    /// Failed
    failed
    /// Out of money
    budget
    /// Out of time
    time
    /// Interrupted
    lost_worker
    /// Stopped by a person
    person
}

/// That a task's work stopped, and why.
type Stopped {
    why: StoppedWhy = .failed
    /// The plain line its person reads.
    words: Text = ""
    at: Time
}

/// What a task's work waited for, and what made it go on.
type Resumed {
    cause: Text
    at: Time
}

/// Material explicitly shared into a task. A snapshot is evidence, not permission to
/// access the live source. Keep the source, revision and selection together across retries.
/// Optional text values, unlike the title of a task, have no direct text editing action.
type Handoff {
    requester: Actor
    /// The person to bring the first draft back to when their assistant started it.
    prepared_for: Option<Actor> = .none
    /// A caller-generated retry key belongs to a single requester and workspace.
    submission: Option<Text> = .none
    /// The originating task is stable if someone reorganizes their outline.
    review_of: Option<Text> = .none
    /// Original intent and recipient stay pinned even if the task is later renamed or reassigned.
    goal: Option<Text> = .none
    recipient: Option<Actor> = .none
    source: Option<Text>
    revision: Option<Text>
    anchor: Option<Text>
    snapshot: Option<Text>
    /// Drafts cannot call tools or edit the original. An independent second
    /// opinion also excludes the person's background context and other results.
    independent: Option<Bool>
    /// Initial limit on a first pass. Raising the task's budget doesn't change a retry.
    seconds: Option<Int> = .none
}

/// A limit tightened between assignment and acceptance. No attempt began.
type AssignmentRefusal {
    refused: Text
}

/// What the worker needs at claim time. In particular, use the current budget,
/// not the earlier one that happened to be in the assignment notification.
type AssignmentInput {
    title: Text
    notes: Text
    work: Work
    handoff: Option<Handoff>
    clarifications: List<Clarification>
    personal: Bool
    previous: Option<Clarification>
}

/// Only answered questions from this worker's own assignment travel into a later run.
type Clarification {
    question: Text
    answer: Text
}

/// A client can reopen a particular task without resending its material, taking work
/// or relying on which conversation is currently active. The selection stays in Tasks.
type AssignmentStatus {
    task: Text
    source: Text
    revision: Text
    anchor: Text
    state: Text
    generation: Option<Text>
    run: Option<Text>
    worker: Option<Actor>
    /// A client may only offer to continue a tool-free handoff while this still holds.
    independent: Bool
    question: Option<Text>
    finding: Option<Text>
    stopped: Option<Text>
    worked_ms: Int
    limit_ms: Option<Int>
    needs_time: Bool
}

/// One worker's receipt. A wake gets a different generation, and a retry of a lost
/// worker gets a new run. The receipt remains attributable after reassignment.
type Attempt {
    generation: Option<Text>
    run: Option<Text>
    worker: Actor
    accepted: Time
    /// Freeze the old values, never a reference to the task's changing handoff.
    /// The source and anchor are invariant across all revisions.
    archived_revision: Option<Text> = .none
    archived_goal: Option<Text> = .none
    archived_snapshot: Option<Text> = .none
    finished: Option<Time> = .none
    finding: Option<Text> = .none
    question: Option<Text> = .none
    answer: Option<Text> = .none
    answered_by: Option<Actor> = .none
    stopped: Option<StoppedWhy> = .none
    spent_micros: Option<Int> = .none
    worked_ms: Option<Int> = .none
    /// Absent if the model provider did not report usage.
    reported_tokens: Option<Int> = .none
}

/// What a task keeps while an agent works it over many sessions: where its working material is,
/// what it waits for, what it may cost, and how long it worked.
type Work {
    /// The folder of the workspace where its material is kept, by its address.
    folder: Text = ""
    /// The note its sessions write, by its address.
    note: Text = ""
    /// What it waits for: none while it waits for nothing.
    waits: List<Wait>
    /// The latest moment its latest wait ends.
    until: Option<Time> = .none
    /// When the wait began.
    since: Option<Time> = .none
    /// What it may spend, in a millionth of the workspace's money; none for no limit.
    budget_micros: Option<Int> = .none
    /// What it may work, in milliseconds; none for no limit.
    budget_ms: Option<Int> = .none
    /// Whose budget the limits charge.
    budget_by: BudgetBy = .person
    /// What its sessions spent, in a millionth of the workspace's money.
    spent_micros: Int = 0
    /// How long its sessions worked, in milliseconds.
    worked_ms: Int = 0
    /// How many sessions worked it.
    sessions: Int = 0
    /// When the session now working it began.
    session_since: Option<Time> = .none
    /// How many sessions ended without finishing.
    lost: Int = 0
    /// Why its work stopped, with the words it did.
    stopped: Option<Stopped> = .none
    /// What made it go on after a wait.
    resumed: Option<Resumed> = .none
    /// How many of its pieces may be in work at once.
    pieces_at_once: Option<Int> = .none
}

/// Where it was first written, when it was moved here from another tracker or service: the
/// person there, the service, where it reads there and its reference, so a task or a thread
/// imported from elsewhere says where it came from.
type Origin {
    /// Who wrote it there, as they were named.
    author: Text
    /// The name they were known by there, when it differs.
    handle: Option<Text> = .none
    /// The service it came from.
    source: Text
    /// Where it reads there.
    url: Option<Text> = .none
    /// Its reference there, such as its number.
    reference: Option<Text> = .none
    /// When it was first written there.
    created: Option<Time> = .none
    /// When it last changed there.
    updated: Option<Time> = .none
}

/// Something to do: what, by when, by whom, in which project and where in its work.
type Task {
    /// Its number in the workspace (`#12`), given once when it is made.
    number: Int
    title: Text
    notes: RichText
    status: Status = .backlog
    /// Whether it is finished, which its status says: a row's box edits a flag, so the flag the
    /// status means is kept beside it and every action that writes the status writes it too.
    /// Nothing reads it for what is done with: the places and the boards read the status.
    done: Bool = false
    /// The day it is due by, if any.
    due: Option<Date> = .none
    /// The moment on that day it is due at, if it has one.
    at: Option<Time> = .none
    /// When to tell whoever is doing it that its moment came, if a reminder is set.
    remind: Option<Time> = .none
    /// Who is doing it: a member of the workspace, a person or an agent.
    assignee: Option<Actor> = .none
    /// Who is doing it when they are not a member: someone the workspace keeps in touch with,
    /// from its Contacts book. A task is a member's or a contact's, never both.
    contact: Option<contacts.Contact> = .none
    /// Who gave it to the agent it is assigned to.
    assigned_by: Option<Actor> = .none
    /// When it was given to that agent.
    assigned_at: Option<Time> = .none
    /// A fresh token only when an agent is given work or told to resume it. Two assignments
    /// on the same clock tick stay distinct and replaying either keeps its original token.
    assignment_generation: Option<Text> = .none
    /// A wait ended before its worker could finish reporting usage. Rotate
    /// the generation as part of settling that run, never underneath it.
    resume_after_run: Option<Text> = .none
    /// The words people sort it by across projects, such as "bug" or "errand".
    labels: Set<Text>
    /// The project it belongs to; none while it waits in the inbox.
    project: Option<Project> = .none
    priority: Priority = .none
    /// How much work it is, in points.
    estimate: Option<Int> = .none
    /// The task it is a subtask of, to any depth; none for a task of its own.
    parent: Option<Task> = .none
    /// Files attached to it.
    attachments: List<File>
    /// Where it was first written, when it was moved here from another tracker.
    origin: Option<Origin> = .none
    /// The page it is read at elsewhere.
    url: Option<Text> = .none
    /// What it keeps while an agent works it.
    work: Option<Work> = .none
    /// The selected material the requester explicitly contributed to this task.
    handoff: Option<Handoff> = .none
    /// A receipt for each worker that took the assignment and what it returned.
    attempts: Collection<Attempt>
    /// The next wait with a deadline, otherwise the first outstanding wait. Kept here so a
    /// place finds it without reading every task's work.
    waiting_for: Text = ""
    /// The next deadline, so the trigger wakes at the first wait that can expire.
    waiting_until: Option<Time> = .none
    /// The automation that ends its wait early, when one does.
    waiting_on: Text = ""
    /// The tasks this one relates to, with how they relate: where the workspace's links between
    /// tasks are kept.
    related: Collection<Related>

    search {
        filter "Tasks" = number >= 0 (icon: .list_tree)
        filter "Inbox" = project == .none
            and due == .none
            and not (status == .done or status == .cancelled) (icon: .inbox)
        // What waits for the person looking: what is due today or late, and what is theirs to do
        // whenever it is due, or due at no day at all.
        filter "Today" = not (status == .done or status == .cancelled)
            and (assignee == invoker or due <= today) (icon: .star)
        filter "Upcoming" = due > today
            and not (status == .done or status == .cancelled) (icon: .calendar)
        filter "Todos" = status == .todo or status == .backlog (icon: .circle)
        filter "Done" = status == .done or status == .cancelled (icon: .circle_check)
        filter "Assigned to me" = assignee == invoker
            and not (status == .done or status == .cancelled) (icon: .user)
        filter "Nobody yet" = assignee == .none
            and contact == .none
            and not (status == .done or status == .cancelled) (icon: .circle_dashed)
        filter "Agent work" = assigned_by != .none
            and not (status == .done or status == .cancelled) (icon: .bot)
        filter "Waiting" = waiting_for != ""
            and not (status == .done or status == .cancelled) (icon: .hourglass)
        filter due
        filter project
        filter priority
        filter parent
        filter labels
        filter status
        filter assignee
        hide done
        hide at
        hide remind
        hide assigned_by
        hide assigned_at
        hide assignment_generation
        hide resume_after_run
        hide estimate
        hide origin
        hide url
        hide work
        hide handoff
        hide attempts
        hide waiting_until
        hide waiting_on
        hide contact
        hide related
        // A task is named by its number: `#12` and `12` in the system's search find it.
        identity number
    }
}

/// One task another relates to, and how they relate: `blocks`, `blocked by`, `duplicate of`,
/// and so on.
type Related {
    /// The task it relates to.
    task: Task
    /// How they relate, in the service's words where it came from one.
    how: Text
}

/// The workspace's tasks and projects.
type Tasks {
    /// Every task, in the order people put them.
    items: Collection<Task>
    projects: Collection<Project>
    /// Where the tasks and threads here were first written: one for each place they came from.
    origins: Collection<Origin>
    /// The highest number given so far: the next task's is one more.
    numbers: Int merge counter
}

root tasks: Tasks

default view home for Tasks

default view task_page for Task

default view project_list for Project

views home (icon: .list), board (icon: .columns_2), threads (icon: .message_square) for Tasks

views project_list (icon: .list), project_board (icon: .columns_2), project_page (icon: .info) for Project

row view task_summary for Task

place view to_do for Tasks

/// Settle a proposal only on the unstarted task its author filed. The decision and these
/// checks run in the same Tasks action, including when a delayed reply arrives after someone
/// else has already changed or taken the task.
agents action decide_proposal(
    t: Task,
    proposer: Actor,
    title: Text,
    notes: Text,
    accept: Bool,
) uses time, random {
    require proposer.kind() == .agent and created(t)?.who == proposer "The proposal came from another agent"
    require invoker.kind() == .person or not accept and invoker == proposer "Only a person can accept a proposal"
    require not history(t).any(v -> v.kind != "created") "The proposed task has changed"
    require t.title == title
        and t.notes.text == notes
        and t.notes.markdown == RichText(notes).markdown "The proposed task has changed"
    require t.assignee == .none and t.contact == .none and t.assignment_generation == .none "The task has already been assigned"
    require t.status == .backlog and t.work == .none and t.waiting_for == "" "This task is no longer waiting for a decision"
    require t.attachments.is_empty()
        and t.parent == .none
        and tasks.items.descendants(t, .parent).is_empty() "The proposed task has changed"
    if accept { assign(t, who: .some(proposer)) } else { set_status(t, .cancelled) }
}

/// Check input before writing anything. The same rules apply to a newly submitted task
/// and to a selection attached to an existing task.
fn assignment_input_problem(
    who: Actor,
    me: Actor,
    goal: Text,
    source: Text,
    version: Text,
    anchor: Text,
    selection: Text,
) -> Text {
    if who.kind() != .agent or not in_workspace(who, me) {
        return "Choose an agent in this workspace"
    }
    if goal.trim().is_empty() or goal.len() > 2048 {
        return "Include a goal of up to 2048 characters"
    }
    if source.trim().is_empty() or source.len() > 1024 {
        return "Name the source"
    }
    if version.trim().is_empty() or version.len() > 256 {
        return "Identify the source version"
    }
    if anchor.len() > 1024 {
        return "The selection reference is too long"
    }
    if selection.trim().is_empty() or selection.len() > 32768 {
        return "Include a selection of up to 32768 characters"
    }
    ""
}

/// A retry of the original submission can arrive after the assistant has revised it.
fn submitted_material(t: Task, goal: Text, revision: Text, snapshot: Text) -> Bool {
    if let first = t.attempts.filter(a -> a.archived_revision != .none).first() {
        return first.archived_goal == goal
            and first.archived_revision == revision
            and first.archived_snapshot == snapshot
    }
    t.handoff?.goal == goal and t.handoff?.revision == revision and t.handoff?.snapshot == snapshot
}

/// Submit the selected material and its assignment as one change. Retry a lost reply
/// with the same submission key. A new intention always gets a new key, even on the same input.
agents action submit_assignment(
    tasks: Tasks,
    submission: Text,
    who: Actor,
    source: Text,
    revision: Text,
    snapshot: Text,
    goal: Text = "Check this work for mistakes, then finish the next step. Return the corrected work or the completed draft.",
    anchor: Text = "",
    independent: Bool = true,
    seconds: Int = 0,
) -> Task uses time, random {
    require not submission.trim().is_empty() and submission.len() <= 128 "Identify the submission"
    require seconds >= 0 and seconds <= 86400 "Use a time limit of at most one day"
    require invoker.kind() != .agent or invoker != who or independent and seconds <= 600 "Prepare a private draft within ten minutes"
    require not tasks.items.any(
        x -> x.handoff?.review_of == .none
            and x.handoff?.requester == invoker.principal()
            and x.handoff?.submission == submission
            and (x.handoff?.recipient != who
                or not submitted_material(x, goal, revision, snapshot)
                or x.handoff?.source != source
                or x.handoff?.anchor != anchor
                or (x.handoff?.seconds ?? 0) != seconds
                or x.handoff?.independent != independent),
    ) "This submission already identifies different work"
    require assignment_input_problem(who, invoker, goal, source, revision, anchor, snapshot)
        .is_empty() "{assignment_input_problem(who, invoker, goal, source, revision, anchor, snapshot)}"
    let requester = invoker.principal()
    let self_started = invoker.kind() == .agent and invoker == who
    let allotted = if self_started and seconds == 0 { 90 } else { seconds }
    let people = workspace.members.people.filter(p -> p.kind() == .person)
    let personal_draft = self_started and people.len() == 1
    let h = Handoff(
        requester: requester,
        prepared_for: if personal_draft { people.first() } else { .none },
        submission: .some(submission),
        recipient: .some(who),
        goal: .some(goal),
        source: .some(source),
        revision: .some(revision),
        anchor: .some(anchor),
        snapshot: .some(snapshot),
        independent: .some(independent),
        seconds: if seconds > 0 { .some(seconds) } else { .none },
    )
    if let prior = tasks.items
            .filter(
                x -> x.handoff?.review_of == .none
                    and x.handoff?.requester == requester
                    and x.handoff?.submission == submission,
            )
            .first() {
        return prior
    }
    tasks.numbers += 1
    tasks.items.insert(
        Task(
            number: tasks.numbers,
            title: goal,
            assignee: .some(who),
            assigned_by: .some(invoker),
            assigned_at: .some(now),
            assignment_generation: .some(random.id()),
            work: if allotted > 0 {
                .some(Work(waits: [], budget_ms: .some(allotted * 1000)))
            } else { .none },
            handoff: .some(h),
        ),
    )
}

/// Give the existing task and a frozen excerpt to a worker in one change. Nothing from
/// the caller's chat, other drafts or personal profile is attached implicitly.
agents action hand_off(
    t: Task,
    who: Actor,
    source: Text,
    revision: Text,
    snapshot: Text,
    anchor: Text = "",
    independent: Bool = true,
) uses time, random {
    require t.handoff == .none
        and t.assignee == .none
        and t.contact == .none
        and not closed(t.status)
        and work_of(t).sessions == 0
        and t.work?.stopped == .none
        and t.waiting_for == ""
        and work_of(t).waits.is_empty() "The task already has work or is closed"
    require assignment_input_problem(who, invoker, t.title, source, revision, anchor, snapshot)
        .is_empty() "{assignment_input_problem(who, invoker, t.title, source, revision, anchor, snapshot)}"
    require not assignment_full(t) "The pieces in work already fill what this task lets work at once"
    let h = Handoff(
        requester: invoker.principal(),
        recipient: .some(who),
        goal: .some(t.title),
        source: .some(source),
        revision: .some(revision),
        anchor: .some(anchor),
        snapshot: .some(snapshot),
        independent: .some(independent),
    )
    // Nested actions commit separately. Do not publish an assignment before its evidence.
    t.handoff = .some(h)
    t.assignee = .some(who)
    t.assigned_by = .some(invoker)
    t.assigned_at = .some(now)
    t.assignment_generation = .some(random.id())
}

/// A human can return to a draft their own assistant started for them.
/// Keep the actual requester on the task for retries and history.
fn assignment_requester(t: Task) -> Option<Actor> {
    if let who = t.handoff?.requester {
        if who.kind() == .person {
            return .some(who)
        }
        if t.handoff?.recipient == who {
            return t.handoff?.prepared_for
        }
    }
    .none
}

/// Commission a separate conclusion about exactly the same input. Each reviewer gets
/// its own receipt and result, without access to another worker's notes or findings.
agents action request_review(
    t: Task,
    who: Actor,
    question: Text,
    submission: Text = "",
) -> Task uses time, random {
    require not closed(t.status) "This task is closed"
    require who.kind() == .agent and in_workspace(who, invoker) "Choose a reviewer in this workspace"
    require not question.trim().is_empty() and question.len() <= 2048 "Give the reviewer a question of up to 2048 characters"
    require t.handoff != .none "This task has no frozen input"
    require assignment_requester(t) == invoker
        or t.handoff?.requester == invoker.principal()
        or t.assignee == invoker.principal() "Only the requester or assigned worker can delegate this review"
    require submission == "" or not submission.trim().is_empty() and submission.len() <= 128 "Identify the review submission"
    require submission == ""
        or not tasks.items.any(
            x -> x.handoff?.review_of == t.id()
                and x.handoff?.submission == submission
                and (x.handoff?.recipient != who or x.handoff?.goal != question),
        ) "This submission already identifies a different review"
    require not pieces_full(t, .none, true)
        or submission != ""
            and tasks.items.any(
                x -> x.handoff?.review_of == t.id() and x.handoff?.submission == submission,
            ) "The pieces in work already fill what this task lets work at once"
    if submission != "" {
        if let prior = tasks.items
                .filter(
                    x -> x.handoff?.review_of == t.id() and x.handoff?.submission == submission,
                )
                .first() {
            return prior
        }
    }
    let h = Handoff(
        requester: assignment_requester(t) ?? t.handoff?.requester ?? invoker.principal(),
        review_of: .some(t.id()),
        submission: if submission == "" { .none } else { .some(submission) },
        recipient: .some(who),
        goal: .some(question),
        source: t.handoff?.source,
        revision: t.handoff?.revision,
        anchor: t.handoff?.anchor,
        snapshot: t.handoff?.snapshot,
        independent: .some(true),
    )
    tasks.numbers += 1
    let child = tasks.items.insert(
        Task(
            number: tasks.numbers,
            title: question,
            parent: t,
            project: t.project,
            status: .todo,
            assignee: .some(who),
            assigned_by: .some(invoker),
            assigned_at: .some(now),
            assignment_generation: .some(random.id()),
            handoff: .some(h),
        ),
    )
    let last = tasks.items.filter(x -> x.parent == t and x != child).last() ?? t
    tasks.items.move(child, after: last)
    child
}

/// A worker acknowledges an assignment in the same operation that obtains the
/// selected input. An interrupted attempt needs an explicit new assignment to continue.
agents action take_assignment(t: Task, generation: Text, run: Text) -> Text uses time {
    require invoker.kind() == .agent and t.assignee == invoker "This assignment belongs to a different worker"
    require not generation.is_empty() and t.assignment_generation == generation "This assignment has changed"
    require not run.is_empty() and run.len() <= 128 "Name the invocation"
    require t.waiting_for == "" and t.work?.stopped == .none "This task is waiting or stopped"
    require not t.attempts.any(x -> x.run == run) "This invocation has already taken the assignment"
    require t.attempts.last()?.generation != generation "This assignment has already been taken"
    require not closed(t.status) "It is done already"
    let problem = session_problem(t)
    if not problem.is_empty() {
        let why = if time_used(t) {
            StoppedWhy.time
        } else if money_used(t) {
            StoppedWhy.budget
        } else if lost_too_often(t) { StoppedWhy.lost_worker } else { StoppedWhy.failed }
        t.work = counted_work(work_of(t), 0, 0, .some(Stopped(why: why, words: problem, at: now)))
        return json.encode(AssignmentRefusal(refused: problem))
    }
    let w = work_of(t)
    let drafts = t.attempts.filter(a -> a.worker == invoker and a.finding != .none)
    let last_draft = drafts.filter(a -> a.answer != .none or a.archived_revision != .none).last()
    let instruction = drafts.filter(a -> a.answer != .none).last()?.answer
    let input = json.encode(
        AssignmentInput(
            title: t.handoff?.goal ?? t.title,
            notes: if t.handoff?.independent == true { "" } else { t.notes.text },
            work: w,
            handoff: t.handoff,
            personal: t.handoff?.submission != .none
                and t.handoff?.review_of == .none
                and t.handoff?.recipient == invoker
                and assignment_requester(t) != .none
                and (t.handoff?.source != "assistant.context"
                    or t.handoff?.requester != invoker
                    or private_context_draft(t, invoker)),
            previous: if let d = last_draft {
                .some(Clarification(question: d.finding ?? "", answer: instruction ?? ""))
            } else { .none },
            clarifications: t.attempts
                .filter(
                    a -> a.worker == invoker and a.question != .none and a.answer != .none,
                )
                .map(
                    a -> Clarification(question: a.question ?? "", answer: a.answer ?? ""),
                ),
        ),
    )
    if let prior = t.attempts.last() {
        if prior.finished == .none {
            prior.stopped = .some(.lost_worker)
            prior.finished = .some(now)
        }
    }
    t.work = starting_work(w, now)
    t.status = .in_progress
    t.done = false
    t.attempts.insert(
        Attempt(generation: .some(generation), run: .some(run), worker: invoker, accepted: now),
    )
    input
}

/// A person can explicitly replace an interrupted worker without unassigning
/// and reassigning the task. An old acknowledgment cannot replace a newer run.
agents action recover_assignment(
    t: Task,
    generation: Text,
    run: Text,
    cause: Text,
    extra_seconds: Int = 0,
) uses time, random {
    require invoker.kind() == .person and (t.handoff == .none or assignment_requester(t) == invoker) "Only the requester can restart interrupted work"
    require not closed(t.status) and t.waiting_for == "" "This task is closed or waiting"
    require extra_seconds == 0
        or extra_seconds > 0
            and extra_seconds <= 86400
            and t.work?.stopped?.why == .time
            and time_used(t) "Only extend a task paused at its time limit"
    require not money_used(t) and (not time_used(t) or extra_seconds > 0) "Raise the task limit before resuming it"
    require t.assignment_generation == generation and t.attempts.last()?.generation == generation "This assignment has changed"
    require t.attempts.last()?.worker == t.assignee
        and t.attempts.last()?.run == run
        and (t.attempts.last()?.finished == .none or t.work?.stopped != .none) "This invocation is no longer active"
    require not cause.trim().is_empty() and cause.len() <= 2048 "Explain why the work should restart"
    if let prior = t.attempts.last() {
        if prior.finished == .none {
            prior.stopped = .some(.lost_worker)
            prior.finished = .some(now)
        }
    }
    t.resume_after_run = .none
    t.work = resumed_work(work_of(t), cause, now, extra_seconds)
    t.assignment_generation = .some(random.id())
}

/// Settle the worker's own receipt with its result. A stale completion cannot finish a
/// newer session, close another worker's wait, or overwrite an earlier conclusion.
agents action finish_assignment(
    t: Task,
    generation: Text,
    run: Text,
    finding: Text,
    clarification: Bool = false,
    stopped: Option<StoppedWhy> = .none,
    spent_micros: Int = 0,
    worked_ms: Int = 0,
    reported_tokens: Option<Int> = .none,
    missing_fact: Bool = false,
) -> Text uses time, random {
    require invoker.kind() == .agent and t.assignee == invoker "This assignment belongs to a different worker"
    require t.assignment_generation == generation "This assignment has changed"
    require not closed(t.status) and t.work?.stopped == .none "This work has already stopped"
    require t.attempts.last()?.run == run "This invocation is no longer active"
    require t.attempts.last()?.worker == invoker
        and t.attempts.last()?.generation == generation
        and t.attempts.last()?.finished == .none "This invocation has already ended"
    require spent_micros >= 0 and worked_ms >= 0 "Usage must be nonnegative"
    require not (reported_tokens ?? 0) < 0 "Usage must be nonnegative"
    require not finding.trim().is_empty() "Include the result or why the work stopped"
    require not clarification and not missing_fact
        or clarification
            and (not missing_fact or private_context_draft(t, invoker))
            and t.handoff?.independent == true
            and stopped == .none
            and t.waiting_for == ""
            and work_of(t).waits.is_empty()
            and finding.len() <= 1024 "A question needs an active independent handoff"
    if let receipt = t.attempts.last() {
        receipt.finished = .some(now)
        receipt.stopped = stopped
        if spent_micros > 0 {
            receipt.spent_micros = .some(spent_micros)
        }
        receipt.worked_ms = .some(worked_ms)
        receipt.reported_tokens = reported_tokens
        if stopped == .none and (t.resume_after_run == run or t.waiting_for != "") {
            t.work = counted_work(work_of(t), spent_micros, worked_ms, .none)
            if t.resume_after_run == run {
                t.resume_after_run = .none
                t.assignment_generation = .some(random.id())
            }
            return "waiting"
        }
        if clarification {
            receipt.question = .some(finding)
            if missing_fact {
                // Only a factual question freezes its original selection.
                // Other questions have no archived revision, including older
                // questions that predate this distinction.
                receipt.archived_revision = t.handoff?.revision
                receipt.archived_goal = t.handoff?.goal
                receipt.archived_snapshot = t.handoff?.snapshot
            }
        } else if stopped == .none {
            receipt.finding = .some(finding)
        }
        let ended: Option<Stopped> = if let why = stopped {
            .some(Stopped(why: why, words: finding, at: now))
        } else { .none }
        let counted = counted_work(work_of(t), spent_micros, worked_ms, ended)
        if clarification {
            t.work = waiting_work(counted, [Wait(kind: .answer, what: finding)], now)
            t.waiting_for = finding
            t.waiting_until = .none
            t.waiting_on = ""
            return "needs_answer"
        }
        t.work = counted
        if stopped == .none
            and t.handoff != .none
            and t.waiting_for == ""
            and t.status == .in_progress {
            t.status = .in_review
        }
        if through(t) and t.parent != .none {
            for p in tasks.items.ancestors(t, .parent) {
                if p.waiting_for != "" { settle_waits(p, pieces: true) }
            }
        }
    }
    if stopped != .none { "stopped" } else { "recorded" }
}

/// The latest attempt belongs to the active assignment only until the next
/// generation. A question from an old worker must never authorize a new one.
fn current_attempt(t: Task) -> Option<Attempt> {
    if let receipt = t.attempts.last() {
        if receipt.generation == t.assignment_generation and t.assignee == receipt.worker {
            return .some(receipt)
        }
    }
    .none
}

fn awaits_answer(t: Task) -> Bool {
    if let a = current_attempt(t) {
        a.question != .none
            and a.answer == .none
            and t.work?.stopped == .none
            and work_of(t).waits.any(x -> x.kind == .answer and a.question == x.what)
            and not closed(t.status)
    } else { false }
}

fn assignment_phase(t: Task) -> Text {
    if t.status == .cancelled {
        return "cancelled"
    }
    if t.status == .done {
        return "done"
    }
    if t.work?.stopped != .none {
        return "stopped"
    }
    if awaits_answer(t) {
        return "needs_answer"
    }
    if t.waiting_for != "" {
        return "waiting"
    }
    if let a = current_attempt(t) {
        // The task and its receipt are read separately. A reader can have the
        // task from before the claim or settlement and the newer receipt.
        // Wait for that session's accounting, even if it took zero milliseconds.
        let w = work_of(t)
        if a.finished == .none or w.session_since != .none or w.sessions < t.attempts.len() {
            return "working"
        }
        if a.finding != .none {
            return "in_review"
        }
        return "stopped"
    }
    if t.assignee?.kind() == .agent { "offered" } else { "unassigned" }
}

/// A shortcut or a second device can find this person's recent handoffs without
/// having the originating editor open. Return only references and state. Reading
/// an excerpt or a finding is a separate request against the particular task.
type RecentAssignment {
    task: Text
    source: Text
    revision: Text
    anchor: Text
    state: Text
    review_of: Option<Text>
}

agents action recent_assignments(
    tasks: Tasks,
    limit: Int = 12,
    results_only: Bool = false,
) -> Text {
    require invoker.kind() == .person "Only a person can ask for their recent handoffs"
    require limit >= 1 and limit <= 50 "Ask for one to fifty references"
    let mine = tasks.items.filter(
        x -> assignment_requester(x) == invoker
            and (not results_only
                or x.status != .cancelled
                    and current_attempt(x)?.finding != .none
                    and assignment_phase(x) != "working"),
    )
    let ordered = mine.sort_by(x -> latest(x.assigned_at, current_attempt(x)?.finished), desc)
    json.encode(
        ordered
            .take(limit)
            .map(
                x -> RecentAssignment(
                    task: x.id(),
                    source: x.handoff?.source ?? "",
                    revision: x.handoff?.revision ?? "",
                    anchor: x.handoff?.anchor ?? "",
                    state: assignment_phase(x),
                    review_of: x.handoff?.review_of,
                ),
            ),
    )
}

/// Return a small result with its exact source version. This reads only the named
/// task and never starts a new run or returns another reviewer's conclusion.
agents action assignment_status(t: Task) -> Text {
    require t.handoff != .none "This task has no handoff"
    let current = current_attempt(t)
    let phase = assignment_phase(t)
    json.encode(
        AssignmentStatus(
            task: t.id(),
            source: t.handoff?.source ?? "",
            revision: t.handoff?.revision ?? "",
            anchor: t.handoff?.anchor ?? "",
            state: phase,
            generation: t.assignment_generation,
            run: current?.run,
            worker: t.assignee,
            independent: t.handoff?.independent == true,
            question: if awaits_answer(t) { current?.question } else { .none },
            finding: if phase == "working" { .none } else { current?.finding },
            stopped: t.work?.stopped?.words,
            worked_ms: work_of(t).worked_ms,
            limit_ms: work_of(t).budget_ms,
            needs_time: t.work?.stopped?.why == .time and time_used(t),
        ),
    )
}

/// Answer a particular outstanding question, never the most recent conversation.
/// An answer resumes this worker only. It grants no access and approves no outside action.
agents action answer_assignment(
    t: Task,
    generation: Text,
    run: Text,
    answer: Text,
) uses time, random {
    require invoker.kind() == .person and assignment_requester(t) == invoker "Only the requester can answer this question"
    require awaits_answer(t)
        and t.assignment_generation == generation
        and current_attempt(t)?.run == run "This question no longer needs an answer"
    require not answer.trim().is_empty() and answer.len() <= 4096 "Give an answer of up to 4096 characters"
    if let receipt = current_attempt(t) {
        receipt.answer = .some(answer.trim())
        receipt.answered_by = .some(invoker)
        let w = work_of(t)
        let left = w.waits.filter(x -> x.kind != .answer or receipt.question != x.what)
        if let first = next_wait(left) {
            t.work = waiting_work(w, left, now)
            t.waiting_for = first.what
            t.waiting_until = first.until
            t.waiting_on = first.event
        } else {
            t.work = resumed_work(w, answer.trim(), now, 0)
            t.waiting_for = ""
            t.waiting_until = .none
            t.waiting_on = ""
            t.assignment_generation = .some(random.id())
        }
    }
}

/// Keep writing from a result the person actually read. This does not publish,
/// send or grant new permissions. The earlier version stays on its attempt.
agents action continue_assignment(
    t: Task,
    generation: Text,
    run: Text,
    instruction: Text,
) uses time, random {
    require invoker.kind() == .person and assignment_requester(t) == invoker "Only the requester can continue this draft"
    require t.handoff?.independent == true
        and assignment_phase(t) == "in_review"
        and t.assignment_generation == generation
        and current_attempt(t)?.run == run "This draft has changed"
    require not instruction.trim().is_empty() and instruction.len() <= 4096 "Say what to change in up to 4096 characters"
    require not time_used(t) and not money_used(t) "Raise the task limit before resuming it"
    require not held_back(t) "The pieces in work already fill what this task lets work at once"
    if let prior = current_attempt(t) {
        prior.answer = .some(instruction.trim())
        prior.answered_by = .some(invoker)
        t.work = resumed_work(work_of(t), instruction.trim(), now, 0)
        t.status = .todo
        t.assignment_generation = .some(random.id())
    }
}

fn owns_context_draft(t: Task, who: Actor) -> Bool {
    who.kind() == .agent
        and created(t)?.who == who
        and t.handoff?.requester == who
        and t.handoff?.recipient == who
        and t.assignee == who
        and t.assigned_by == who
        and t.handoff?.independent == true
        and t.handoff?.submission != .none
        and t.handoff?.review_of == .none
        and t.handoff?.source == "assistant.context"
}

fn private_context_draft(t: Task, who: Actor) -> Bool {
    let people = workspace.members.people.filter(p -> p.kind() == .person)
    owns_context_draft(t, who) and people.len() == 1 and t.handoff?.prepared_for == people.first()
}

/// A person can change a draft through the same assistant, even putting it
/// back as it was. Only an uninterrupted history of automatic work permits
/// another observation to revise or withdraw it.
fn context_draft_phase(t: Task, who: Actor) -> Text {
    let versions = history(t)
    if t.resume_after_run != .none
        or t.waiting_until != .none
        or t.waiting_on != ""
        or t.attempts.any(a -> a.worker != who or a.answered_by != .none or a.answer != .none)
        or versions.is_empty()
        or versions.any(
            v -> v.who != who
                or not (v.is(submit_assignment)
                    or v.is(take_assignment)
                    or v.is(finish_assignment)
                    or v.is(refresh_assignment)),
        )
        or t.handoff?.goal != t.title
        or t.notes.text != ""
        or not t.attachments.is_empty()
        or t.parent != .none
        or tasks.items.any(x -> x.handoff?.review_of == t.id())
        or not tasks.items.descendants(t, .parent).is_empty() {
        return "kept"
    }
    let phase = assignment_phase(t)
    let w = work_of(t)
    if (phase == "offered" or phase == "working")
        and t.assignment_generation != .none
        and w.waits.is_empty()
        and session_problem(t).is_empty() {
        return "busy"
    }
    if current_attempt(t)?.finished != .none {
        if phase == "in_review" and t.status == .in_review and w.waits.is_empty() {
            return phase
        }
        if phase == "needs_answer" and t.status == .in_progress and w.waits.len() == 1 {
            return phase
        }
    }
    "kept"
}

/// The source reports completion. Withdraw only the assistant's own unattended
/// draft. Cancelling a parent would also close another worker's task.
agents action retire_assignment(
    t: Task,
    submission: Text,
    anchor: Text,
    revision: Text,
) -> Text uses time {
    require owns_context_draft(t, invoker) "Only the assistant that started this draft can withdraw it"
    require t.handoff?.submission == submission
        and not anchor.trim().is_empty()
        and t.handoff?.anchor == anchor
        and t.handoff?.revision == revision "The draft belongs to another observation"
    if closed(t.status) {
        return "closed"
    }
    let phase = context_draft_phase(t, invoker)
    if phase == "busy" or phase == "kept" {
        return phase
    }
    if phase == "needs_answer" {
        // The original question stays on its receipt. Clearing the wait here
        // never answers it, assigns another generation or wakes a worker.
        t.work = waiting_work(work_of(t), [], now)
        t.waiting_for = ""
    }
    set_status(t, .cancelled)
    "retired"
}

/// Check the same history, receipt and limits when considering a background
/// review and again when its evidence arrives. Only a committed retry may
/// refer to an older receipt.
fn refresh_phase(
    t: Task,
    who: Actor,
    previous_revision: Text,
    question_generation: Text,
    question_run: Text,
    current: Bool,
) -> Text {
    let phase = context_draft_phase(t, who)
    let guarded = question_generation != "" or question_run != ""
    if guarded {
        // On a lost reply the worker may already be asking its next question.
        // Scope a retry to the receipt that the committed revision superseded.
        let receipt = if current {
            t.attempts
                .filter(
                    a -> a.archived_revision != .none and a.generation != t.assignment_generation,
                )
                .last()
        } else { current_attempt(t) }
        if not private_context_draft(t, who)
            or question_generation.trim().is_empty()
            or question_run.trim().is_empty()
            or receipt?.generation != question_generation
            or receipt?.run != question_run
            or receipt?.question == .none
            or receipt?.answer != .none
            or receipt?.answered_by != .none
            or receipt?.archived_snapshot == .none
            or receipt?.archived_goal == .none
            or receipt?.worked_ms == .none
            or receipt?.archived_revision != previous_revision {
            return "waiting"
        }
    }
    if phase == "busy" {
        return phase
    }
    if phase != "in_review" and phase != "needs_answer" {
        return "waiting"
    }
    if current {
        return "current"
    }
    if time_used(t) or money_used(t) or assignment_full(t) {
        return "waiting"
    }
    if phase == "needs_answer" {
        let w = work_of(t)
        if not private_context_draft(t, who)
            or current_attempt(t)?.question != t.waiting_for
            or current_attempt(t)?.archived_revision != previous_revision
            or current_attempt(t)?.worked_ms == .none
            or current_attempt(t)?.archived_snapshot != t.handoff?.snapshot
            or current_attempt(t)?.archived_goal != t.handoff?.goal
            or w.session_since != .none
            or w.sessions != t.attempts.len() {
            return "waiting"
        }
        if not guarded {
            // The new source may have arrived while the worker was still
            // writing this question. No work starts without a later review.
            return "needs_fact"
        }
    } else if guarded {
        return "waiting"
    }
    phase
}

/// Let the same assistant compare new evidence with the exact selection
/// already accepted for an unattended draft or a pending factual question.
agents action assignment_for_review(
    t: Task,
    anchor: Text,
    revision: Text,
    generation: Text,
    run: Text,
) -> Text {
    let receipt = current_attempt(t)
    if not private_context_draft(t, invoker)
        or anchor.trim().is_empty()
        or t.handoff?.anchor != anchor
        or t.handoff?.revision != revision
        or generation.trim().is_empty()
        or run.trim().is_empty()
        or receipt?.generation != generation
        or receipt?.run != run
        or receipt?.stopped != .none {
        return ""
    }
    let phase = refresh_phase(t, invoker, revision, "", "", false)
    if phase == "needs_fact" or phase == "in_review" and receipt?.finding != .none {
        return t.handoff?.snapshot ?? ""
    }
    ""
}

/// Revise the assistant's own draft when its source changes. Recheck the version
/// and the last worker's receipt together before offering another turn.
agents action refresh_assignment(
    t: Task,
    anchor: Text,
    previous_revision: Text,
    revision: Text,
    snapshot: Text,
    goal: Text,
    question_generation: Text = "",
    question_run: Text = "",
) -> Text uses time, random {
    require owns_context_draft(t, invoker) "Only the assistant that started this draft can update it"
    require not anchor.trim().is_empty() and t.handoff?.anchor == anchor "This draft belongs to another source"
    require assignment_input_problem(
            invoker,
            invoker,
            goal,
            "assistant.context",
            revision,
            anchor,
            snapshot,
        )
        .is_empty() "Choose a valid source revision, goal and selection"
    require closed(t.status)
        or t.handoff?.revision == previous_revision
        or t.handoff?.revision == revision "The draft has moved to a different revision"
    require closed(t.status)
        or t.handoff?.revision != revision
        or t.handoff?.snapshot == snapshot and t.handoff?.goal == goal "This revision already identifies different material"
    if closed(t.status) {
        return "closed"
    }
    let phase = refresh_phase(
        t,
        invoker,
        previous_revision,
        question_generation,
        question_run,
        t.handoff?.revision == revision,
    )
    if (phase == "needs_answer" or phase == "needs_fact") and t.handoff?.snapshot == snapshot {
        return "waiting"
    }
    if phase != "needs_answer" and phase != "in_review" {
        return phase
    }
    if let prior = current_attempt(t) {
        if prior.archived_revision == .none {
            prior.archived_revision = t.handoff?.revision
            prior.archived_goal = t.handoff?.goal
            prior.archived_snapshot = t.handoff?.snapshot
        }
        t.handoff = .some(
            Handoff(
                requester: invoker,
                prepared_for: t.handoff?.prepared_for,
                submission: t.handoff?.submission,
                recipient: .some(invoker),
                goal: .some(goal),
                source: .some("assistant.context"),
                revision: .some(revision),
                anchor: .some(anchor),
                snapshot: .some(snapshot),
                independent: .some(true),
                seconds: t.handoff?.seconds,
            ),
        )
        t.title = t.handoff?.goal ?? t.title
        t.work = resumed_work(work_of(t), "Source revised", now, 0)
        t.waiting_for = ""
        t.status = .todo
        t.assigned_at = .some(now)
        t.assignment_generation = .some(random.id())
        return "updated"
    }
    "waiting"
}

/// Adds a task. Pass only `title` to parse dates and names. Extra arguments keep it literal.
/// In a list entry or a title-only call, "Call the landlord fri 10am @Bo" sets Friday at ten
/// and assigns the task to Bo if the name is unambiguous. Even `null` or a default value counts
/// as an extra argument. Use `p` for the project, `status` for the status, `due` for the day
/// (YYYY-MM-DD) and `at` for an exact time (RFC 3339 with a time zone, to the second).
primary action new_task(
    tasks: Tasks,
    p: Option<Project> = .none,
    status: Option<Status> = .none,
    due: Option<Date> = .none,
    at: Option<Time> = .none,
    assignee: Option<Actor> = .none,
    title: Text = "",
    remind: Option<Time> = .none,
    notes: RichText = RichText(""),
) -> Task uses time, random (icon: .plus, label: "New task") {
    require may_take(assignee, invoker) "{assignee?.name() ?? ""} is not in this workspace"
    tasks.numbers += 1
    // A task made for an agent is given to it as `assign` gives one: who gave it, and when, are
    // what its work starts from and what Agent work lists it by.
    let to_agent = if let w = assignee { w.kind() == .agent } else { false }
    tasks.items.insert(
        Task(
            number: tasks.numbers,
            title: title,
            notes: notes,
            due: if due != .none { due } else { at?.day() },
            at: moved(at, at?.day(), due),
            remind: remind,
            assignee: assignee,
            assigned_by: if to_agent { .some(invoker) } else { .none },
            assigned_at: if to_agent { .some(now) } else { .none },
            assignment_generation: if to_agent { .some(random.id()) } else { .none },
            project: p,
            status: status ?? .backlog,
            done: closed(status ?? .backlog),
        ),
    )
}

/// A task to make with the tasks under it, to any depth, in one call: a piece of work written
/// with its steps, as `new_tasks` takes them beside the titles it adds on their own.
type NewTask {
    title: Text
    children: List<NewTask>
}

/// Adds every task of `titles` at once, and every tree of `items` with the tasks under it, as
/// one change: none of them is made when one cannot be (a blank title), so a caller's batch is
/// whole or nothing. Each step stands under its task as `add_subtask` puts one. With `done`,
/// they are work already finished, written down to keep: done, as checking each off would leave
/// it.
action new_tasks(
    titles: List<Text>,
    p: Option<Project> = .none,
    done: Bool = false,
    items: List<NewTask> = [],
) -> List<Task> (icon: .plus, label: "New tasks", did: "added tasks") {
    require not titles.any(title -> title.trim().is_empty()) "A task needs a title"
    require items.all(item -> named_tree(item)) "A task needs a title"
    // Each title's task is kept as it is inserted: reading the batch back from the collection
    // would walk every task the workspace holds, once per batch.
    let first = tasks.numbers
    let status: Status = if done { .done } else { .backlog }
    let made: List<Task> = titles.map(
        (title, i) -> tasks.items.insert(
            Task(
                number: first + i + 1,
                title: title.trim(),
                project: p,
                status: status,
                done: done,
            ),
        ),
    )
    tasks.numbers += titles.len()
    // The trees in the order each task is made, each naming the task over it by its place
    // among the trees' tasks: -1 at the top, else the place of the task it goes under. The
    // titles stand first in `made`, so the trees' places count on from theirs.
    let base = made.len()
    for step in flatten_trees(items) {
        tasks.numbers += 1
        let parent: Option<Task> = if step.under >= 0 { made.at(base + step.under) } else { .none }
        let one = tasks.items.insert(
            Task(
                number: tasks.numbers,
                title: step.title.trim(),
                project: p,
                parent: parent,
                status: status,
                done: done,
            ),
        )
        // A step stands after the last task under its task, as `add_subtask` puts it.
        if let at = parent {
            let last = tasks.items.filter(x -> x.parent == at and x != one).last() ?? at
            tasks.items.move(one, after: last)
        }
        made = [made, [one]].flat_map(x -> x)
    }
    made
}

/// One task of a tree `new_tasks` makes, and the place of the task it stands under among the
/// tree's tasks: -1 at the top.
type NewStep {
    title: Text
    under: Int
}

/// Whether `item` and every task under it has a title.
fn named_tree(item: NewTask) -> Bool {
    item.title.trim() != "" and item.children.all(child -> named_tree(child))
}

/// The trees `items` as the tasks `new_tasks` makes them, each followed by the tasks under it.
fn flatten_trees(items: List<NewTask>) -> List<NewStep> {
    flatten_under(items, -1, [])
}

/// The trees `items`, whose tasks go under the task at `under` (-1 at the top), appended to
/// `out` in the order they are made.
fn flatten_under(items: List<NewTask>, under: Int, out: List<NewStep>) -> List<NewStep> {
    for item in items {
        let at = out.len()
        out = [out, [NewStep(title: item.title, under: under)]].flat_map(x -> x)
        out = flatten_under(item.children, at, out)
    }
    out
}

/// Starts a project, with what it is for when the caller says.
action new_project(tasks: Tasks, notes: RichText = RichText("")) -> Project (
    icon: .folder_plus,
    label: "New project",
) {
    tasks.projects.insert(Project(name: std.say("New project"), notes: notes))
}

/// Sets whether a project is one with an end, or an ongoing responsibility.
action set_kind(p: Project, kind: Kind) (label: "Kind") {
    require p.kind != kind "It has that kind already"
    p.kind = kind
}

/// Renames a project.
action rename(p: Project, name: Text) {
    require not name.trim().is_empty() "Name the project"
    p.name = name
}

/// Adds someone involved in a project, with the role they have there.
action involve(p: Project, name: Text, role: Text = "") (icon: .user_plus, label: "Add person") {
    require not name.trim().is_empty() "Name the person"
    p.people.insert(Person(name: name.trim(), role: role))
}

/// Takes someone off a project.
action remove_person(p: Project, person: Person) (icon: .user_minus, label: "Remove person") {
    p.people.remove(person)
}

/// Deletes a project; its tasks go back to the inbox.
destructive action remove_project(p: Project) (icon: .trash, label: "Delete project") {
    for t in tasks.items.filter(t -> t.project == p) {
        t.project = .none
    }
    tasks.projects.remove(p)
}

/// Adds a task to a project at `status`. It is the project's primary action, so its key brings the
/// person to the entry that adds there.
primary action add_to(p: Project, title: Text = "", status: Option<Status> = .none) -> Task (
    icon: .plus,
    label: "New task",
) {
    tasks.numbers += 1
    tasks.items.insert(
        Task(
            number: tasks.numbers,
            title: title,
            project: p,
            status: status ?? .backlog,
            done: closed(status ?? .backlog),
        ),
    )
}

/// Sets what a task is called.
action retitle(t: Task, title: Text) (icon: .pencil, label: "Rename") {
    require not title.trim().is_empty() "A task needs a title"
    t.title = title
}

/// Whether `place` is `top` or one of the tasks over it.
fn within(items: List<Task>, place: Option<Task>, top: Task) -> Bool {
    if let p = place {
        p == top or items.ancestors(p, .parent).any(a -> a == top)
    } else { false }
}

/// Moves a task to a place in the outline: at the end of `parent`'s subtasks (the top level for
/// none), or where `before` stands. What is put under a closed task opens it.
action move_to(moved: Task, parent: Option<Task>, before: Option<Task>) uses time {
    require not within(tasks.items, parent, moved)
        and not within(tasks.items, before?.parent, moved) "A task cannot go inside itself"
    if let b = before {
        tasks.items.place(moved, .parent, before: b)
    } else {
        tasks.items.place(moved, .parent, inside: parent)
    }
    if not closed(moved.status) and tasks.items.ancestors(moved, .parent).any(a -> closed(a.status)) {
        set_status(moved, .todo)
    }
}

/// Moves a task under the task the view shows just over it in its group, as `Ctrl+]` does; with
/// none named, under the task above it in the list.
action indent(t: Task, above: Option<Task> (above)) uses time (
    label: "Indent",
    icon: .arrow_right,
    key: "Ctrl+]",
    group: "Move",
) {
    applies above != .none and above != t.parent "Nothing over it to move under"
    tasks.items.place(t, .parent, under: above)
    if not closed(t.status) and tasks.items.ancestors(t, .parent).any(a -> closed(a.status)) {
        set_status(t, .todo)
    }
}

/// Moves a task out from under its parent, just after it, as `Ctrl+[` does in an outline.
action outdent(t: Task) (label: "Outdent", icon: .arrow_left, key: "Ctrl+[", group: "Move") {
    applies t.parent != .none "It is at the top level already"
    if let p = t.parent { tasks.items.place(t, .parent, after: p) }
}

/// Puts a task in a column of the board, at the place `at` among the tasks already there: what a
/// card's drag names. A drop in its own column only moves it among the column's tasks.
action set_status(t: Task, status: Status, at: Int = 0) uses time (
    label: "Status",
    settles: t.status,
) {
    require status != .done
        or invoker.kind() == .person
        or t.handoff == .none
            and not tasks.items
                .descendants(t, .parent)
                .any(x -> x.handoff != .none and not closed(x.status)) "A person signs off on a handoff"
    t.status = status
    t.done = closed(status)
    // A place counts among the column's other tasks: the moved one stands in it already.
    tasks.items.move(t, to: at, among: tasks.items.filter(x -> x.status == status))
    if closed(status) {
        // Closing a task invalidates any work still running, even if the task
        // is reopened before the worker next reports back.
        if let running = t.attempts.last() {
            if running.finished == .none {
                running.finished = .some(now)
                running.stopped = .some(.person)
                t.work = counted_work(work_of(t), 0, 0, .none)
            }
        }
        for x in tasks.items.descendants(t, .parent) {
            if not closed(x.status) {
                x.status = status
                x.done = true
                if let running = x.attempts.last() {
                    if running.finished == .none {
                        running.finished = .some(now)
                        running.stopped = .some(.person)
                        x.work = counted_work(work_of(x), 0, 0, .none)
                    }
                }
            }
        }
        for a in tasks.items.ancestors(t, .parent) {
            if closed(a.status) {
                a.status = .todo
                a.done = false
            }
        }
    } else if tasks.items.ancestors(t, .parent).any(a -> closed(a.status)) {
        for a in tasks.items.ancestors(t, .parent) {
            if closed(a.status) {
                a.status = .todo
                a.done = false
            }
        }
    }
    if through(t) and t.parent != .none {
        for p in tasks.items.ancestors(t, .parent) {
            if p.waiting_for != "" { settle_waits(p, pieces: true) }
        }
    }
}

/// Whether the working time a task may use is spent.
fn time_used(t: Task) -> Bool {
    if let w = t.work {
        if let budget = w.budget_ms { w.worked_ms >= budget } else { false }
    } else { false }
}

/// Whether the money a task may spend is spent.
fn money_used(t: Task) -> Bool {
    if let w = t.work {
        if let budget = w.budget_micros { w.spent_micros >= budget } else { false }
    } else { false }
}

/// Whether the task's sessions were lost too often in a row to begin another: two ended without
/// finishing since the last one ended or its person said go on.
fn lost_too_often(t: Task) -> Bool {
    if let w = t.work { w.lost >= 2 } else { false }
}

/// Whether work on a piece is over for now: it is closed, waiting for a person to look, or its
/// work stopped.
fn through(x: Task) -> Bool {
    closed(x.status) or x.status == .in_review or x.work?.stopped != .none
}

/// Whether the work on a piece began and is not over.
fn in_work(x: Task) -> Bool {
    not through(x) and if let w = x.work { w.sessions > 0 } else { false }
}

/// Whether every task under `t` is through.
fn pieces_through(t: Task) -> Bool {
    let under = tasks.items.descendants(t, .parent)
    not under.is_empty() and under.all(x -> through(x))
}

/// Whether the task's pieces already fill the number of them its task lets be in work at once.
fn held_back(t: Task) -> Bool {
    if let p = t.parent { pieces_full(p, .some(t), false) } else { false }
}

fn assignment_full(t: Task) -> Bool {
    if let p = t.parent { pieces_full(p, .some(t), true) } else { false }
}

fn reserved(x: Task) -> Bool {
    in_work(x)
        or x.assignee?.kind() == .agent and x.assignment_generation != .none and not through(x)
}

fn pieces_full(p: Task, except: Option<Task>, include_offers: Bool) -> Bool {
    if let at_once = p.work?.pieces_at_once {
        tasks.items
            .filter(x -> x.parent == p and except != x)
            .count(x -> if include_offers { reserved(x) } else { in_work(x) })
            >= at_once
    } else { false }
}

/// A drop names a gap between visible cards, but set_status moves among
/// all tasks at that stage, including other projects and hidden steps.
action place_card(moved: Task, status: Status, at: Int, cards: List<Task>) uses time (
    label: "Move card",
) {
    let visible = cards.filter(x -> x != moved and x.status == status)
    let all = tasks.items.filter(x -> x != moved and x.status == status)
    let position = if let next = visible.at(at) {
        all.index_of(next) ?? at
    } else if let last = visible.last(), index = all.index_of(last) { index + 1 } else { at }
    set_status(moved, status, position)
}

/// Puts every chosen task in one column (or project) at once, as one change.
action set_status_many(chosen: List<Task>, status: Status, at: Int = 0) uses time (
    icon: .columns_2,
    label: "Move to",
    did: "moved tasks",
) {
    require not chosen.is_empty() "Choose the tasks to move"
    for t in chosen {
        if not closed(t.status) { set_status(t, status, at) }
    }
}

/// Checks a task off with every task under it, or opens it again with the tasks it is under.
action check(t: Task, done: Bool = not closed(t.status)) (
    label: if done { "Complete" } else { "Reopen" },
    icon: .check,
    on: closed(t.status),
    key: "Ctrl+Enter",
    settles: t.done,
) {
    if closed(t.status) != done {
        set_status(t, if done { .done } else { .todo })
    }
}

/// Adds a subtask under a task, in its project and column, and opens a closed one: there is work
/// under it now.
action add_subtask(t: Task, title: Text) -> Task uses time (
    label: "Add subtask",
    icon: .list_tree,
    did: "added a subtask",
    key: "Ctrl+Shift+N",
) {
    insert_step(tasks, t, title)
}

/// Creates a numbered subtask in the list that owns its parent.
agents action insert_step(tasks: Tasks, parent: Task, title: Text) -> Task uses time (
    did: "added a subtask",
) {
    require tasks.items.contains(parent) "The parent task is no longer in this list"
    tasks.numbers += 1
    // A step is work still to do: under a finished task it is a step to do, and the task opens.
    let status = if closed(parent.status) { Status.todo } else { parent.status }
    let made = tasks.items.insert(
        Task(
            number: tasks.numbers,
            title: title,
            parent: parent,
            project: parent.project,
            status: status,
        ),
    )
    let last = tasks.items.filter(x -> x.parent == parent and x != made).last() ?? parent
    tasks.items.move(made, after: last)
    if closed(parent.status) { set_status(parent, .todo) }
    made
}

/// Takes away the subtask the entry left empty: a field that began one and was left blank is no
/// step of the work, so nothing empty stands under the task.
agents action remove_empty_step(t: Task) (did: "removed an empty step") {
    for x in tasks.items.filter(x -> x.parent == t and x.title.trim().is_empty()) {
        tasks.items.remove(x)
    }
}

/// Sets the day a task is due by, from the presets or a day the person picks.
action due_today(t: Task) uses time (label: "Today", icon: .star, key: "Ctrl+T", group: "Due") {
    require not closed(t.status) "It is done already"
    t.at = moved(t.at, t.at?.day(), today)
    t.remind = moved(t.remind, t.due, today)
    t.due = today
}

/// Makes a task due tomorrow.
action due_tomorrow(t: Task) uses time (label: "Tomorrow", icon: .calendar, group: "Due") {
    require not closed(t.status) "It is done already"
    t.at = moved(t.at, t.at?.day(), today + 1d)
    t.remind = moved(t.remind, t.due, today + 1d)
    t.due = today + 1d
}

/// Makes a task due at the start of next week.
action due_next_week(t: Task) uses time (label: "Next week", icon: .calendar, group: "Due") {
    require not closed(t.status) "It is done already"
    t.at = moved(t.at, t.at?.day(), today.start_of_week() + 1w)
    t.remind = moved(t.remind, t.due, today.start_of_week() + 1w)
    t.due = today.start_of_week() + 1w
}

/// Makes a task due on a day the person picks. Its moment and its reminder move with it, at the
/// same time of day: a task due Wednesday at six, reminded at six, moved to Friday is due Friday
/// at six and reminded then.
action schedule(t: Task, due: Option<Date>) uses time (
    label: "Pick date",
    icon: .calendar,
    key: "Ctrl+D",
    group: "Due",
    settles: t.due,
) {
    // A due moment belongs to its day. A reminder can stand on its own.
    t.at = if let d = due { moved(t.at, t.at?.day(), d) } else { .none }
    t.remind = moved(t.remind, t.due, due)
    t.due = due
}

/// `moment` moved with its task from the day `from` to the day `to`, at the same time of day; as
/// it was when either day is missing. Each action that moves a task's day writes it itself, so a
/// command over many chosen tasks stays one change.
fn moved(moment: Option<Time>, from: Option<Date>, to: Option<Date>) -> Option<Time> {
    if let m = moment {
        if let f = from { if let d = to { m + (d - f) } else { m } } else { m }
    }
}

/// Sets the time of day a task is due at: the day it is on stays, and a task with no day is due
/// on the day the moment names. A reminder that was set for the old moment moves with it, as a
/// day moved by `schedule` keeps its time of day.
action set_time(t: Task, at: Option<Time>) uses time (
    label: "Set time",
    icon: .clock,
    group: "Due",
    settles: t.at,
) {
    let when = moved(at, at?.day(), t.due)
    if let old = t.at {
        if t.remind == .some(old) {
            t.remind = when
        }
    }
    t.at = when
    if t.due == .none {
        if let w = when {
            t.due = w.day()
        }
    }
}

/// Clears the due date and time but keeps any reminder.
action due_clear(t: Task) (label: "No date", group: "Due") {
    require t.due != .none "It has no date"
    t.at = .none
    t.due = .none
}

/// Rings a task's reminder when its moment comes, once for the whole workspace, window or not.
trigger ring(t: Task) at t.remind: remind(t)

/// Sets the moment whoever is doing a task is reminded of it. A reminder on a day after the task
/// is due moves the task to that day, its moment with it.
action remind_at(t: Task, when: Time) uses time (label: "Remind me", icon: .bell, group: "Remind") {
    if let d = t.due {
        if when.day() > d {
            t.at = moved(t.at, t.at?.day(), when.day())
            t.due = when.day()
        }
    }
    t.remind = when
}

/// Clears a task's reminder: it is not told of again.
action remind_clear(t: Task) uses time (label: "No reminder", icon: .bell_off, group: "Remind") {
    require t.remind != .none "It has no reminder"
    t.remind = .none
}

/// Tells whoever is doing a task, or the one who made it, what it is and when it is due: once,
/// and not of a task already closed. Choosing the notice opens the task.
action remind(t: Task) uses notify {
    t.remind = .none
    if closed(t.status) {
        return
    }
    let who: Option<Actor> = if let a = t.assignee { a } else if let made = created(t) { made.who }
    if let w = who {
        notify(
            to: w,
            title: t.title,
            body: if let d = t.due { "Due {d}" } else if let p = t.project { p.name } else { "" },
            opens: t,
        )
    }
}

/// Sets how much a task matters.
action set_priority_none(t: Task) (label: "No priority", icon: .flag, group: "Priority") {
    require t.priority != .none "It has no priority"
    t.priority = .none
}

/// Marks a task as low priority.
action set_priority_low(t: Task) (label: "Low", icon: .flag, group: "Priority") {
    require t.priority != .low "It is low already"
    t.priority = .low
}

/// Marks a task as medium priority.
action set_priority_medium(t: Task) (label: "Medium", icon: .flag, group: "Priority") {
    require t.priority != .medium "It is medium already"
    t.priority = .medium
}

/// Marks a task as high priority.
action set_priority_high(t: Task) (label: "High", icon: .flag, group: "Priority") {
    require t.priority != .high "It is high already"
    t.priority = .high
}

/// Marks a task as urgent.
action set_priority_urgent(t: Task) (label: "Urgent", icon: .triangle_alert, group: "Priority") {
    require t.priority != .urgent "It is urgent already"
    t.priority = .urgent
}

/// Sets the points a task is worth, or none.
action estimate(t: Task, points: Option<Int>) (label: "Estimate", icon: .gauge) {
    t.estimate = points
}

/// Files a task under a project the person picks.
action file(t: Task, p: Project) (
    label: "Project",
    icon: .folder,
    key: "Ctrl+Shift+M",
    group: "Move to project",
) {
    t.project = p
}

/// Removes the task from its project, keeping its schedule.
action unfile(t: Task) (
    label: "Remove from project",
    icon: .circle_minus,
    group: "Move to project",
) {
    require t.project != .none "This task has no project"
    t.project = .none
}

/// Gives a task to someone, or to nobody: a member of the workspace by their actor, or someone
/// the workspace keeps in touch with by their contact. Who gave it to an agent, and when, stay
/// on the task: the assignment is the change the agent's own turn is triggered by.
action assign(
    t: Task,
    who: Option<Actor> = .none,
    contact: Option<contacts.Contact> = .none,
) uses time, random (label: "Assign", icon: .user, settles: t.assignee) {
    require not (who != .none and contact != .none) "A task is a member's or a contact's, not both"
    require may_take(who, invoker) "{who?.name() ?? ""} is not in this workspace"
    require not (who?.kind() == .agent and assignment_full(t)) "The pieces in work already fill what this task lets work at once"
    require not (t.assignee == who and t.contact == contact) "It is theirs already"
    // The previous worker's unresolved clarification is addressed to that
    // exact run. Retain the receipt but never strand its replacement on it.
    if awaits_answer(t) {
        let w = work_of(t)
        let question = current_attempt(t)?.question
        let pending = w.waits.filter(x -> x.kind != .answer or question != x.what)
        let first = next_wait(pending)
        t.work = waiting_work(w, pending, now)
        t.waiting_for = first?.what ?? ""
        t.waiting_until = first?.until
        t.waiting_on = first?.event ?? ""
    }
    if let prior = t.attempts.last() {
        if prior.finished == .none {
            prior.stopped = .some(.lost_worker)
            prior.finished = .some(now)
        }
    }
    t.resume_after_run = .none
    t.assignee = who
    t.contact = contact
    let to_agent = if let w = who { w.kind() == .agent } else { false }
    t.assigned_by = if to_agent { .some(invoker) } else { .none }
    t.assigned_at = if to_agent { .some(now) } else { .none }
    if to_agent {
        t.assignment_generation = .some(random.id())
    }
}

/// Gives every chosen task to one person (or nobody), as one change.
action assign_many(chosen: List<Task>, who: Option<Actor>) uses time (
    label: "Assign",
    icon: .user,
    did: "assigned tasks",
) {
    require not chosen.is_empty() "Choose the tasks to assign"
    require may_take(who, invoker) "{who?.name() ?? ""} is not in this workspace"
    for t in chosen {
        if t.assignee != who or t.contact != .none { assign(t, who) }
    }
}

/// An agent must still be a workspace member when the assignment runs. The
/// picker can outlive a grant. For people, a host with no membership reading
/// (such as a preview) keeps accepting the names it was given.
fn in_workspace(who: Actor, me: Actor) -> Bool {
    if who.kind() == .agent {
        return workspace.members.people.contains(who)
    }
    who.kind() != .person
        or who == me
        or workspace.members.people.is_empty()
        or workspace.members.people.contains(who)
}

/// Whether a task may be given to `who` by `me`: naming nobody gives it to nobody, which is fine.
fn may_take(who: Option<Actor>, me: Actor) -> Bool {
    if let w = who { in_workspace(w, me) } else { true }
}

/// Links a task to another, with how they relate: the workspace's own link between two tasks,
/// which the page of the task it relates to draws too.
action relate(t: Task, other: Task, how: Text) (
    icon: .link,
    label: "Relate to…",
    did: "linked a task",
) {
    require t != other "A task does not relate to itself"
    require not t.related.any(r -> r.task == other and r.how == how) "They are related already"
    t.related.insert(Related(task: other, how: how))
}

/// Takes a relation off a task.
destructive action unrelate(t: Task, relation: Related) (icon: .x, label: "Remove relation") {
    require t.related.any(r -> r == relation) "It has no such relation"
    t.related.remove(relation)
}

/// Gives a task a label.
action label(t: Task, name: Text) (icon: .tag, label: "Label…", group: "Labels") {
    require not name.trim().is_empty() "Name the label"
    t.labels.add(name.trim())
}

/// Takes a label off a task.
action unlabel(t: Task, name: Text) (label: "Remove label", group: "Labels") {
    require t.labels.contains(name) "It has no such label"
    t.labels.remove(name)
}

/// Puts every chosen task under one label, as one change.
action label_many(chosen: List<Task>, name: Text) (
    icon: .tag,
    label: "Label…",
    did: "labelled tasks",
) {
    require not name.trim().is_empty() "Name the label"
    for t in chosen {
        t.labels.add(name.trim())
    }
}

/// Attaches a file to a task.
action attach(t: Task, file: File) (
    icon: .paperclip,
    label: "Attach file",
    did: "attached a file",
) {
    t.attachments = [t.attachments, [file]].flat_map(x -> x)
}

/// Takes an attachment off a task.
action detach(t: Task, attachment: File) (icon: .x, label: "Remove attachment") {
    t.attachments = t.attachments.filter(a -> a.name != attachment.name)
}

/// Opens the attachment `attachment` in the app that opens its kind: the file a task holds
/// reaches that app as the same content both read, never as a path neither has.
action open_attachment(t: Task, attachment: File) uses files (
    icon: .external_link,
    label: "Open attachment",
) {
    match File.open(attachment) {
        .ok => {}
        .err(_) => {}
    }
}

/// Imports files as tasks: one task for each file, under the project `p` when one is named, the
/// file attached to it. A file of the same name already carried by a task is not imported twice.
action import_files(files: List<File>, p: Option<Project> = .none) -> List<Task> (
    icon: .file_plus,
    label: "Import files",
    did: "imported files",
) {
    require not files.is_empty() "Choose the files to import"
    let made: List<Task> = []
    for file in files {
        let known = tasks.items.any(
            t -> t.attachments.any(a -> a.url == file.url or a.name == file.name),
        )
        if not known {
            tasks.numbers += 1
            let task = tasks.items.insert(Task(number: tasks.numbers, title: file.name, project: p))
            task.attachments = [task.attachments, [file]].flat_map(x -> x)
            made = [made, [task]].flat_map(x -> x)
        }
    }
    made
}

/// Starts a task's work on another tracker's issue: its origin, its page there and its number,
/// and a task of the same origin already here is that task, so importing it again makes none.
/// Names where a task imported here was first written: one origin per place it came from.
action add_origin(
    tasks: Tasks,
    author: Text,
    source: Text,
    handle: Text = "",
    url: Text = "",
    reference: Text = "",
    created: Option<Time> = .none,
    updated: Option<Time> = .none,
) -> Origin (icon: .link, label: "Add origin", did: "named where it came from") {
    tasks.origins.insert(
        Origin(
            author: author,
            handle: if handle == "" { .none } else { .some(handle) },
            source: source,
            url: if url == "" { .none } else { .some(url) },
            reference: if reference == "" { .none } else { .some(reference) },
            created: created,
            updated: updated,
        ),
    )
}

action import_issue(origin: Origin, title: Text, key: Text, status: Status = .backlog) -> Task (
    icon: .download,
    label: "Import issue",
    did: "imported an issue",
) {
    require not key.trim().is_empty() "An imported issue needs a key"
    if let found = tasks.items.find(
            t -> t.origin?.source == origin.source and t.origin?.reference == .some(key),
        ) {
        found
    } else {
        tasks.numbers += 1
        tasks.items.insert(
            Task(
                number: tasks.numbers,
                title: title,
                status: status,
                done: closed(status),
                origin: .some(origin),
                url: origin.url,
            ),
        )
    }
}

/// Writes a task's note in Notes: a note named like the task, holding what it remembers, made
/// from the task so it reads under it.
action write_note(t: Task) -> notes.Note (
    icon: .file_text,
    label: "Write its note",
    did: "wrote a note",
) {
    notes.new_note(notes.notebook, title: t.title, body: t.notes.markdown).made_from(t)
}

/// Puts a task on hold until what it waits for comes, or until `until` at the latest: whoever is
/// doing it goes on with it then, a person or an agent alike. `on` names the automation that ends
/// the wait early when it runs.
action wait(
    t: Task,
    what: Text,
    until: Option<Time> = .none,
    kind: WaitKind = .reply,
    on: Text = "",
) uses time (label: "Wait for…", icon: .hourglass, did: "put on hold", group: "Plan") {
    require not closed(t.status) "It is done already"
    require not what.trim().is_empty() "Say what it waits for"
    require to_come(until, now) "The wait ends in the past"
    let one = Wait(kind: kind, what: what.trim(), until: until, event: on)
    let w = work_of(t)
    let waits = [w.waits, [one]].flat_map(x -> x)
    t.work = waiting_work(w, waits, now)
    let first = next_wait(waits) ?? one
    t.waiting_for = first.what
    t.waiting_until = first.until
    t.waiting_on = first.event
    // A short piece can finish before its parent registers the wait.
    if kind == .pieces { settle_waits(t, pieces: true) }
}

/// Whether the moment `until` is still to come at `at`, or none was named.
fn to_come(until: Option<Time>, at: Time) -> Bool {
    if let u = until { u >= at } else { true }
}

/// The later of two moments, either of which may be missing.
fn latest(a: Option<Time>, b: Option<Time>) -> Option<Time> {
    if let x = a {
        if let y = b { if y > x { .some(y) } else { .some(x) } } else { .some(x) }
    } else { b }
}

/// The deadline belongs to the waits that remain. A finished piece can have been the last
/// deadline, or the only wait with a deadline at all.
fn waiting_work(w: Work, waits: List<Wait>, at: Time) -> Work {
    let until: Option<Time> = .none
    for pending in waits {
        until = latest(until, pending.until)
    }
    Work(
        folder: w.folder,
        note: w.note,
        waits: waits,
        until: until,
        since: w.since ?? at,
        budget_micros: w.budget_micros,
        budget_ms: w.budget_ms,
        budget_by: w.budget_by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions,
        session_since: w.session_since,
        lost: w.lost,
        stopped: w.stopped,
        resumed: w.resumed,
        pieces_at_once: w.pieces_at_once,
    )
}

/// The soonest dated wait drives the trigger. A wait without a deadline is never timed out.
fn next_wait(waits: List<Wait>) -> Option<Wait> {
    if let due = waits.filter(x -> x.until != .none).sort_by(.until).first() {
        .some(due)
    } else { waits.first() }
}

/// A timer settles only elapsed waits. Finishing all the pieces settles only waits for those
/// pieces. Neither starts a new turn if the task still has other obligations or is stopped.
agents action settle_waits(t: Task, pieces: Bool = false) uses time {
    if let w = t.work {
        if closed(t.status) or w.stopped != .none {
            return
        }
        if pieces and (not w.waits.any(x -> x.kind == .pieces) or not pieces_through(t)) {
            return
        }
        let at = now
        let left = if pieces {
            w.waits.filter(x -> x.kind != .pieces)
        } else {
            w.waits.filter(x -> if let deadline = x.until { deadline > at } else { true })
        }
        if left.len() == w.waits.len() {
            return
        }
        if let first = next_wait(left) {
            t.work = waiting_work(w, left, at)
            t.waiting_for = first.what
            t.waiting_until = first.until
            t.waiting_on = first.event
        } else {
            resume(t, if pieces { "the pieces are through" } else { "" })
        }
    }
}

/// Ends every wait a task is on: what it waited for came, which `cause` says in a few words, and
/// whoever is doing it goes on with it. It is also how a person starts its work over after its
/// sessions were lost too often: the losses no longer stand in a row, and a session may begin.
action resume(t: Task, cause: Text = "") uses time, random (
    label: "Stop waiting",
    icon: .play,
    did: "went on with",
    group: "Plan",
) {
    require not awaits_answer(t) "Answer this handoff's question to continue"
    require t.handoff == .none or t.work?.stopped == .none or assignment_requester(t) == invoker "Only the requester can restart this work"
    applies not closed(t.status) "It is done already"
    applies t.waiting_for != ""
        or t.waiting_until != .none
        or lost_too_often(t)
        or t.work?.stopped != .none "It waits for nothing, and none of its sessions was lost"
    if let w = t.work {
        t.work = resumed_work(w, cause, now, 0)
    }
    t.waiting_for = ""
    t.waiting_until = .none
    t.waiting_on = ""
    if t.assignee?.kind() == .agent {
        if let active = current_attempt(t) {
            if active.finished == .none {
                t.resume_after_run = active.run
                return
            }
        }
        t.resume_after_run = .none
        t.assignment_generation = .some(random.id())
    }
}

fn resumed_work(w: Work, cause: Text, at: Time, extra_seconds: Int) -> Work {
    Work(
        folder: w.folder,
        note: w.note,
        waits: [],
        until: .none,
        since: .none,
        budget_micros: w.budget_micros,
        budget_ms: if extra_seconds > 0 {
            .some(w.worked_ms + extra_seconds * 1000)
        } else { w.budget_ms },
        budget_by: w.budget_by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions,
        session_since: w.session_since,
        lost: 0,
        stopped: .none,
        resumed: .some(Resumed(cause: cause, at: at)),
        pieces_at_once: w.pieces_at_once,
    )
}

/// Advances the task's waits when their time comes, once for the whole workspace.
trigger wait_ends(t: Task) at t.waiting_until: settle_waits(t)

/// Sets where a task's working material is: the folder of its work, and the note its sessions
/// write.
action set_place(t: Task, folder: Text = "", note: Text = "") (
    label: "Working place",
    icon: .folder_open,
    did: "set the working place",
) {
    let w = work_of(t)
    t.work = Work(
        folder: folder,
        note: note,
        waits: w.waits,
        until: w.until,
        since: w.since,
        budget_micros: w.budget_micros,
        budget_ms: w.budget_ms,
        budget_by: w.budget_by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions,
        session_since: w.session_since,
        lost: w.lost,
        stopped: w.stopped,
        resumed: w.resumed,
        pieces_at_once: w.pieces_at_once,
    )
}

/// Sets what a task's work may spend and how long it may work, and whose budget it charges.
action set_budget(
    t: Task,
    micros: Option<Int> = .none,
    millis: Option<Int> = .none,
    by: BudgetBy = .person,
) (label: "Budget", icon: .gauge, did: "set a budget") {
    require t.handoff == .none or assignment_requester(t) == invoker "Only the requester can change this budget"
    let w = work_of(t)
    t.work = Work(
        folder: w.folder,
        note: w.note,
        waits: w.waits,
        until: w.until,
        since: w.since,
        budget_micros: micros,
        budget_ms: millis,
        budget_by: by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions,
        session_since: w.session_since,
        lost: w.lost,
        stopped: w.stopped,
        resumed: w.resumed,
        pieces_at_once: w.pieces_at_once,
    )
}

/// How many of a task's pieces may be in work at once.
action set_pieces_at_once(t: Task, pieces: Option<Int>) (
    label: "Pieces at once",
    icon: .git_branch,
    did: "set the pieces at once",
) {
    require t.handoff == .none or assignment_requester(t) == invoker "Only the requester can change this limit"
    let w = work_of(t)
    t.work = Work(
        folder: w.folder,
        note: w.note,
        waits: w.waits,
        until: w.until,
        since: w.since,
        budget_micros: w.budget_micros,
        budget_ms: w.budget_ms,
        budget_by: w.budget_by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions,
        session_since: w.session_since,
        lost: w.lost,
        stopped: w.stopped,
        resumed: w.resumed,
        pieces_at_once: pieces,
    )
}

/// A task's work as it stands, or as it starts when nothing worked it yet.
fn work_of(t: Task) -> Work {
    if let w = t.work { w } else { Work(waits: []) }
}

/// Says a session on a task began: counted, and its start kept for how long it works.
action session_began(t: Task) uses time (label: "Session began", did: "began work") {
    require t.handoff == .none and t.attempts.is_empty() "Take the current assignment first"
    require not closed(t.status) "It is done already"
    require not held_back(t) "The pieces in work already fill what this task lets work at once"
    require not time_used(t) "I stopped: the working time this task was given is used up. Give it more time to let me go on."
    require not money_used(t) "I stopped: this task's budget is spent. Raise it to let me go on."
    require not lost_too_often(t) "I stopped: my work on this was interrupted too often in a row. Tell me to go on and I start again from its notes."
    t.work = starting_work(work_of(t), now)
    t.status = .in_progress
    t.done = false
}

fn session_problem(t: Task) -> Text {
    if closed(t.status) {
        return "It is done already"
    }
    if held_back(t) {
        return "The pieces in work already fill what this task lets work at once"
    }
    if time_used(t) {
        return "I stopped: the working time this task was given is used up. Give it more time to let me go on."
    }
    if money_used(t) {
        return "I stopped: this task's budget is spent. Raise it to let me go on."
    }
    if lost_too_often(t) {
        return "I stopped: my work on this was interrupted too often in a row. Tell me to go on and I start again from its notes."
    }
    ""
}

fn starting_work(w: Work, at: Time) -> Work {
    Work(
        folder: w.folder,
        note: w.note,
        waits: w.waits,
        until: w.until,
        since: w.since,
        budget_micros: w.budget_micros,
        budget_ms: w.budget_ms,
        budget_by: w.budget_by,
        spent_micros: w.spent_micros,
        worked_ms: w.worked_ms,
        sessions: w.sessions + 1,
        session_since: .some(at),
        lost: w.lost,
        stopped: .none,
        resumed: .none,
        pieces_at_once: w.pieces_at_once,
    )
}

/// Says a session on a task ended: what it spent and how long it worked are added to the task.
action session_ended(t: Task, spent_micros: Int = 0, worked_ms: Int = 0) uses time (
    label: "Session ended",
    did: "ended work",
) {
    require t.handoff == .none and t.attempts.is_empty() "Finish the current assignment instead"
    require spent_micros >= 0 and worked_ms >= 0 "Usage must be nonnegative"
    let w = work_of(t)
    t.work = counted_work(w, spent_micros, worked_ms, w.stopped)
}

fn counted_work(w: Work, spent_micros: Int, worked_ms: Int, stopped: Option<Stopped>) -> Work {
    Work(
        folder: w.folder,
        note: w.note,
        waits: w.waits,
        until: w.until,
        since: w.since,
        budget_micros: w.budget_micros,
        budget_ms: w.budget_ms,
        budget_by: w.budget_by,
        spent_micros: w.spent_micros + spent_micros,
        worked_ms: w.worked_ms + worked_ms,
        sessions: w.sessions,
        session_since: .none,
        lost: if stopped == .none { 0 } else { w.lost + 1 },
        stopped: stopped,
        resumed: w.resumed,
        pieces_at_once: w.pieces_at_once,
    )
}

/// Says a task's work stopped, and why, in the words its person reads.
action stop(t: Task, why: StoppedWhy, words: Text = "") uses time (
    label: "Stop",
    icon: .square,
    did: "stopped work",
) {
    require not closed(t.status) "It is finished already"
    require not words.trim().is_empty() "Say why it stopped"
    t.resume_after_run = .none
    if let running = t.attempts.last() {
        if running.finished == .none {
            running.finished = .some(now)
            running.stopped = .some(why)
        }
    }
    t.work = counted_work(work_of(t), 0, 0, .some(Stopped(why: why, words: words, at: now)))
    if t.parent != .none {
        for p in tasks.items.ancestors(t, .parent) {
            if p.waiting_for != "" { settle_waits(p, pieces: true) }
        }
    }
}

/// Copies a task, with every task under it, just after the one it copies.
action duplicate(t: Task) -> Task (label: "Duplicate", icon: .copy, key: "Ctrl+Shift+D") {
    let under = tasks.items.descendants(t, .parent)
    tasks.numbers += 1
    let copy = tasks.items.insert(copied(t, t.parent))
    share_with(copy, t)
    if let last = last_below(tasks.items, t) {
        tasks.items.move(copy, after: last)
    } else { tasks.items.move(copy, after: t) }
    // Each copy hangs under the copy of the task it stands under, at the place it takes itself.
    for x in under {
        let under_copy = under.index_of(x.parent ?? t) ?? -1
        let at = tasks.items.descendants(copy, .parent).at(under_copy) ?? copy
        let below = last_below(tasks.items, at) ?? at
        tasks.numbers += 1
        let made = tasks.items.insert(copied(x, at))
        share_with(made, x)
        tasks.items.move(made, after: below)
    }
    copy
}

/// Deletes a task and its subtasks.
destructive action remove(t: Task) (label: "Delete", icon: .trash, key: "Delete") {
    for x in tasks.items.descendants(t, .parent) {
        tasks.items.remove(x)
    }
    tasks.items.remove(t)
}

/// Deletes every finished task and answers how many went: a finished branch goes whole, and a
/// done task with a step still open under it stays.
destructive action clear_done(tasks: Tasks) -> Int (
    icon: .circle_check,
    label: "Delete finished tasks",
) {
    require tasks.items.count(x -> closed(x.status)) > 0 "Nothing is finished yet"
    let every = tasks.items.filter(x -> true)
    let gone = every.filter(x -> finished(every, x))
    for x in gone {
        tasks.items.remove(x)
    }
    gone.len()
}

/// `t` as a task of its own under `parent`: what a copy of it says, without the tasks under it
/// and its labels and files, which the copy is given once it is made.
fn copied(t: Task, parent: Option<Task>) -> Task {
    let copy = Task(
        number: tasks.numbers,
        title: t.title,
        notes: t.notes,
        status: if t.work != .none and not closed(t.status) { .backlog } else { t.status },
        done: t.done,
        due: t.due,
        at: t.at,
        remind: t.remind,
        project: t.project,
        priority: t.priority,
        estimate: t.estimate,
        parent: parent,
        origin: t.origin,
        url: t.url,
    )
    copy
}

/// Gives the copy `to` what `from` holds in its set, its list and its collection: what only an
/// action may change.
action share_with(to: Task, from: Task) (did: "copied a task") {
    for l in from.labels {
        to.labels.add(l)
    }
    for a in from.attachments {
        to.attachments = [to.attachments, [a]].flat_map(x -> x)
    }
    for r in from.related {
        to.related.insert(r)
    }
}

/// The task that ends the run `t` begins: the last task under `t`, or `t` itself.
fn last_below(items: List<Task>, t: Task) -> Option<Task> {
    items.filter(x -> x == t or items.ancestors(x, .parent).any(a -> a == t)).last()
}

/// Whether `t` is finished: closed itself, and every task under it, read over the caller's list.
fn finished(items: List<Task>, t: Task) -> Bool {
    let under = items.descendants(t, .parent)
    if under.is_empty() { closed(t.status) } else { under.all(x -> closed(x.status)) }
}

/// Whether `t` stands in a list's Done tail: finished, and everything over it too.
fn folded(items: List<Task>, t: Task) -> Bool {
    finished(items, t) and items.ancestors(t, .parent).all(a -> finished(items, a))
}

/// How many of a task's subtasks are done ("1/3"), wherever they stand.
fn subtask_count(t: Task) -> Option<Text> {
    let mine = tasks.items.filter(x -> x.parent == t)
    if let total = mine.counted() {
        if not mine.is_empty() {
            "{mine.count(x -> closed(x.status))}/{total}"
        }
    }
}

/// When a task is due of its own: a subtask repeats no day its parent already says.
fn own_due(t: Task, under: Option<Task>) -> Option<Date> {
    if let p = under { if p.due != t.due { t.due } } else { t.due }
}

/// When a task was finished: when its status last changed, from the index, never its history.
fn finished_at(t: Task) -> Option<Time> {
    if let v = changed(t, .status) { if closed(t.status) { v.at } }
}

/// The day a task stands under in a place's list: its due day, or in Done the day it was finished.
fn task_day(t: Task, by_day: Bool, done_place: Bool) -> Option<Date> {
    if by_day { t.due } else if done_place { finished_at(t)?.day() }
}

/// How many wait somewhere, as a badge shows it: none while nothing waits, or before all is read.
fn waiting(count: Option<Int>) -> Option<Int> {
    if let n = count { if n > 0 { count } }
}

/// The place `key` names among the type's own filters.
fn place_named(every: List<Filter<Task>>, key: Text) -> Filter<Task> {
    every.find(f -> f.key == key) ?? Task.inbox
}

/// The places a window offers: what is assigned to me is one only where someone else may share it.
fn places(shared: Bool) -> List<Filter<Task>> {
    let every = filters(Task)
    let out = [
        place_named(every, "tasks"),
        place_named(every, "inbox"),
        place_named(every, "today"),
        place_named(every, "upcoming"),
        place_named(every, "todos"),
        place_named(every, "nobody_yet"),
        place_named(every, "agent_work"),
        place_named(every, "waiting"),
        place_named(every, "done"),
    ]
    if shared {
        [out, [place_named(every, "assigned_to_me")]].flat_map(x -> x)
    } else { out }
}

/// The places whose badge counts what waits in them: a place whose filter says how much it holds
/// counts it, and a place of days says nothing while nothing falls on them.
fn counted_places() -> List<Text> {
    ["tasks", "inbox", "today", "todos", "nobody_yet", "agent_work", "waiting", "assigned_to_me"]
}

/// The project the chosen place names, when it names one.
fn chosen_project(t: Tasks, chosen: Text) -> Option<Project> {
    t.projects.find(p -> chosen == "project:{p.name}")
}

/// The label the chosen place names, empty when it names none.
fn chosen_label(chosen: Text) -> Text {
    if chosen.starts_with("label:") { chosen.slice(6, chosen.len()) } else { "" }
}

/// The filter of the chosen place, or the day's when it names no place of its own.
fn chosen_filter(chosen: Text) -> Filter<Task> {
    let side = places(workspace.members.people.len() > 1)
    side.find(f -> f.key == chosen) ?? Task.today
}

/// The tasks a project holds: the ones filed under it, and the steps under those, which work
/// towards the same project without naming it.
fn project_items(t: Tasks, p: Project) -> List<Task> {
    t.items.filter(x -> x.project == p or t.items.ancestors(x, .parent).any(a -> a.project == p))
}

/// The tasks the chosen place holds: a project's, a label's, or the place's own filter's.
fn chosen_items(t: Tasks, chosen: Text) -> List<Task> {
    let label = chosen_label(chosen)
    if let p = chosen_project(t, chosen) {
        project_items(t, p)
    } else if label != "" {
        t.items.filter(x -> x.labels.contains(label))
    } else { t.items.matching(chosen_filter(chosen)) }
}

/// What the chosen place is called: the label's, the project's, or the place's own name.
fn chosen_title(t: Tasks, chosen: Text) -> Text {
    let label = chosen_label(chosen)
    if label != "" {
        label
    } else if let p = chosen_project(t, chosen) { p.name } else { chosen_filter(chosen).label }
}

/// The sidebar of a window that lists the tasks: the places the app offers, the projects above
/// them and the labels in use, each naming the key a press chooses through `pick`.
template view places_side(t: Tasks, chosen: State<Text>, clear: Option<Action> = .none) {
    let side = places(workspace.members.people.len() > 1)
    let counted = counted_places()
    ui.NavList(selected: chosen) {
        for f in side {
            let badge = if counted.any(k -> k == f.key) { waiting(t.items.matching(f).counted()) }
            ui.NavItem(f.key, f.label, icon: f.icon, count: badge) {
                // The row names the place it chooses and never reads it: it renders when what it
                // shows changes, not each time another place is chosen.
                on select: if let c = clear {
                    set(chosen, f.key).then(c)
                } else { set(chosen, f.key) }
            }
        }
        // A group that holds no project says so under its heading, where the add beside it
        // makes the first.
        ui.NavSection(
            "Projects",
            add: new_project(t),
            caption: if t.projects.is_empty() {
                .some("No projects or areas yet.")
            } else { .none },
        ) {
            for p in t.projects {
                ui.NavItem(
                    "project:{p.name}",
                    p.name,
                    icon: if p.kind == .area { .layers } else { .folder },
                ) {
                    on select: if let c = clear {
                        set(chosen, "project:{p.name}").then(c)
                    } else { set(chosen, "project:{p.name}") }
                }
            }
        }
        let labels = t.items.values(.labels)
        if not labels.is_empty() {
            ui.NavSection("Labels") {
                for l in labels {
                    ui.NavItem("label:{l}", l, icon: .tag) {
                        on select: if let c = clear {
                            set(chosen, "label:{l}").then(c)
                        } else { set(chosen, "label:{l}") }
                    }
                }
            }
        }
    }
}

/// The place a task stands in: its project's, or the first of `side` that holds it beside Tasks,
/// which holds every task and so says nothing of where one belongs; Tasks only when no other does.
fn place_of(side: List<Filter<Task>>, x: Task) -> Filter<Task> {
    if let p = x.project {
        Task.project(p)
    } else {
        side.find(f -> f.key != Task.tasks.key and tasks.items.matching(f).any(t -> t == x))
            ?? Task.tasks
    }
}

/// Keep the same day groups and Done section in a project opened
/// directly or chosen in the sidebar. Searches include finished matches.
fn list_order(found: List<Task>, done_place: Bool, folds: Bool) -> List<Task> {
    let ordered = found.sort_by(.due)
    if done_place {
        found.sort_by(x -> changed(x, .status)?.at, desc)
    } else if folds { ordered.sort_by(x -> folded(found, x)) } else { ordered }
}

fn column(items: List<Task>, status: Status) -> List<Task> {
    items.filter(x -> x.status == status)
}

/// The tasks window: every issue, its places, its projects and its labels.
view home(t: Tasks) {
    state chosen: Text = "today"
    state opened: Option<Task> = .none
    // What the bar's search holds: it narrows the chosen place's tasks.
    state searched: Text = ""
    // Keep the project selected in the window's sidebar when opened directly.
    on show(p: Project): set(chosen, "project:{p.name}")
        .then(set(opened, .none))
        .then(open(p, view: project_list))
    // A task the chosen place already lists opens where it stands, so a row chosen there does
    // not move the window; one the place does not list moves the window to the place that does.
    on show(x: Task): if chosen_items(root Tasks, chosen).contains(x) {
        set(opened, x)
    } else {
        set(
                chosen,
                if let p = x.project {
                    "project:{p.name}"
                } else {
                    place_of(places(workspace.members.people.len() > 1), x).key
                },
            )
            .then(set(opened, x))
    }
    let project = chosen_project(t, chosen)
    let label = chosen_label(chosen)
    let place = chosen_filter(chosen)
    let listed = chosen_items(t, chosen)
    let found = if searched.is_empty() { listed } else { listed.matching(searched) }
    // What the window shows beside the list: the open task while the chosen place still holds
    // it, and a task checked off while its row stands where it was (`shown_task`). A list that
    // does not hold the row leaves the page the one place the task's number stands.
    let showing = shown_task(opened, listed)
    // A place of days groups by day and a project's list folds finished work under its foot.
    // On phones a separate heading per day can double the list height.
    let by_day = if project != .none {
        not space.compact and searched.is_empty()
    } else {
        place.key == "today" or place.key == "upcoming"
    }
    let done_place = place.key == "done" and project == .none
    let folds = project != .none and searched.is_empty()
    let in_today = place.key == "today" and project == .none
    // Due soonest first, Done newest finished first, a project's list with finished work last.
    let shown = list_order(found, done_place, folds)
    let title = chosen_title(t, chosen)
    // What waits here, read from the index: the same cost at three tasks or three thousand.
    let open_count = found.count(x -> not closed(x.status))
    // Done is a log. A list of completed tasks is its normal reading,
    // and needs the whole scroll area even when the other places are empty.
    let all_done = not done_place and open_count == 0 and not found.is_empty()
    // The places whose badge counts what waits.
    let counted = counted_places()
    let header_count = if label == "" {
        if counted.any(k -> k == chosen) { waiting(found.counted()) }
    } else { found.counted() }
    let entry_placeholder = if label != "" {
        "New task labelled {label}"
    } else if let p = project {
        "New task in {p.name}"
    } else if in_today { "New task for today" } else { "New task" }
    // The places, the tasks of one, and the opened task beside them: the list is the window's
    // overview, so the open task's page stands in the content column and the list keeps its
    // place left of it, rather than the page growing out of the row under the list's foot.
    ui.NavShell(
        content_kind: .document,
        sidebar_title: "Tasks",
        overview_title: title,
        overview_count: header_count,
        title: if let x = showing { meta(x).title } else { title },
        content_key: if let x = showing { x.id() },
        actions: [new_task, clear_done],
    ) {
        on search(q: Text): set(searched, q)
        actions: {
            if let x = showing {
                ui.Button("Open as page", icon: .arrow_up_right, icon_only: true) {
                    on press: open(x, view: task_page)
                }
                ui.Button("Close details", icon: .panel_right, icon_only: true) {
                    on press: set(opened, .none)
                }
            }
        }
        sidebar: {
            // Choosing a place closes the task the window showed beside the list.
            places_side(t, chosen, .some(set(opened, .none)))
        }
        overview: {
            ui.Docked {
                foot: {
                    stack {
                        if all_done {
                            task_list(shown, by_day, done_place, folds, opened, project, showing)
                        }
                        if chosen == "upcoming" {
                            ui.Text(
                                "Upcoming shows open tasks due after today. Open tasks with no date and no project go to Inbox.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                        std.add_entry(
                            entry_placeholder,
                            new_task(
                                t,
                                p: project,
                                status: if let pr = project {
                                    .some(status_of(place.key))
                                } else { .none },
                                due: if in_today { today },
                            ),
                        )
                    }
                }
                if all_done {
                    ui.EmptyState(phrase("tilolang-all-done"), icon: .list_checks, inline: true)
                } else if shown.is_empty() and showing == .none {
                    let inbox = t.items.matching(Task.inbox)
                    if not searched.is_empty() {
                        ui.EmptyState(
                            "No matches in {title}",
                            message: "Try a different search or choose another list.",
                            icon: .search,
                        )
                    } else if t.items.is_empty() {
                        ui.EmptyState(
                            "No tasks yet",
                            message: "Type your first task below.",
                            icon: .list_checks,
                        )
                    } else if in_today and label == "" and not inbox.is_empty() {
                        // Open the task in its Inbox so Back returns to the list.
                        ui.Scroll(fill_height: true) {
                            page {
                                stack {
                                    ui.EmptyState(
                                        "Nothing planned for today",
                                        icon: .calendar,
                                        inline: true,
                                    )
                                    ui.Card(
                                        title: "Inbox",
                                        icon: .inbox,
                                        count: inbox.count(),
                                        compact: true,
                                    ) {
                                        for x in inbox.sort_by(.number, desc).take(3) {
                                            ui.ListRow(
                                                x.title,
                                                item: x,
                                                wrap_title: true,
                                                bind: x.done,
                                                secondary: row_facts(x, .none, true),
                                                motion: .brisk,
                                            ) {
                                                on check: check(x)
                                                trailing: {
                                                    ui.Button(
                                                        "Add to Today",
                                                        icon: .calendar_plus,
                                                        icon_only: space.width < 28.0,
                                                        role: .plain,
                                                        description: "Make this task due today",
                                                    ) {
                                                        on press: due_today(x)
                                                    }
                                                }
                                                on activate: set(chosen, "inbox")
                                                    .then(
                                                        set(opened, .some(x)),
                                                    )
                                            }
                                        }
                                        ui.Button("Open inbox", icon: .arrow_right, role: .plain) {
                                            on press: set(chosen, "inbox").then(set(opened, .none))
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        let empty_title = if project != .none {
                            std.say("No tasks in {title}")
                        } else if label != "" {
                            std.say("No tasks with this label")
                        } else if in_today {
                            std.say("Nothing planned for today")
                        } else if chosen == "inbox" {
                            std.say("Your inbox is empty")
                        } else if chosen == "done" {
                            std.say("No completed tasks yet")
                        } else if chosen == "upcoming" {
                            std.say("No upcoming tasks")
                        } else { std.say("No tasks in this list") }
                        ui.EmptyState(
                            empty_title,
                            icon: if project != .none {
                                .folder
                            } else if label != "" { .tag } else { place.icon },
                            action: "View all tasks",
                        ) {
                            on act: set(chosen, "tasks").then(set(opened, .none))
                        }
                    }
                } else {
                    task_list(shown, by_day, done_place, folds, opened, project, showing)
                }
            }
        }
        content: {
            // Nothing open: the list stands alone, as a window with one column does. An empty
            // Tasks keeps its list too, never folding into one state: the entry at the list's
            // foot is where the first task is typed, and what New task brings the keyboard to.
            if let x = showing {
                task_page_beside(x)
            }
        }
    }
}

/// The task a window shows beside its list: the open one while the chosen place still holds it.
fn shown_task(opened: Option<Task>, listed: List<Task>) -> Option<Task> {
    if let x = opened {
        // A task the person checked off leaves the place while its row stands where it was:
        // its page stays beside the list, showing it checked, until they leave the place or
        // the list says the row is gone.
        if listed.contains(x) or closed(x.status) { .some(x) } else { .none }
    } else { .none }
}

/// The column a place's new tasks start in.
fn status_of(key: Text) -> Status {
    if key == "done" {
        .done
    } else if key == "todos" { .todo } else if key == "waiting" { .backlog } else { .backlog }
}

/// Every task on a board of its own, by the column it stands in: the workspace's board, narrowed
/// by the place its sidebar chooses, as the list is.
view board(t: Tasks) {
    state chosen: Text = "tasks"
    // What the bar's search holds: it narrows the chosen place's cards.
    state searched: Text = ""
    let project = chosen_project(t, chosen)
    let listed = chosen_items(t, chosen)
    let found = if searched.is_empty() { listed } else { listed.matching(searched) }
    ui.NavShell(
        content_kind: .page,
        sidebar_title: "Tasks",
        title: chosen_title(t, chosen),
        actions: [new_task, clear_done],
    ) {
        on search(q: Text): set(searched, q)
        sidebar: {
            places_side(t, chosen)
        }
        content: {
            ui.Docked {
                foot: {
                    if chosen == "upcoming" {
                        ui.Text(
                            "Upcoming shows open tasks due after today. Open tasks with no date and no project go to Inbox.",
                            role: .caption,
                            secondary: true,
                        )
                    }
                }
                task_columns(t, found, project, "Tasks", chosen == "today", searched != "")
            }
        }
    }
}

/// What was said in the workspace, by task: the tasks of the chosen place something was said
/// about, the one said about last first, each opening its task.
view threads(t: Tasks) {
    state chosen: Text = "tasks"
    // What the bar's search holds: it narrows the chosen place's tasks.
    state searched: Text = ""
    let listed = chosen_items(t, chosen)
    let found = if searched.is_empty() { listed } else { listed.matching(searched) }
    let spoken = commented(found)
    ui.NavShell(
        content_kind: .list,
        sidebar_title: "Tasks",
        title: chosen_title(t, chosen),
        count: spoken.counted(),
        actions: [new_task, clear_done],
    ) {
        on search(q: Text): set(searched, q)
        sidebar: {
            places_side(t, chosen)
        }
        content: {
            if spoken.is_empty() {
                ui.EmptyState(
                    "Nothing said yet",
                    message: "Comment on a task, and its conversation stands here.",
                    icon: .message_square,
                )
            } else {
                ui.Scroll(fill_height: true) {
                    page {
                        stack(gap: .tight) {
                            for c in spoken {
                                thread_item(c)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The remark said about each task of `listing` most recently, the one said about last first:
/// what the threads window lists, one row a task, read in a single pass over what was said.
fn commented(listing: List<Task>) -> List<discussion.Comment> {
    let out: List<discussion.Comment> = []
    for c in discussion.comments.items {
        if let about = created(c)?.from {
            if [about].of(Task).any(x -> listing.contains(x)) {
                // A later remark about a task takes that task's place at the top.
                out = [[c], out.filter(x -> created(x)?.from != about)].flat_map(x -> x)
            }
        }
    }
    out
}

/// One task with a conversation: what it is called, who said the latest of it, and what they
/// said. Pressing it opens the task.
view thread_item(c: discussion.Comment) {
    let about = created(c)?.from
    let said = meta(c).title
    let words = if let who = created(c)?.who {
        "{who.name() ?? phrase("tilolang-unnamed-member")}: {said}"
    } else { said }
    ui.ListRow(
        if let a = about { meta(a).title } else { said },
        item: about,
        secondary: words,
        icon: .message_square,
    )
}

/// What there is to do, on its own as a place shows it: the open tasks, due soonest first and
/// grouped by day, each opening where it stands.
view to_do(t: Tasks) {
    state opened: Option<Task> = .none
    // The window shows the task beside its list: its row stands chosen and its page opens.
    on show(x: Task): set(opened, x).then(open(x, view: task_page))
    let open = t.items.filter(x -> not closed(x.status)).sort_by(.due)
    ui.Docked {
        foot: {
            stack {
                std.add_entry("New task", new_task(t))
            }
        }
        if open.is_empty() {
            ui.EmptyState("Nothing to do", icon: .list_checks)
        } else {
            task_list(open, true, false, false, opened, .none, opened)
        }
    }
}

/// The tasks of a place as a list, branches nested under their tasks, finished work under the foot.
view task_list(
    items: List<Task>,
    by_day: Bool,
    done_place: Bool,
    folds: Bool,
    opened: State<Option<Task>>,
    project: Option<Project>,
    page: Option<Task>,
) {
    std.list(
        items,
        opened,
        tree: true,
        ungrouped: if by_day { phrase("tilolang-no-date") },
        tail_title: if folds { phrase("tilolang-done") },
    ) { (x, at) ->
        let heading = task_day(x, by_day, done_place)
        let tail = folds and folded(items, x)
        let above = if let p = items.previous(x) {
            if task_day(p, by_day, done_place) == heading and (folds and folded(items, p)) == tail {
                p
            }
        }
        task_item(
            x,
            at,
            project,
            heading,
            done_place,
            tail,
            above,
            subtask_count(x),
            page == .some(x),
        )
    }
}

/// One task as a row of a list, and the document that opens into it where it stands.
view task_item(
    t: Task,
    at: Option<Actor>,
    project: Option<Project>,
    group: Option<Date>,
    group_done: Bool,
    tail: Bool,
    above: Option<Task>,
    progress: Option<Text>,
    beside: Bool,
) {
    ui.ListItem(
        item: t,
        presence: at,
        group: group,
        group_done: group_done,
        done: t.done,
        tail: tail,
        above: above,
        parent: t.parent,
        parent_title: t.parent?.title,
        progress: progress,
        actions: [
            check(primary: true),
            schedule(group: "Plan"),
            due_today(group: "Plan"),
            due_tomorrow(group: "Plan"),
            due_next_week(group: "Plan"),
            due_clear(group: "Plan"),
            set_time(group: "Plan"),
            remind_at(group: "Plan"),
            remind_clear(group: "Plan"),
            set_priority_none(group: "Priority"),
            set_priority_low(group: "Priority"),
            set_priority_medium(group: "Priority"),
            set_priority_high(group: "Priority"),
            set_priority_urgent(group: "Priority"),
            assign(group: "People"),
            file(group: "Move"),
            unfile(group: "Move"),
            indent(group: "Move"),
            outdent(group: "Move"),
            add_subtask(group: "More"),
            duplicate(group: "More"),
            label(group: "More"),
            wait(group: "More"),
            resume(group: "More"),
            remove(group: "More"),
        ],
    ) {
        // The row leaves out the project the window is of, and the day its group is headed by.
        // It opens no page of its own: the task's page is the window's content column, beside
        // the list the row stands in, so the list never continues under it.
        task_row_body(t, project, group != .none, t.parent, false, group_done, beside)
        menu: {
            ui.MenuItem("Open as page", icon: .arrow_up_right) {
                on choose: open(t, view: task_page)
            }
        }
    }
}

/// A project's window: its tasks, with the entry that adds to them at their foot.
view project_list(p: Project) {
    state opened: Option<Task> = .none
    // The window shows the task beside its list: its row stands chosen and its page opens.
    on show(x: Task): set(opened, x).then(open(x, view: task_page))
    state searched: Text = ""
    let listed = project_items(tasks, p)
    let found = if searched.is_empty() { listed } else { listed.matching(searched) }
    let folds = searched.is_empty()
    ui.NavShell(content_kind: .list, title: p.name, count: found.counted()) {
        on search(q: Text): set(searched, q)
        content: {
            ui.Docked {
                foot: {
                    row(gap: .related, align: .center) {
                        stack(fill) {
                            std.add_entry("New task in {p.name}", add_to(p))
                        }
                        if not listed.is_empty() {
                            stack(fill: 0) {
                                task_progress(p.name, listed, show_title: false)
                            }
                        }
                    }
                }
                if found.is_empty() {
                    if searched.is_empty() {
                        ui.EmptyState("No tasks yet", icon: .folder)
                    } else {
                        ui.EmptyState("No matching tasks", icon: .search)
                    }
                } else {
                    task_list(
                        list_order(found, false, folds),
                        not space.compact and folds,
                        false,
                        folds,
                        opened,
                        .some(p),
                        opened,
                    )
                }
            }
        }
    }
}

/// A project's board uses the window's search, like the board of all tasks.
view project_board(p: Project) {
    state searched: Text = ""
    let listed = project_items(tasks, p)
    let found = if searched.is_empty() { listed } else { listed.matching(searched) }
    ui.NavShell(content_kind: .page, title: p.name) {
        on search(q: Text): set(searched, q)
        content: {
            task_columns(tasks, found, .some(p), p.name, false, searched != "")
        }
    }
}

/// Hide empty columns during a search so the first matching card is in
/// view even on a phone. The full board keeps every drop destination.
template view task_columns(
    t: Tasks,
    found: List<Task>,
    project: Option<Project>,
    title: Text,
    today_only: Bool,
    searching: Bool,
) {
    // Steps live on their parent unless the step itself matches a search.
    let visible = if searching { found } else { found.filter(x -> x.parent == .none) }
    if searching and found.is_empty() {
        ui.EmptyState("No matching tasks", icon: .search)
    } else {
        ui.Scroll(across: true, fill_height: true) {
            ui.Board(name: title) {
                for s in cases(Status) {
                    let cards = column(visible, s)
                    let name = s.label()
                    if not searching or not cards.is_empty() {
                        ui.BoardList(title: name, count: cards.counted()) {
                            on drop(moved: Task, at: Int): place_card(moved, s, at, visible)
                            foot: {
                                if let p = project {
                                    std.add_entry(
                                        "New task in “{name}”",
                                        add_to(p, status: .some(s)),
                                    )
                                } else {
                                    std.add_entry(
                                        "New task in “{name}”",
                                        new_task(t, status: .some(s), due: if today_only { today }),
                                    )
                                }
                            }
                            for x in cards {
                                task_card(x, project)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A task on a board: its row, opening in a window of its own, with its column moves in its menu.
view task_card(t: Task, p: Option<Project>) {
    ui.BoardCard(
        t,
        actions: [
            check(primary: true),
            schedule(group: "Plan"),
            due_today(group: "Plan"),
            due_tomorrow(group: "Plan"),
            due_clear(group: "Plan"),
            set_priority_low(group: "Priority"),
            set_priority_medium(group: "Priority"),
            set_priority_high(group: "Priority"),
            set_priority_urgent(group: "Priority"),
            set_priority_none(group: "Priority"),
            assign(group: "People"),
            add_subtask(group: "More"),
            duplicate(group: "More"),
            label(group: "More"),
            remove(group: "More"),
        ],
    ) {
        on activate: open(t)
        menu: {
            for s in cases(Status) {
                if t.status != s {
                    ui.MenuItem("Move to “{s.label()}”", icon: .arrow_right) {
                        on choose: set_status(t, s, 0)
                    }
                }
            }
        }
        task_row(t, p, false, .none, true, false)
    }
}

/// Clearing the day leaves a preferred time for rescheduling. Only dated tasks show it.
fn scheduled_clock(t: Task) -> Option<Text> {
    if t.due != .none { if let at = t.at { .some(at.clock()) } }
}

/// Keep the time visible even in a group whose heading already names the day.
fn row_facts(t: Task, project: Option<Project>, card: Bool) -> Option<Text> {
    let labels = if card { t.labels.sort_by(l -> l).join(" · ") } else { "" }
    let details = if let place = placed(t, project) {
        if labels == "" { place } else { "{place} · {labels}" }
    } else { labels }
    if let clock = scheduled_clock(t) {
        .some(if details == "" { clock } else { "{clock} · {details}" })
    } else if details != "" { .some(details) }
}

/// One task as a row, leaving out what the window and the row over it already say: the project
/// the window is of (`none` for a place that gathers the tasks of every project), and the day
/// the row's group is headed by.
/// Where a row says the task stands: the project it is in, when that is not the window's, and
/// who it is a contact's.
fn placed(t: Task, project: Option<Project>) -> Option<Text> {
    let place = if t.project != project { t.project?.name }
    if let c = t.contact {
        .some(if let p = place { "{p} · {c.name}" } else { c.name })
    } else { place }
}

/// A task's number stands beside where it stands in its work, in the row's facts, as `#12` names
/// it: a row is known, found and quoted by what it says first, and its number is one of its facts.
/// A list row says where the task stands in its work, and a card, whose column says that, how far
/// its steps are and its labels.
view task_row(
    t: Task,
    project: Option<Project>,
    day: Bool,
    under: Option<Task>,
    card: Bool,
    beside: Bool,
) {
    task_row_body(t, project, day, under, card, false, beside)
}

view task_row_body(
    t: Task,
    project: Option<Project>,
    day: Bool,
    under: Option<Task>,
    card: Bool,
    history: Bool,
    beside: Bool,
) {
    let due: Option<Date> = if day { .none } else { own_due(t, under) }
    let standing = if card {
        subtask_count(t) ?? ""
    } else if t.status == .backlog or history and t.status == .done { "" } else { t.status.label() }
    // A row says its task's number, but never beside the page that says it too: `#12` stands
    // once, in the page while the page is open and in the row while it is not.
    let value = if beside {
        standing
    } else if standing == "" { "#{t.number}" } else { "#{t.number} · {standing}" }
    row(
        t.title,
        checkbox: t.done,
        check: check(t),
        secondary: row_facts(t, project, card),
        value: value,
        note: proposal_note(t),
        meta: due,
        mark: t.priority,
        avatar: t.assignee,
    )
}

/// A task as the system shows it on a surface of its own — a result, a notice — with every fact.
view task_summary(t: Task) {
    row(
        t.title,
        checkbox: t.done,
        check: check(t),
        secondary: row_facts(t, .none, false),
        meta: t.due,
        mark: t.priority,
        avatar: t.assignee,
    )
}

/// One task in an outline, counting done subtasks while folded, naming only what differs.
view task_outline_row(t: Task, project: Option<Project>, under: Option<Task>) {
    ui.TreeViewRow(
        checkbox: t.done,
        icon: if t.done {
            Priority.none.icon()
        } else if t.status == .backlog { t.priority.icon() } else { t.status.icon() },
        secondary: if t.project != project { t.project?.name },
        trailing: own_due(t, under),
    )
}

/// Show progress against the whole group, even when only a few rows are visible.
template view task_progress(title: Text, items: List<Task>, show_title: Bool = true) {
    row(gap: .tight, align: .center) {
        if show_title {
            ui.Text(title, role: .heading, fill)
        }
        if let total = items.counted() {
            if total > 0 {
                let completed = items.count(x -> closed(x.status))
                ui.ProgressRing(
                    completed.to_float() / total.to_float(),
                    size: .small,
                    caption: title,
                )
                text("{completed}/{total}", role: .caption, secondary: true)
            }
        }
    }
}

/// A task as a page of its own, outside the list it stands in.
view task_page(t: Task) {
    std.document(t) {
        task_body(t)
    }
}

/// A task's page where it stands in a window that lists its tasks: the window's content column,
/// beside the list while the shell stands them together. The number is the page's to say: the row
/// of the task it shows leaves it out, wherever the two stand.
view task_page_beside(t: Task) {
    std.document_page {
        task_body(t)
    }
}

template view task_time(t: Task) {
    if let clock = scheduled_clock(t) {
        ui.Button(clock, icon: .clock, size: .small, role: .bar) {
            on press: set_time(t)
        }
    }
}

/// A task where it stands: opened in the list it is an item of, or as a page of its own. Its
/// number stands here, and a row beside the page leaves it out: one place says it, at every width.
template view task_body(t: Task) {
    // The task's head — what it is and what was written of it — and the groups under it: the
    // page's own blocks, a group gutter apart.
    stack(gap: .group) {
        stack(gap: .related) {
            row(gap: .related, align: .center) {
                ui.Checkbox(bind: t.done) {
                    on check: check(t)
                }
                ui.TextInput(bind: t.title, placeholder: "Enter task title", title: true, fill: 1.0)
            }
            // What came before it in another tracker, and where it is read there: the number it
            // has here stands in the facts beside these, so a narrow page keeps its line whole.
            let from = if let o = t.origin {
                if let r = o.reference { "From {o.source} {r}" } else { "From {o.source}" }
            } else { "" }
            if from != "" or t.url != .none {
                row(gap: .related, align: .center, wrap: true) {
                    if from != "" {
                        ui.Text(from, secondary: true)
                    }
                    if let u = t.url {
                        ui.Link(u, label: u)
                    }
                }
            }
            if t.waiting_for != "" and not closed(t.status) {
                row(gap: .related, align: .center) {
                    ui.Icon(.hourglass, size: .small)
                    ui.Text(
                        if let u = t.waiting_until {
                            "Waiting for {t.waiting_for}, until {u}"
                        } else { "Waiting for {t.waiting_for}" },
                        secondary: true,
                    )
                    ui.Button("Stop waiting", icon: .play) {
                        on press: resume(t, "")
                    }
                }
            }
            if not t.labels.is_empty() {
                row(gap: .related, wrap: true) {
                    for l in t.labels {
                        ui.Chip(l) {
                            on remove: unlabel(t, l)
                        }
                    }
                }
            }
            if not t.attachments.is_empty() {
                row(gap: .related, wrap: true) {
                    for a in t.attachments {
                        // Opening an attachment is the platform's: the chip hands the file to the
                        // app that opens its kind, and offers taking it off the task beside that.
                        ui.Chip(a.name, icon: .paperclip) {
                            on press: open_attachment(t, a)
                            on remove: detach(t, a)
                        }
                    }
                }
            }
            if let c = t.contact {
                row(gap: .related, align: .center) {
                    ui.Avatar(name: c.name)
                    ui.Text(c.name)
                    ui.Button("Nobody", icon: .user_minus) {
                        on press: assign(t, .none)
                    }
                }
            }
            stack(lead: 1) {
                std.origin(t)
                ui.BlockEditor(bind: t.notes, placeholder: "Add notes")
            }
        }
        std.body() {
            std.suggestions(t)
            // On a phone, keep the time beside the secondary controls
            // instead of wrapping it onto a line of its own. Only empty
            // controls can lose their text. Assigned values stay visible.
            let narrow = space.width < 28.0
            let time_below = space.width < 24.0 and scheduled_clock(t) != .none
            stack(gap: .tight) {
                facts(t) {
                    if not time_below {
                        task_time(t)
                    }
                }
                row(gap: .tight, align: .center, wrap: true) {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Text("#{t.number}", role: .caption, secondary: true)
                        if time_below {
                            task_time(t)
                        }
                        ui.MenuButton(
                            t.project?.name ?? "Project",
                            icon: .folder,
                            icon_only: time_below and t.project == .none,
                            size: .small,
                            role: .bar,
                        ) {
                            ui.MenuItem(
                                "No project",
                                icon: .circle_minus,
                                checked: t.project == .none,
                                disabled: t.project == .none,
                            ) {
                                on choose: unfile(t)
                            }
                            for p in tasks.projects {
                                ui.MenuItem(p.name, icon: .folder, checked: t.project == p) {
                                    on choose: file(t, p)
                                }
                            }
                        }
                    }
                    ui.MenuButton(
                        if let e = t.estimate { "{e} points" } else { "Estimate" },
                        icon: .gauge,
                        icon_only: narrow and t.estimate == .none,
                        size: .small,
                        role: .bar,
                    ) {
                        for n in [1, 2, 3, 5, 8, 13] {
                            ui.MenuItem("{n}", checked: t.estimate == .some(n)) {
                                on choose: estimate(t, .some(n))
                            }
                        }
                        ui.MenuItem("No estimate", checked: t.estimate == .none) {
                            on choose: estimate(t, .none)
                        }
                    }
                    ui.MenuButton(
                        if t.remind == .none { "Remind" } else { "Reminder set" },
                        icon: .bell,
                        icon_only: narrow and t.remind == .none,
                        size: .small,
                        role: .bar,
                    ) {
                        ui.MenuItem("Remind me…", icon: .bell) {
                            on choose: remind_at(t)
                        }
                        ui.MenuItem(
                            "No reminder",
                            icon: .bell_off,
                            checked: t.remind == .none,
                            disabled: t.remind == .none,
                        ) {
                            on choose: remind_clear(t)
                        }
                    }
                }
            }
            if not t.related.is_empty() {
                section("Related") {
                    for r in t.related {
                        ui.ListRow(r.task.title, item: r.task, secondary: r.how, icon: .link)
                    }
                }
            }
            if let w = t.work {
                section("Work") {
                    if w.folder != "" or w.note != "" {
                        row(gap: .related) {
                            if w.folder != "" {
                                ui.Text(w.folder, secondary: true)
                            }
                            if w.note != "" {
                                ui.Text(w.note, secondary: true)
                            }
                        }
                    }
                    let minutes = w.worked_ms / 60000
                    row(gap: .related, wrap: true) {
                        ui.Text("{w.sessions} sessions, {minutes} min", secondary: true)
                        if let budget = w.budget_micros {
                            ui.Text("of {budget} budget", secondary: true)
                        }
                    }
                    for wait in w.waits {
                        ui.Text(
                            if let u = wait.until {
                                "Waiting for {wait.what}, until {u}"
                            } else { "Waiting for {wait.what}" },
                            secondary: true,
                        )
                    }
                    if let s = w.stopped {
                        // Why the work stopped is the line its person reads; the case it was
                        // stopped by stands as the line's glyph.
                        row(gap: .related, align: .center) {
                            ui.Icon(s.why.icon(), size: .small)
                            ui.Text(s.words, secondary: true)
                        }
                    }
                }
            }
            stack(gap: .related) {
                let direct = tasks.items.filter(x -> x.parent == t)
                if not direct.is_empty() {
                    let kids = tasks.items.descendants(t, .parent)
                    task_progress("Subtasks", direct)
                    std.outline(
                        "Subtasks",
                        kids,
                        x -> x.parent,
                        x -> x.title,
                        "No subtasks yet",
                        (moved, parent, before) -> move_to(moved, parent, before),
                        x -> check(x),
                        progress: x -> subtask_count(x),
                        fill: false,
                    ) { (x, under) ->
                        task_outline_row(x, t.project, under)
                    }
                }
                // A subtask is a task from its first character: the entry makes one with what
                // was typed, so it is a resource at once and another member sees it.
                ui.TextInput(placeholder: "Add a subtask", placeholder_icon: .plus) {
                    on begin(text: Text): add_subtask(t, text) binds .title
                    on blur: remove_empty_step(t)
                }
            }
            std.after_body {
                std.linked(t, without: discussion.said_about(t))
                discussion.thread(t)
            }
        }
    }
}

/// A project's page: what it is, who is involved in it, its tasks and its documents.
view project_page(p: Project) {
    state whom: Text
    state doing: Text
    state limit: Int = 5
    let working = project_items(tasks, p)
    std.page(p) {
        content: {
            stack(gap: .related) {
                // Whether it is a project or an area is the field's own chip, and what the one
                // the project is says of the work it holds.
                facts(p)
                ui.Text(
                    if p.kind == .area {
                        "Tasks, documents and people, for as long as it goes on."
                    } else {
                        "Tasks, documents and people, until it is done."
                    },
                    secondary: true,
                )
                ui.BlockEditor(bind: p.notes, placeholder: "Add description")
            }
            // Keep the preview stable while a checkbox changes. The full project
            // list owns the tree and navigation through longer projects.
            stack(gap: .related) {
                task_progress("Tasks", working)
                if working.is_empty() {
                    ui.Text("Nothing works towards this yet.", secondary: true)
                } else {
                    stack(gap: .tight) {
                        for x in working.sort_by(.number).take(limit) {
                            ui.ListRow(
                                x.title,
                                item: x,
                                wrap_title: true,
                                bind: x.done,
                                secondary: x.status.label(),
                                meta: if let date = x.due { "{date}" },
                                value: "#{x.number}",
                                motion: .brisk,
                            ) {
                                on check: check(x)
                                on activate: open(x, view: task_page)
                            }
                        }
                        if working.count() > limit {
                            ui.Button("Show more tasks", icon: .chevron_down, role: .plain) {
                                on press: set(limit, limit + 10)
                            }
                        } else if limit > 5 {
                            ui.Button("Show fewer tasks", icon: .chevron_up, role: .plain) {
                                on press: set(limit, 5)
                            }
                        }
                    }
                }
            }
            section("People") {
                for person in p.people {
                    row(gap: .related, align: .center) {
                        ui.Avatar(name: person.name)
                        ui.Text(person.name)
                        ui.Text(person.role, secondary: true)
                        ui.Button("Remove", icon: .user_minus) {
                            on press: remove_person(p, person)
                        }
                    }
                }
                if p.people.is_empty() {
                    ui.Text("Nobody yet.", secondary: true)
                }
                // Someone is involved by name and by what they do there: the role is read as it
                // stands when they are added, and both fields clear for the next person.
                row(gap: .related, wrap: true) {
                    ui.TextInput(bind: whom, placeholder: "Add someone", fill, min: 12rem) {
                        on submit: involve(p, whom, doing).then(set(whom, "")).then(set(doing, ""))
                    }
                    row(fill, min: 12rem, gap: .related) {
                        ui.TextInput(bind: doing, placeholder: "Enter role", fill: 1.0) {
                            on submit: involve(p, whom, doing)
                                .then(set(whom, ""))
                                .then(set(doing, ""))
                        }
                        ui.Button("Add", icon: .plus) {
                            on press: involve(p, whom, doing)
                                .then(set(whom, ""))
                                .then(set(doing, ""))
                        }
                    }
                }
            }
            section("Documents") {
                let documents = documents_of(working)
                if documents.is_empty() {
                    ui.Text("No documents yet.", secondary: true)
                } else {
                    stack(gap: .tight) {
                        for d in documents {
                            std.linked_row(d)
                        }
                    }
                }
            }
            std.linked(p)
            std.history(p)
        }
    }
}

/// What names the tasks working towards a project, each once: the documents that go with the
/// work, read from the workspace's own links rather than a copy kept beside them.
fn documents_of(working: List<Task>) -> List<host.Resource> {
    let out: List<host.Resource> = []
    for x in working {
        for l in linked(x) {
            if l.how == .mention and not out.contains(l.of) {
                out = out + [l.of]
            }
        }
    }
    out
}
