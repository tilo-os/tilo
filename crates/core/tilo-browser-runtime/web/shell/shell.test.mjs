import assert from 'node:assert/strict';
import test from 'node:test';

import {
  createWorkspaceClient,
  formatContextPrompt,
  normalizeActionName,
  normalizeAppId,
} from './client.mjs';
import {
  hydratePlatformReadings,
  mergePendingEdits,
  parseTargetApp,
} from './tilolang-view.mjs';

test('normalizeActionName converts underscores to hyphens and trims', () => {
  assert.equal(normalizeActionName('  create_task '), 'create-task');
  assert.equal(normalizeActionName('set_theme'), 'set-theme');
  assert.equal(normalizeActionName(null), '');
});

test('normalizeAppId strips tl: prefix and instance path suffix', () => {
  assert.equal(normalizeAppId('tl:so.tilo.tasks:rec-1'), 'so.tilo.tasks');
  assert.equal(normalizeAppId('so.tilo.notes/doc-42'), 'so.tilo.notes');
  assert.equal(normalizeAppId('  so.tilo.calendar  '), 'so.tilo.calendar');
  assert.equal(normalizeAppId(''), '');
});

test('formatContextPrompt builds structured header and truncates long excerpts', () => {
  assert.equal(formatContextPrompt('Summarize', null), 'Summarize');
  const out = formatContextPrompt('Fix this', {
    kind: 'note',
    title: 'Q4 Plan',
    app: 'so.tilo.notes',
    excerpt: 'Line 1\nLine 2',
  });
  assert.match(out, /\[Context: type: note · title: "Q4 Plan" · app: so\.tilo\.notes\]/);
  assert.match(out, /> Line 1\n> Line 2/);
  assert.ok(out.endsWith('Fix this'));
});

test('mergePendingEdits coalesces same target and keeps distinct targets', () => {
  const first = [
    {app: 'a', resource: 'r1', action: 'edit', argument: {text: 'h'}},
    {app: 'a', resource: 'r2', action: 'edit', argument: {text: 'x'}},
  ];
  const next = [
    {app: 'a', resource: 'r1', action: 'edit', argument: {text: 'hello'}},
  ];
  const merged = mergePendingEdits(first, next);
  assert.equal(merged.length, 2);
  assert.equal(merged[0].resource, 'r2');
  assert.equal(merged[1].resource, 'r1');
  assert.equal(merged[1].argument.text, 'hello');
});

test('createWorkspaceClient deduplicates concurrent in-flight reads and per-provider catalogues', async () => {
  let readCalls = 0;
  let catCalls = 0;
  const peer = {
    actions: {
      async read(app, rec) {
        readCalls++;
        await new Promise(r => setTimeout(r, 15));
        return {app, rec, ok: true};
      },
      async catalogue({provider}) {
        catCalls++;
        await new Promise(r => setTimeout(r, 15));
        return {rows: [{provider, address: {resource: provider, action: 'ping'}}]};
      },
    },
  };
  const client = createWorkspaceClient(peer);
  const [r1, r2, c1, c2] = await Promise.all([
    client.read('so.tilo.notes', 'doc-1'),
    client.read('so.tilo.notes', 'doc-1'),
    client.catalogue({provider: 'so.tilo.notes'}),
    client.catalogue({provider: 'so.tilo.notes'}),
  ]);
  assert.equal(readCalls, 1);
  assert.equal(catCalls, 1);
  assert.deepEqual(r1, r2);
  assert.deepEqual(c1, c2);
  client.dispose();
});

test('createWorkspaceClient uploadFile aborts partial upload when append fails', async () => {
  let aborted = null;
  const peer = {
    actions: {
      put: {
        async begin() { return {upload: 'up-7'}; },
        async append() { throw new Error('network lost'); },
        async finish() { return {content: 'never'}; },
        async abort(id) { aborted = id; },
      },
    },
  };
  const client = createWorkspaceClient(peer);
  const fakeFile = {async arrayBuffer() { return new Uint8Array([1, 2, 3, 4]).buffer; }};
  await assert.rejects(() => client.uploadFile(fakeFile), /network lost/);
  assert.equal(aborted, 'up-7');
  client.dispose();
});

test('parseTargetApp resolves aliases, tl: URIs, session resources, and fallback app', () => {
  assert.equal(parseTargetApp({app: 'models/default'}, 'so.tilo.notes'), 'tilo.models');
  assert.equal(parseTargetApp({resource: 'tl:so.tilo.tasks:r1'}, 'so.tilo.notes'), 'so.tilo.tasks');
  assert.equal(parseTargetApp({resource: 'so.tilo.session/main'}, 'so.tilo.notes'), 'so.tilo.session');
  assert.equal(parseTargetApp({resource: 'unknown'}, 'so.tilo.notes'), 'so.tilo.notes');
});

test('createWorkspaceClient downloadLink tolerates malformed peer.origin', async () => {
  const peer = {
    origin: 'not a valid url',
    actions: {
      async link() { return {path: '/dl/123'}; },
    },
  };
  const client = createWorkspaceClient(peer);
  const url = await client.downloadLink('ref-1', 'file.txt');
  assert.equal(url, '/dl/123');
  client.dispose();
});

test('hydratePlatformReadings clears stale workspace/members on absent or refused read even when agent list stays populated', async () => {
  const staged = new Map();
  const toasts = [];
  const engine = {
    mod: {
      web_set_reading(_handle, resource, json) {
        staged.set(resource, json);
        return JSON.stringify({ok: true, body: `<div>${resource}:${json}</div>`});
      },
    },
  };
  let membersMode = 'granted';
  const peer = {
    actions: {
      async read(app, record) {
        if (app === 'tilo.workspace' && record.includes('tilo.workspace.agent')) {
          return {
            records: [{
              value: {
                agents: [{id: 'agent-1', name: 'Helper', acts_for: 'ada', state: 'active'}],
              },
            }],
          };
        }
        if (app === 'tilo.workspace' && record === 'workspace/members') {
          if (membersMode === 'granted') {
            return {
              records: [{
                value: {
                  people: [
                    {actor: {member: {person: 'ada'}}, name: 'Ada'},
                    {actor: {member: {agent: {id: 'agent-1', person: 'ada'}}}, name: 'Helper'},
                  ],
                },
              }],
            };
          }
          if (membersMode === 'absent') {
            return {records: [{absent: true}]};
          }
          throw new Error('Failed to fetch: host unreachable');
        }
        return {records: []};
      },
    },
  };
  const client = createWorkspaceClient(peer);

  // 1. Initial granted read populates both agents and workspace/members.
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.match(staged.get('workspace/members'), /agent-1/);
  assert.equal(toasts.length, 0);

  // 2. Subsequent absent read clears workspace/members to "null" while agent list remains populated.
  membersMode = 'absent';
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.equal(staged.get('workspace/members'), 'null');
  assert.match(staged.get('workspace:tilo.workspace.agent'), /agent-1/);

  // 3. Re-grant then fail with connection error -> clears stale membership AND surfaces recoverable error toast.
  membersMode = 'granted';
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.match(staged.get('workspace/members'), /agent-1/);

  membersMode = 'error';
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.equal(staged.get('workspace/members'), 'null');
  assert.equal(toasts.length, 1);
  assert.match(toasts[0], /Couldn’t reach your Tilo host/i);
  client.dispose();
});

test('createWorkspaceClient forwards signed invocations and propagates refusal errors cleanly', async () => {
  const invoked = [];
  const peer = {
    actions: {
      async catalogue() {
        return {
          rows: [
            {provider: 'so.tilo.tasks', address: {resource: 'so.tilo.tasks', action: 'new-task'}},
            {provider: 'so.tilo.tasks', address: {resource: 'so.tilo.tasks', action: 'delete-all'}},
          ],
        };
      },
      async once(target, argument) {
        invoked.push({target, argument});
        if (target.address?.action === 'delete-all') {
          return {state: 'failed', error: {code: 'permission-denied', message: 'Viewer may not delete'}};
        }
        return {state: 'succeeded', output: {value: JSON.stringify({id: 'task-42'})}};
      },
    },
  };
  const client = createWorkspaceClient(peer);
  const out = await client.invoke('so.tilo.tasks', 'new_task', {title: 'Ship it'});
  assert.equal(invoked.length, 1);
  assert.equal(invoked[0].target.address.action, 'new-task');
  assert.deepEqual(out, {value: {id: 'task-42'}});

  await assert.rejects(
    () => client.invoke('so.tilo.tasks', 'delete_all', {}),
    /Viewer may not delete/,
  );
  client.dispose();
});
