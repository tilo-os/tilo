import test from 'node:test';
import assert from 'node:assert/strict';
import {nativeTaskAction} from './native-tasks.mjs';
import {deviceEntry} from './native-host.mjs';

const person = 'ad'.repeat(32);
const agent = {id: 'scout', person};
const assignee = {actor: {member: {agent}}};
const TASKS = 'so.tilo.tasks';
const COMMENTS = 'so.tilo.lang.discussion';
const root = 'root-tasks';
const task = 'root-tasks/first';
const issue = 'root-tasks%2Ffirst';
const item = 'tasks.issues/issues/' + issue;
const collection = 'chain:derived:issues@derived:default@tab:0000000000000000';
const target = (action, resource = collection) => ({provider: 'record:so.tilo.tasks:', address: {resource, action}});
const fields = ['title', 'number', 'status', 'assigned_by', 'parent', 'work', 'priority', 'labels'];
const list = {where: {assignee: 'agent:scout'}, fields, pageSize: 200};
const row = (id, extra = {}) => ({
  id, kind: 'tl.so.tilo.tasks.Task', item: 'tl:so.tilo.tasks:' + id,
  fields: {title: 'Draft a review', assignee, number: 4, assigned_by: {actor: {member: {person}}},
    status: {variant: 'todo'}, labels: {count: 0}, priority: {variant: 'high'}, ...extra},
});
const page = (items, next) => ({
  id: root, kind: 'tl.so.tilo.tasks.Tasks', fields: {items: {count: items.length, items, next}},
});
const ok = value => ({state: 'succeeded', output: {value, resources: []}});

// TiloLive invokes the legacy protocol. The only responder is the typed
// package interface, including its real current task and handoff wire shapes.
function workspace(...responses) {
  const calls = [];
  const peer = {userPublicKey: person, workspace: 'home', actions: {
    async catalogue({provider, resource_name: kind}) {
      const id = provider === TASKS ? root : 'root-comments';
      return {rows: [{provider, resource: {kind}, action: {address: {resource: 'tl:' + provider + ':' + id, action: 'read'}}}]};
    },
    async once(at, args, options) {
      calls.push({...at, args, options});
      assert.ok(responses.length, 'the bridge must not replay actions');
      return {invocation: options?.invocation ?? 'call-' + calls.length, ...responses.shift()};
    },
  }};
  return {peer, calls};
}

// BuiltInRecords returns a provider-scoped catalogue. Its rows name the app
// but leave the provider token empty, exactly as Opened::page publishes them.
function scopedRow(app, type, id) {
  const resource = `tl:${app}:${id}`;
  const kind = `tl.${app}.${type}`;
  return {provider: '', app_id: app, resource: {kind, id: resource, label: type},
    action: {resource_kind: kind, address: {resource, action: 'read'}}};
}

test('the installed Assistant can read six, eight and ten fields over a provider-scoped peer', async () => {
  const taskRoot = 'root-fjqi4yze';
  const messageRoot = 'root-d6k3e7fz';
  const id = taskRoot + '/i01a2754ea69e41a69b31583b2b61c8e8';
  const taskRow = row(id, {notes: 'Original brief', assignment_generation: 'gen', handoff: {kind: 'record'}});
  const detail = {task: id, state: 'in_review', generation: 'gen', run: 'run', worker: assignee, finding: 'Checked.'};
  const comment = {id: messageRoot + '/i17', kind: 'tl.so.tilo.lang.discussion.Comment',
    fields: {text: 'A note from the worker'}, created: {from: 'tl:' + TASKS + ':' + id, who: assignee}};
  for (const wanted of [fields.slice(0, 6), fields, [...fields, 'body', 'comments']]) {
    const {peer, calls} = workspace(ok({...page([taskRow]), id: taskRoot}), ok(JSON.stringify(detail)),
      ok({id: messageRoot, kind: 'tl.so.tilo.lang.discussion.Comments', fields: {items: {items: [comment]}}}));
    peer.actions.catalogue = async query => {
      const rootRow = query.provider === TASKS ? scopedRow(TASKS, 'Tasks', taskRoot)
        : scopedRow(COMMENTS, 'Comments', messageRoot);
      assert.equal(query.resource_name, rootRow.resource.kind);
      return {revision: '', rows: [rootRow], exhausted: true};
    };
    const receipt = await deviceEntry({peer}).invoke(target('read'), {...list, fields: wanted});
    assert.equal(receipt.state, 'succeeded');
    const [shown] = receipt.output.value.issues;
    assert.equal(shown.item, 'tasks.issues/issues/' + encodeURIComponent(id));
    assert.equal(shown.status, 'in-review');
    assert.equal(calls[0].address.resource, 'tl:' + TASKS + ':' + taskRoot);
    if (wanted.includes('comments')) {
      assert.equal(shown.body, 'Original brief\n\nChecked.');
      assert.equal(shown.comments[0].text, 'A note from the worker');
      assert.equal(calls[2].address.resource, 'tl:' + COMMENTS + ':' + messageRoot);
    } else {
      assert.equal(calls.length, 2);
      assert.equal(shown.body, undefined);
    }
  }
});

test('an unscoped or inconsistent catalogue row cannot be used to read or change a task', async () => {
  const valid = scopedRow(TASKS, 'Tasks', root);
  const bad = [
    {...valid, provider: 'other'},
    {...valid, app_id: ''},
    {...valid, app_id: COMMENTS},
    {...valid, resource: {...valid.resource, id: 'tl:so.tilo.tasks:root-unrelated'}},
    {...valid, resource: {...valid.resource, kind: 'tl.so.tilo.tasks.Task'}},
    {...valid, action: {...valid.action, resource_kind: 'tl.so.tilo.tasks.Task'}},
    {...valid, resource: {kind: valid.resource.kind}},
  ];
  for (const rows of [...bad.map(row => [row]), [valid, scopedRow(TASKS, 'Tasks', 'root-conflict')]]) {
    const {peer, calls} = workspace();
    peer.actions.catalogue = async () => ({rows});
    const entry = deviceEntry({peer});
    await assert.rejects(entry.invoke(target('read'), list), {code: 'unanswered'});
    await assert.rejects(entry.invoke(target('place', item), {issue, status: 'done'}), {code: 'unanswered'});
    assert.equal(calls.length, 0);
  }
});

test('project only the selected agent’s tasks in collection order, preserving parent and cursor across pages', async () => {
  const {peer, calls} = workspace(
    ok(page([row(task)], 'tl:so.tilo.tasks:' + task)),
    ok(page([row('root-tasks/another', {parent: {id: task}, status: {variant: 'in_review'}})])),
  );
  const first = await nativeTaskAction(peer, target('read'), list);
  const value = first.output.value;
  assert.deepEqual(calls[0].address, {resource: 'tl:so.tilo.tasks:root-tasks', action: 'read'});
  assert.deepEqual(calls[0].args, {field: 'items', where: {assignee}, limit: 200});
  assert.equal(value.nextCursor, issue);
  assert.deepEqual(value.issues, [{item, name: 'Draft a review', title: 'Draft a review', status: 'todo',
    assigned_by: {person}, number: 4, priority: 'high', labels: [], parent: null, work: null}]);
  const second = await nativeTaskAction(peer, target('read'), {...list, cursor: value.nextCursor});
  assert.equal(calls[1].args.after, 'tl:so.tilo.tasks:' + task);
  assert.equal(second.output.value.issues[0].parent, item);
  assert.equal(second.output.value.issues[0].status, 'in-review');
  assert.equal(second.output.value.nextCursor, undefined);
  assert.equal(calls.length, 2);
});

test('assigned work is created once as the authenticated member and follows the original receipt', async () => {
  const {peer, calls} = workspace({state: 'accepted'});
  peer.actions.observe = async invocation => ({invocation, ...ok({app: TASKS, id: task})});
  const result = await nativeTaskAction(peer, target('create'), {title: 'Research', assignee: 'agent:scout'}, {invocation: 'give'});
  assert.equal(result.output.value.id, task);
  assert.deepEqual(calls, [{provider: TASKS, address: {resource: 'tl:so.tilo.tasks', action: 'new_task'},
    args: {title: 'Research', assignee: {agent}}, options: {invocation: 'give'}}]);
});

test('a running handoff displays only its current session, never another assignment’s result or the source material', async () => {
  const info = {handoff: {kind: 'record'}, work: {kind: 'record'}, status: {variant: 'in_progress'},
    assignment_generation: 'new', attempts: {count: 2}};
  const current = {generation: 'new', run: 'run', worker: assignee, accepted: '2026-12-14T16:06:59Z', finished: null};
  const {peer, calls} = workspace(ok(page([row(task, info)])),
    ok(row(task, {...info, attempts: {items: [
      {fields: {...current, generation: 'old', finding: 'Other assignment'}}, {fields: current},
    ]}})),
    ok(JSON.stringify({task, state: 'working', worker: assignee, generation: 'new', run: 'run', snapshot: 'Private selection'})));
  const {output} = await nativeTaskAction(peer, target('read'), list);
  assert.equal(output.value.issues[0].work.session_since_ms, Date.parse(current.accepted));
  assert.deepEqual(calls.map(c => c.address.action), ['read', 'read', 'assignment_status']);
  assert.doesNotMatch(JSON.stringify(output.value), /Other assignment|Private selection/);
});

test('question, stop and delivered conclusion come from the matching handoff even without a deadline', async () => {
  for (const status of [
    {state: 'needs_answer', question: 'Which source?'},
    {state: 'stopped', stopped: 'Time budget reached.'},
    {state: 'in_review', finding: 'A narrower alternative.'},
  ]) {
    const {peer} = workspace(
      ok(page([row(task, {handoff: {kind: 'record'}, work: {kind: 'record'}, assignment_generation: 'gen'})])),
      ok(JSON.stringify({task, worker: assignee, generation: 'gen', ...status})));
    const result = await nativeTaskAction(peer, target('read'), {...list, fields: [...fields, 'body']});
    const [shown] = result.output.value.issues;
    if (status.question) assert.deepEqual(shown.work.waits, [{kind: 'answer', what: status.question}]);
    if (status.stopped) assert.equal(shown.work.stopped.words, status.stopped);
    if (status.finding) {
      assert.equal(shown.body, status.finding);
      assert.equal(shown.status, 'in-review');
    }
  }
});

test('the signed-in user can change status and discuss the exact task even when titles coincide', async () => {
  const {peer, calls} = workspace(ok(null), ok(row(task)), ok({app: COMMENTS, id: 'root-comments/c1'}));
  await nativeTaskAction(peer, target('place', item), {issue, status: 'in-review'});
  await nativeTaskAction(peer, target('comment', item), {issue, text: 'Check the date'}, {invocation: 'post'});
  assert.deepEqual(calls[0].address, {resource: 'tl:so.tilo.tasks:' + task, action: 'set_status'});
  assert.deepEqual(calls[0].args, {status: 'in_review'});
  assert.equal(calls[1].options?.invocation, undefined);
  assert.deepEqual(calls[2], {provider: COMMENTS, address: {resource: 'tl:' + COMMENTS, action: 'comment'},
    args: {text: 'Check the date', $from: {ref: task, ty: 'tl.so.tilo.tasks.Task'}}, options: {invocation: 'post'}});
});

test('a single detail read keeps only comments linked to the admitted task across pages and source address forms', async () => {
  const comment = (id, from, body) => ({id, kind: 'tl.so.tilo.lang.discussion.Comment',
    fields: {text: body}, created: {from, at: '2026-12-14T15:00:00Z', who: assignee}});
  const comments = (items, next) => ok({id: 'root-comments', kind: 'tl.so.tilo.lang.discussion.Comments',
    fields: {items: {items, next}}});
  const cursor = 'tl:so.tilo.lang.discussion:root-comments/one';
  const {peer, calls} = workspace(ok(row(task)),
    comments([comment('root-comments/one', 'tl::' + task, 'One')], cursor),
    comments([comment('root-comments/two', 'tl:so.tilo.tasks:' + task, 'Two'),
      comment('root-comments/other', 'tl:so.tilo.notes:' + task, 'Unrelated document')]));
  const {output} = await nativeTaskAction(peer, target('read'), {...list, issue, fields: [...fields, 'body', 'comments']});
  assert.equal(calls[0].address.resource, 'tl:so.tilo.tasks:' + task);
  assert.equal(calls[2].args.after, cursor);
  assert.deepEqual(output.value.issues[0].comments.map(c => c.text), ['One', 'Two']);
  assert.doesNotMatch(JSON.stringify(output), /Unrelated/);
});

test('missing details, denied comments and cancelled calls do not acknowledge a task change', async () => {
  const {peer, calls} = workspace(ok(page([row(task)])), {state: 'failed', error: {code: 'not_permitted'}},
    {state: 'cancelled'}, ok({id: task, kind: 'tl.so.tilo.tasks.Project'}));
  await assert.rejects(nativeTaskAction(peer, target('read'), {...list, fields: [...fields, 'comments']}),
    {code: 'not_permitted'});
  await assert.rejects(nativeTaskAction(peer, target('place', item), {issue, status: 'done'}), {code: 'cancelled'});
  await assert.rejects(nativeTaskAction(peer, target('comment', item), {issue, text: 'No'}), {code: 'unavailable'});
  assert.equal(calls.length, 4);
  assert.equal(calls.at(-1).address.action, 'read');
});

test('wrong actor, changed generation, stale workspace and ambiguous reads never become an empty success', async () => {
  const {peer} = workspace(ok(page([row(task, {assignee: {actor: {member: {agent: {...agent, person: 'somebody'}}}}})])),
    ok(page([row(task, {handoff: {kind: 'record'}, assignment_generation: 'current'})])),
    ok({task, worker: assignee, generation: 'stale', finding: 'Wrong result'}), ok({}));
  for (let i = 0; i < 3; i++) await assert.rejects(nativeTaskAction(peer, target('read'), list), {code: 'unavailable'});
  const catalogue = peer.actions.catalogue;
  peer.actions.catalogue = request => { peer.workspace = 'elsewhere'; return catalogue(request); };
  await assert.rejects(nativeTaskAction(peer, target('place', item), {issue, status: 'done'}), {code: 'unanswered'});
});

test('invalid addresses, denied changes and unrelated actions cannot trigger a substitute write', async () => {
  const {peer, calls} = workspace({state: 'failed', error: {code: 'not_permitted', message: 'Read only'}});
  assert.equal(await nativeTaskAction(peer, target('read', 'tl:so.tilo.tasks'), list), null);
  assert.equal(await nativeTaskAction(peer, {...target('read'), provider: 'other'}, list), null);
  await assert.rejects(nativeTaskAction(peer, target('place', item), {issue: 'other', status: 'done'}), {code: 'invalid_argument'});
  await assert.rejects(nativeTaskAction(peer, target('read'), {...list, cursor: 'root-other%2Ffirst'}), {code: 'invalid_argument'});
  await assert.rejects(nativeTaskAction(peer, target('create'), {title: 'Read', assignee: 'agent:other', grant: true}),
    {code: 'invalid_argument'});
  await assert.rejects(nativeTaskAction(peer, target('place', item), {issue, status: 'done'}), {code: 'not_permitted'});
  assert.equal(calls.length, 1);
});
