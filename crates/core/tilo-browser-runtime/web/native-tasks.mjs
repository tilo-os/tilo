// TiloLive names the tracker by its former issues chain. Keep that address at
// the edge of the page only. Reads and writes are the signed-in person's calls
// to the workspace's Tasks and Discussion packages.
import {rootId, typedAction} from './native-actions.mjs';

const TASKS = 'so.tilo.tasks';
const DISCUSSION = 'so.tilo.lang.discussion';
const ISSUES = 'chain:derived:issues@derived:default@tab:0000000000000000';
const ITEM = 'tasks.issues/issues/';
const TASK = 'tl.so.tilo.tasks.Task';
const STATUS = new Set(['backlog', 'todo', 'in_progress', 'in_review', 'done', 'cancelled']);
const PHASE = new Set(['offered', 'working', 'waiting', 'needs_answer', 'in_review', 'stopped', 'done', 'cancelled']);
const failure = (code, message) => Object.assign(new Error(message), {code});
const invalid = () => failure('invalid_argument', 'This request does not identify a task in this workspace.');
const unavailable = () => failure('unavailable', 'Tasks did not return the requested work. Refresh the task list.');
const text = value => typeof value === 'string' && value.trim().length > 0;
const variant = value => value?.variant ?? value;
const millis = value => typeof value === 'string' && Number.isFinite(Date.parse(value)) ? Date.parse(value) : null;
const excerpt = value => value?.truncated === true && text(value.text) ? value.text + '…' : value;

function agentOf(assignee, person) {
  const id = typeof assignee === 'string' && /^agent:([A-Za-z0-9._-]{1,128})$/.exec(assignee)?.[1];
  if (!id) throw invalid();
  return {id, person};
}

function sameAgent(value, agent) {
  const who = value?.actor?.member?.agent;
  return who?.id === agent.id && who.person === agent.person;
}

// Swift takes the final slash component of an item address. Keep the whole
// tilolang id in that component, including the root, so another task can never
// be substituted by title or by the position of a row.
function taskId(root, id) {
  if (typeof id !== 'string' || !id.startsWith(root + '/') || !/^[A-Za-z0-9_-]+$/.test(id.slice(root.length + 1))) {
    throw invalid();
  }
  return id;
}

function decodeIssue(root, issue) {
  let id;
  try { id = decodeURIComponent(issue); } catch { throw invalid(); }
  if (encodeURIComponent(id) !== issue) throw invalid();
  return taskId(root, id);
}

function checkedTask(row, id, agent) {
  if (row?.id !== id || row.kind !== TASK || !sameAgent(row.fields?.assignee, agent) ||
      !STATUS.has(variant(row.fields.status))) throw unavailable();
  return row.fields;
}

// The package names the final item by its published address when it has
// another page. Match TiloLive's bound and refuse partial or looping reads.
function nextPage(app, page, cursors) {
  if (page?.next == null) return null;
  const last = page.items?.at(-1)?.id;
  if (cursors.size >= 49 || !text(last) || page.next !== 'tl:' + app + ':' + last ||
      cursors.has(page.next)) throw unavailable();
  cursors.add(page.next);
  return page.next;
}

// A nested Work or Handoff on the public task read is only {kind:"record"}.
// Ask Tasks for the current assignment's own status rather than guessing from
// the last chat message or taking a previous worker's conclusion.
async function assignmentOf(call, id, fields, agent) {
  const answer = await call(TASKS, id, 'assignment_status', {});
  let status = answer.output?.value;
  if (typeof status === 'string') {
    try { status = JSON.parse(status); } catch { throw unavailable(); }
  }
  if (status?.task !== id || !PHASE.has(status.state) || status.generation !== fields.assignment_generation ||
      !sameAgent(status.worker, agent)) throw unavailable();
  return status;
}

function workOf(fields, handoff, agent) {
  if (!fields.work && !handoff && !fields.waiting_for) return null;
  const work = {};
  if (handoff) {
    work.handoff = {state: handoff.state, generation: handoff.generation, run: handoff.run};
    work.worked_ms = handoff.worked_ms;
    work.budget_ms = handoff.limit_ms;
  }
  if (handoff?.stopped) work.stopped = {words: handoff.stopped};
  if (handoff?.question || fields.waiting_for) {
    work.waits = [{kind: handoff?.question ? 'answer' : 'reply', what: handoff?.question || excerpt(fields.waiting_for)}];
    work.until_ms = millis(fields.waiting_until);
  }
  const last = fields.attempts?.items?.at(-1)?.fields;
  if (last && last.generation === fields.assignment_generation && sameAgent(last.worker, agent) &&
      (!handoff || last.run === handoff.run)) {
    if (!last.finished && !last.stopped && (!handoff || handoff.state === 'working')) {
      work.session_since_ms = millis(last.accepted);
    }
    if (!handoff && last.stopped) work.stopped = {why: variant(last.stopped)};
  }
  return work;
}

// The legacy detail reader asks for comments on the tasks in one page. A
// Discussion record is served by its own package. Its created.from can lack
// the source app name on that host, but still has the full root and item id.
// Match only exact links to tasks already admitted by the caller's read.
async function addComments(peer, call, rows, issues) {
  const root = await rootId(peer, DISCUSSION, 'Comments');
  const targets = new Map();
  for (const [i, row] of rows.entries()) {
    issues[i].comments = [];
    targets.set('tl:' + TASKS + ':' + row.id, issues[i]);
    targets.set('tl::' + row.id, issues[i]);
  }
  const cursors = new Set();
  let after;
  do {
    const result = await call(DISCUSSION, root, 'read', {field: 'items', limit: 200, ...(after ? {after} : {})});
    const record = result.output?.value;
    const page = record?.fields?.items;
    if (record?.id !== root || record.kind !== 'tl.so.tilo.lang.discussion.Comments' || !Array.isArray(page?.items)) {
      throw unavailable();
    }
    for (const row of page.items) {
      const issue = targets.get(row?.created?.from);
      if (!issue || row.kind !== 'tl.so.tilo.lang.discussion.Comment') continue;
      const by = row.created.who?.actor?.member;
      const body = excerpt(row.fields?.text);
      if (text(body)) issue.comments.push({
        id: row.id, text: body, author: by?.person ?? by?.agent?.id, created_at_ms: millis(row.created.at),
      });
    }
    after = nextPage(DISCUSSION, page, cursors);
  } while (after);
}

async function projectedIssue(call, root, row, agent, wanted) {
  const id = taskId(root, row?.id);
  let fields = checkedTask(row, id, agent);
  const detail = wanted.has('body') || wanted.has('description');
  // Fetch an item only for data absent from the collection page. The ordinary
  // task list must not require a separate read of every completed task.
  if (fields.title?.truncated || (detail && fields.notes?.truncated) ||
      (wanted.has('labels') && fields.labels?.count && !fields.labels.items) ||
      (wanted.has('work') && variant(fields.status) === 'in_progress' &&
        fields.attempts?.count && (!fields.attempts.items || fields.attempts.next))) {
    const cursors = new Set();
    let after = nextPage(TASKS, fields.attempts, cursors);
    do {
      const own = await call(TASKS, id, 'read', {field: 'attempts', limit: 200, ...(after ? {after} : {})});
      fields = checkedTask(own.output?.value, id, agent);
      after = nextPage(TASKS, fields.attempts, cursors);
    } while (after);
  }
  const status = variant(fields.status);
  const handoff = fields.handoff && (detail || (wanted.has('work') && status !== 'done' && status !== 'cancelled'))
    ? await assignmentOf(call, id, fields, agent) : null;
  const issue = {item: ITEM + encodeURIComponent(id), name: excerpt(fields.title)};
  if (wanted.has('title')) issue.title = issue.name;
  if (wanted.has('number')) issue.number = fields.number;
  // A review may have landed between reading the page and asking about its
  // assignment. Use the newer status from that same generation.
  if (wanted.has('status')) issue.status = (STATUS.has(handoff?.state) ? handoff.state : status).replaceAll('_', '-');
  if (wanted.has('priority')) issue.priority = variant(fields.priority);
  if (wanted.has('labels')) issue.labels = fields.labels?.items ?? [];
  if (wanted.has('assigned_by')) issue.assigned_by = fields.assigned_by?.actor?.member ?? null;
  if (wanted.has('parent')) issue.parent = fields.parent ? ITEM + encodeURIComponent(taskId(root, fields.parent.id)) : null;
  if (wanted.has('work')) issue.work = workOf(fields, handoff, agent);
  if (detail) {
    const body = [excerpt(fields.notes), handoff?.finding, handoff?.question].filter(text).join('\n\n');
    if (wanted.has('body')) issue.body = body;
    if (wanted.has('description')) issue.description = body;
  }
  return issue;
}

async function readIssues(peer, call, root, args, person, options) {
  if (Object.keys(args).some(key => !['where', 'fields', 'pageSize', 'cursor', 'issue'].includes(key)) ||
      Object.keys(args.where ?? {}).some(key => key !== 'assignee') ||
      !Array.isArray(args.fields) || !args.fields.every(text)) throw invalid();
  const agent = agentOf(args.where?.assignee, person);
  const wanted = new Set(args.fields);
  const limit = args.pageSize ?? 50;
  if (!Number.isSafeInteger(limit) || limit < 1 || limit > 200) throw invalid();
  const params = {field: 'items', where: {assignee: {actor: {member: {agent}}}}, limit};
  if (args.cursor != null) params.after = 'tl:' + TASKS + ':' + decodeIssue(root, args.cursor);
  const item = args.issue == null ? null : decodeIssue(root, args.issue);
  if (item && args.cursor != null) throw invalid();
  const page = await call(TASKS, item ?? root, 'read', item ? {field: 'attempts', limit: 200} : params, options);
  const record = page.output?.value;
  if (record?.id !== (item ?? root) || (!item && record.kind !== 'tl.so.tilo.tasks.Tasks')) throw unavailable();
  const items = item ? {items: [record]} : record.fields?.items;
  if (!Array.isArray(items?.items) || items.items.length > limit) throw unavailable();
  const value = {kind: 'tasks.issues', issues: []};
  // Do not open hundreds of simultaneous calls for a page full of active work.
  for (let i = 0; i < items.items.length; i += 4) {
    const group = items.items.slice(i, i + 4);
    value.issues.push(...await Promise.all(group.map(row => projectedIssue(call, root, row, agent, wanted))));
  }
  if (wanted.has('comments') && items.items.length) await addComments(peer, call, items.items, value.issues);
  if (items.next != null) {
    const last = items.items.at(-1)?.id;
    if (!last || items.next !== 'tl:' + TASKS + ':' + last || items.next === params.after) throw unavailable();
    value.nextCursor = encodeURIComponent(last);
  }
  return {...page, output: {...page.output, value}};
}

export async function nativeTaskAction(peer, target, args, options) {
  if (![TASKS, 'record:' + TASKS + ':'].includes(target?.provider)) return null;
  const {resource, action} = target?.address ?? {};
  const collection = resource === ISSUES || resource === 'tasks.issues';
  const item = typeof resource === 'string' && resource.startsWith(ITEM);
  if (!collection && !item) return null;
  const {workspace, userPublicKey: person} = peer;
  function check() {
    if (!text(person) || !text(workspace) || peer.userPublicKey !== person || peer.workspace !== workspace) {
      throw unavailable();
    }
  }
  async function call(app, id, verb, fields, opts) {
    check();
    const receipt = await typedAction(peer, app, id, verb, fields, opts);
    check();
    if (receipt?.state !== 'succeeded') throw failure(receipt?.error?.code ?? receipt?.state ?? 'unavailable',
      receipt?.error?.message ?? receipt?.message ?? 'Tasks could not finish the request.');
    return receipt;
  }
  check();
  if (collection && action === 'create') {
    if (!text(args?.title) || Object.keys(args).some(k => k !== 'title' && k !== 'assignee')) throw invalid();
    const agent = agentOf(args.assignee, person);
    return call(TASKS, null, 'new_task', {title: args.title, assignee: {agent}}, options);
  }
  if (collection && action === 'read') {
    const root = await rootId(peer, TASKS, 'Tasks');
    const result = await readIssues(peer, call, root, args ?? {}, person, options);
    check();
    return result;
  }
  if (!item || (action !== 'place' && action !== 'comment')) throw failure('unknown_action', 'Task action unavailable.');
  if (!text(args?.issue) || resource !== ITEM + args.issue) throw invalid();
  const root = await rootId(peer, TASKS, 'Tasks');
  const id = decodeIssue(root, args.issue);
  if (action === 'place') {
    const status = typeof args.status === 'string' && args.status.replaceAll('-', '_');
    if (!STATUS.has(status) || Object.keys(args).some(k => k !== 'issue' && k !== 'status')) throw invalid();
    return call(TASKS, id, 'set_status', {status}, options);
  }
  if (!text(args.text) || Object.keys(args).some(k => k !== 'issue' && k !== 'text')) throw invalid();
  const read = await call(TASKS, id, 'read', {});
  if (read.output?.value?.id !== id || read.output.value.kind !== TASK) throw unavailable();
  return call(DISCUSSION, null, 'comment', {text: args.text, $from: {ref: id, ty: TASK}}, options);
}
