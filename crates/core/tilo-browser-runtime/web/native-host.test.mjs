import test from 'node:test';
import assert from 'node:assert/strict';
import {attachNativeHost, deviceEntry, handToNativeHost, nativeHostPresent} from './native-host.mjs';

const ADA = 'ad'.repeat(32);

const peerWithHost = () => {
  const asked = [];
  const listeners = new Set();
  const actions = {
    catalogue: async query => {
      asked.push(['catalogue', query]);
      return {actions: [{provider: 'record:so.tilo.chat:', address: {resource: 'chat.workspace', action: 'read'}}]};
    },
    invoke: () => { asked.push(['invoke']); throw new Error('the keeping invoke is not for a native host'); },
    once: async (target, argument, options) => {
      asked.push(['once', target, argument, options]);
      return {invocation: 'i-1', state: 'succeeded', output: {value: {ok: true}, resources: []}};
    },
    observe: async (invocation, options) => {
      asked.push(['observe', invocation, options]);
      return {invocation, state: 'succeeded'};
    },
    put: {
      begin: async size => ({upload: 1, size}),
      append: async () => ({written: 4}),
      finish: async () => ({content: 'ab'.repeat(32)}),
    },
    link: async (content, name) => ({path: `/api/content/tok/${name}`, expiresInSecs: 900, content}),
  };
  let snap = {phase: 'ready', health: {transport: {phase: 'connected'}}};
  return {
    asked,
    emit(next) { snap = next; for (const listener of [...listeners]) listener(next); },
    peer: {
      userPublicKey: ADA,
      workspace: 'ws-1',
      actions,
      getSnapshot: () => snap,
      onStatus(listener) { listeners.add(listener); return () => listeners.delete(listener); },
      subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
      channelDiagnostics: () => 'route so.tilo.chat/: ready;\ndurable landed 2',
      dispose: async () => { asked.push(['dispose']); },
    },
  };
};

test('a native host is handed the device entry, using once, long-polled status, put, and link', async () => {
  const {peer, asked} = peerWithHost();
  let received = null;
  const host = {device(entry) { received = entry; }};
  assert.equal(nativeHostPresent(host), true);
  assert.equal(nativeHostPresent(undefined), false);
  assert.equal(handToNativeHost({peer, ownWorkspace: async () => ({id: 'own-1', name: 'Ada', origin: 'https://h'})}, host), true);
  assert.ok(received);
  assert.equal(received.person, ADA);
  assert.equal(received.workspace, 'ws-1');
  assert.deepEqual(await received.invoke({provider: 'p', address: {resource: 'r', action: 'a'}}, {x: 1}),
    {invocation: 'i-1', state: 'succeeded', output: {value: {ok: true}, resources: []}});
  assert.deepEqual(await received.status('i-1'), {invocation: 'i-1', state: 'succeeded'});
  assert.deepEqual(asked.at(-1), ['observe', 'i-1', {waitMs: 10_000}]);
  assert.deepEqual(await received.ownWorkspace(), {id: 'own-1', name: 'Ada', origin: 'https://h'});
  assert.equal((await received.put.finish(1)).content, 'ab'.repeat(32));
  assert.equal((await received.link('ab'.repeat(32), 'note.txt')).path, '/api/content/tok/note.txt');
});

test('a native host error does not break the page and missing ownWorkspace refuses cleanly', () => {
  const {peer} = peerWithHost();
  const warned = console.warn;
  console.warn = () => {};
  try {
    assert.equal(handToNativeHost({peer}, {device: () => { throw new Error('the host is gone'); }}), false);
  } finally {
    console.warn = warned;
  }
  const entry = deviceEntry({peer});
  assert.throws(() => entry.ownWorkspace(), /unknown_action/);
});

test('attachNativeHost binds tiloNativeHost, tiloChannels, tiloMount, and root dataset for TiloLive', async () => {
  const {peer, asked, emit} = peerWithHost();
  let handed = null;
  const scope = {
    tiloNativeHost: {device(entry) { handed = entry; }},
    matchMedia: () => ({matches: false}),
  };
  const document = {documentElement: {dataset: {}}};
  const refused = [];
  const attached = attachNativeHost({
    peer,
    route: {target: {app: 'so.tilo.chat', record: 'rec-1'}},
    onRefused: code => { refused.push(code); },
    document,
    scope,
  });
  assert.ok(attached);
  assert.ok(handed);
  assert.equal(document.documentElement.dataset.entry, 'open');
  assert.equal(document.documentElement.dataset.arrival, 'done');
  assert.equal(document.documentElement.dataset.look, 'dark');
  assert.equal(document.documentElement.dataset.connection, undefined);
  assert.match(scope.tiloChannels(), /durable landed 2/);
  // Allow catalogue prefetch microtask to settle.
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(scope.tiloMount.actions('chat.workspace').length, 1);
  assert.equal(scope.tiloMount.state().record, 'rec-1');
  await scope.tiloMount.invokeAction('chat.workspace', 'read', {}, {confirm: false});
  assert.equal(asked.at(-1)[0], 'once');
  assert.equal(asked.at(-1)[1].provider, 'record:so.tilo.chat:');
  // Connection drop sets data-connection="offline", recovery clears it.
  emit({phase: 'incomplete', health: {transport: {phase: 'offline'}}});
  assert.equal(document.documentElement.dataset.connection, 'offline');
  emit({phase: 'ready', health: {transport: {phase: 'connected'}}});
  assert.equal(document.documentElement.dataset.connection, undefined);
  // Session refusal updates data-refusal and notifies callback.
  emit({phase: 'failed', errorCode: 'device-revoked', health: {transport: {phase: 'failed'}}});
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(document.documentElement.dataset.refusal, 'device-revoked');
  assert.deepEqual(refused, ['device-revoked']);
  await attached.dispose();
  assert.ok(asked.some(([kind]) => kind === 'dispose'));
});

test('a native app is told which followed documents changed, by name alone', async () => {
  const reads = [];
  const pages = [];
  let wake = () => {};
  const actions = {
    catalogue: async () => ({actions: []}),
    once: async () => ({invocation: 'i-1', state: 'succeeded'}),
    observe: async invocation => ({invocation, state: 'succeeded'}),
    changes: async after => { reads.push(after); return pages.shift() ?? {changed: [], cursor: after ?? 'c-0'}; },
    landed: withinMs => {
      let over;
      const woke = new Promise(resolve => { over = resolve; });
      const timer = setTimeout(() => over(false), withinMs);
      wake = () => { clearTimeout(timer); over(true); };
      return {woke, release() { clearTimeout(timer); over(false); }};
    },
  };
  const entry = deviceEntry({peer: {userPublicKey: ADA, workspace: 'ws-1', actions}}, {holdMs: 400, settleMs: 10});
  pages.push({changed: [{app: 'so.tilo.tasks', document: 'old'}], cursor: 'c-1'});
  assert.deepEqual(await entry.changed({of: [{app: 'so.tilo.tasks'}]}), {changed: [], cursor: 'c-1'});
  assert.deepEqual(reads, [null]);
  const asked = entry.changed({of: [{app: 'so.tilo.tasks'}], after: 'c-1', waitMs: 300});
  await new Promise(resolve => setTimeout(resolve, 25));
  pages.push({changed: [{app: 'so.tilo.tasks', document: 'doc-1'}], cursor: 'c-2'});
  pages.push({changed: [], cursor: 'c-2'});
  wake();
  assert.deepEqual(await asked, {changed: [{app: 'so.tilo.tasks', document: 'doc-1'}], cursor: 'c-2'});
});
