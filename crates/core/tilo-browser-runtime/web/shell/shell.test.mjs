import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync} from 'node:fs';
import {parseMessages} from '../arrival.mjs';
import {browserCommandFailure, explainWindowSearch} from './window-tabs.mjs';
import {workspaceCommands} from './workspace-commands.mjs';
import {followReplyModels} from './reply-models.mjs';

import {
  createWorkspaceClient,
  formatContextPrompt,
  normalizeActionName,
  normalizeAppId,
} from './client.mjs';
import {
  createNotificationBridge,
  launcherApps,
  parseWorkspaceHash,
  mountWebShell,
  workspacePresentation,
} from './host.mjs';
import {
  EXTRA_EMBED_PACKAGES,
  appTitles,
  extractReadingRecord,
  formatFriendlyError,
  hydratePlatformReadings,
  issueWorkspaceInvitation,
  inviteWaitingPerson,
  mergePendingEdits,
  morphChildren,
  sendBoundEdit,
  paragraphOrigin,
  sendParagraph,
  parseTargetApp,
  resolveSettingsPane,
  settingSwitches,
  refreshTimeWidgets,
} from './tilolang-view.mjs';

test('launcher matches package names across languages without adding launch targets', () => {
  const apps = ['Notes', 'Calculator'].map(title => {
    const slug = title.toLowerCase();
    const appId = 'so.tilo.' + slug;
    const url = new URL(`../../../../../apps/tl/${slug}/locales/de-DE.ftl`, import.meta.url);
    const titles = appTitles(appId, [['de-DE.ftl', readFileSync(url, 'utf8')]]);
    return {title, slug, appId, titles};
  });
  const de = launcherApps(apps, 'de-AT');
  const en = launcherApps(apps, 'en-US');
  for (const [i, name] of ['Notizen', 'Rechner'].entries()) {
    const {appId, title} = apps[i];
    assert.equal(de.installed[i].name, name);
    assert.equal(en.installed[i].name, title);
    for (const query of [name.toUpperCase(), title, appId]) {
      assert.deepEqual(de.matching(query), [de.installed[i]]);
      assert.deepEqual(en.matching(query), [en.installed[i]]);
    }
  }
});

test('launcher keeps duplicate translations distinct and searches only the app declaration', () => {
  const packages = ['field', 'studio'].map(slug => {
    const appId = 'example.' + slug;
    const titles = appTitles(appId, [['de-DE.ftl',
      `d-example-${slug} = Grüne Bühne\nd-other = Confidential draft`]]);
    return {appId, slug, title:slug, titles};
  });
  const {matching} = launcherApps(packages, 'de-DE');
  assert.deepEqual(matching('  GRU\u0308NE  BÜHNE ').map(app => app.name),
    ['Grüne Bühne · field', 'Grüne Bühne · studio']);
  assert.deepEqual(matching('studio').map(app => app.key), ['example.studio']);
  assert.deepEqual(matching('Confidential'), []);
  assert.equal(launcherApps(packages, 'en-US').installed[0].name, 'field');
});

test('launcher falls back to the declaration and never changes the app key with the locale', () => {
  const appId = 'example.map';
  const titles = appTitles(appId, [
    ['de-DE.ftl', 'd-example-map = Straße'],
    ['fr-FR.ftl', 'd-example-map = Carte'],
    ['en-US.ftl', 'd-example-map = Map { $name }'],
    ['other.txt', 'd-example-map = Hidden'],
  ]);
  const app = {appId, title:'Map', slug:'map', titles};
  for (const [locale, expected] of [['fr-FR','Carte'],['de-AT','Straße'],['en-US','Map']]) {
    const {installed, matching} = launcherApps([app, {...app, slug:'shell'}], locale);
    assert.deepEqual(installed.map(a => [a.key,a.name]), [[appId,expected]]);
    assert.deepEqual(matching('STRAẞE'), installed);
    assert.deepEqual(matching('Hidden'), []);
    assert.deepEqual(matching('$name'), []);
  }
  assert.equal(launcherApps([{appId, title:'Map', slug:'map'}], 'de-DE').installed[0].name, 'Map');
});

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

test('Tasks captures the displayed text of its bound note before typing', () => {
  const record = 'tl:so.tilo.tasks:root-list/first';
  const field = 'ftjnco6i';
  const control = {dataset:{record, field}, value:'Look'};
  const origin = paragraphOrigin('so.tilo.tasks', control);
  control.value = 'Look for the old blue sign at the fork.';
  assert.deepEqual(origin, {record, field, before:'Look'});
  control.dataset.field = 'c5pgzhqt'; // Project.notes
  assert.equal(paragraphOrigin('so.tilo.tasks', control), null);
  assert.equal(paragraphOrigin('so.tilo.notes', control).before, control.value);
});

test('Tasks sends the final title and one qualified passage to the edited task', async () => {
  const app = 'so.tilo.tasks';
  const record = 'tl:so.tilo.tasks:root-list/first';
  const field = 'ftjnco6i';
  const body = 'Look for the old blue sign at the fork.';
  const edit = text => ({action:'edit-text', resource:record, argument:{field:'oidkt4g5', value:text}});
  const title = edit('Check the Aster shelter');
  const draft = {field, record, sequence:{refused:false}};
  const passage = (before, text) => ({action:'edit-block', resource:record, _note:draft,
    argument:{block:field + '.0', before, text}});
  const first = passage('', 'Look');
  const suffix = passage('Look', body);
  const pending = mergePendingEdits([edit('Check the Aster sh')], [title, first, suffix]);
  // A separate gesture in between must keep the original action order.
  assert.deepEqual(mergePendingEdits([first], [title, suffix]), [first, title, suffix]);
  assert.deepEqual(pending, [title, passage('', body)]);
  const sent = [];
  const client = createWorkspaceClient({actions:{
    async catalogue({provider, target}) { return {rows:[{provider, address:target}]}; },
    async once(target, argument) {
      sent.push([target.address, argument]);
      return {state:'succeeded'};
    },
  }});
  try {
    await client.invoke(app, title.action, title.argument, {resource:record});
    await sendParagraph(client, app, pending[1], record, () => true);
    assert.deepEqual(sent, [
      [{resource:record, action:'edit-text'}, title.argument],
      [{resource:record, action:'edit-block'}, {block:record + '#' + field + '.0', before:'', text:body}],
    ]);
  } finally { client.dispose(); }
});

test('Tasks refuses a changed paragraph target and never retries a cancelled save', async () => {
  const app = 'so.tilo.tasks';
  const record = 'tl:so.tilo.tasks:root-list/first';
  const field = 'ftjnco6i';
  const p = {action:'edit-block', resource:record, _note:{field, record},
    argument:{block:field + '.0', before:'', text:'Check trail markers.'}};
  let receiver = 'tl:so.tilo.tasks:root-list/second';
  let connected = true;
  let switchWorkspace = false;
  let sends = 0;
  const client = createWorkspaceClient({actions:{
    async catalogue({provider, target}) {
      if (switchWorkspace) connected = false;
      return {rows:[{provider, address:{...target, resource:receiver}}]};
    },
    async once() { sends++; return {state:'accepted', invocation:'local'}; },
    async observe() { return {state:'cancelled', message:'Edit cancelled'}; },
  }});
  const save = () => sendParagraph(client, app, p, record, () => connected);
  try {
    await assert.rejects(save());
    receiver = record;
    switchWorkspace = true;
    await assert.rejects(save());
    assert.equal(sends, 0);
    switchWorkspace = false;
    connected = true;
    await assert.rejects(save(), /Edit cancelled/);
    assert.equal(sends, 1);
  } finally { client.dispose(); }
});

test('one note can have several changed paragraphs and a title in the same save', () => {
  const resource = 'tl:so.tilo.notes:root-notes/page';
  const edit = (block, text) => ({resource, _note: {}, action: text ? 'edit-block' : 'delete-block',
    argument: {block, text}});
  const first = edit('body.0', 'Fir');
  const other = edit('body.1', 'Birch');
  const title = {resource, action: 'edit-text', argument: {field: 'title', value: 'Trees'}};
  const last = edit('body.0', 'First');
  assert.deepEqual(mergePendingEdits([first, other, title], [edit('body.0'), last]), [other, title, last]);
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

test('Settings sends a named invitation once to the active workspace and uses its link', async t => {
  const calls = [];
  const target = {provider: 'tilo.workspace', address: {resource: 'workspace.permissions:ws', action: 'invite'}};
  const link = 'https://example.test/#/w/ws?invite=fixture';
  const client = createWorkspaceClient({
    workspace: 'ws',
    member: {label: 'Ada'},
    membership: {createInvitation() { assert.fail('must not issue a second invitation'); }},
    actions: {
      async catalogue() { return {rows: [target]}; },
      async once(address, args) {
        calls.push({address, args});
        if (calls.length > 1) return {state: 'failed', error: {message: 'Permission denied'}};
        return {state: 'succeeded', output: {value: JSON.stringify({workspace: 'ws', link})}};
      },
    },
  });
  t.after(() => client.dispose());
  const request = {workspace: 'ws', role: 'Viewer', invitee_name: ' Rosa '};
  assert.equal(await issueWorkspaceInvitation(client, request), link);
  assert.deepEqual(calls, [{address: target, args: {role: 'viewer', invitee_name: 'Rosa', inviter_name: 'Ada'}}]);
  await assert.rejects(issueWorkspaceInvitation(client, {...request, workspace: 'other'}), /Open the workspace/);
  assert.equal(calls.length, 1);
  await assert.rejects(issueWorkspaceInvitation(client, request), /Permission denied/);
  assert.equal(calls.length, 2);
});

test('wait-list invites require a request and confirm email only on explicit success', async t => {
  assert.deepEqual(workspaceCommands('waiting', false), []);
  assert.equal(workspaceCommands('wait list', true)[0].title, 'Waiting to join');
  const request = 'ab'.repeat(32);
  const link = 'https://example.test/#/w/ws?invite=fixture';
  const calls = [];
  const client = createWorkspaceClient({
    workspace: 'ws',
    displayName: 'Lin',
    actions: {
      async catalogue() {
        return {rows: [{provider: 'tilo.workspace', address: {resource: 'workspace.permissions:ws', action: 'invite'}}]};
      },
      async once(address, args) {
        calls.push(args);
        if (calls.length > 2) return {state: 'failed', error: {message: 'Permission denied'}};
        const sent = calls.length === 1 ? true : undefined;
        return {state: 'succeeded', output: {value: JSON.stringify({workspace: 'ws', link, sent})}};
      },
    },
  });
  t.after(() => client.dispose());
  await assert.rejects(inviteWaitingPerson(client, ''), /request/);
  assert.deepEqual(await inviteWaitingPerson(client, request), {sent: true});
  assert.deepEqual(calls, [{role: 'editor', inviter_name: 'Lin', wait_list_entry: request}]);
  assert.deepEqual(await inviteWaitingPerson(client, request), {sent: false, link});
  await assert.rejects(inviteWaitingPerson(client, request), /Permission denied/);
  assert.equal(calls.length, 3);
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
  const fakeFile = new Blob([new Uint8Array([1, 2, 3, 4])]);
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

test('reply captions carry only authorized model identity and discard late reads after a workspace switch', async () => {
  const key = 'reply-model/00000000-0000-4000-8000-000000000001/scout/root-chat/direct';
  const other = key.replace('scout', 'other');
  const peer = {workspace: 'studio', userPublicKey: 'member', resourceScope: {workspace: 'studio'}};
  const model = {provider: 'local', model: 'maple'};
  let reply = {record: key, value: model};
  const calls = [], shown = [];
  const client = {
    workspace: 'studio', peer,
    async read(provider, record) {
      calls.push([provider, record]);
      return {records: [await reply]};
    },
  };
  const mod = {
    web_reply_model_reads() { return JSON.stringify({records: [key, 'workspace', 'approval']}); },
    web_set_reply_models(_, workspace, raw) {
      assert.equal(workspace, 'studio');
      shown.push(JSON.parse(raw));
      return '{"ok":true}';
    },
  };
  const captions = followReplyModels(client, mod, 1, () => {});
  const settle = () => new Promise(resolve => setImmediate(resolve));
  try {
    captions.changed();
    await settle();
    assert.deepEqual(shown, [{[key]: model}]);
    for (reply of [
      {record: other, value: model},
      {record: key, value: {...model, asked: {prompt: 'private'}}},
      {record: key, value: {output: {...model, summary: 'private'}}},
      {record: key, value: {...model, model: ''}},
    ]) {
      captions.clear();
      captions.changed();
      await settle();
      assert.deepEqual(shown.at(-1), {});
    }
    let resolveRead;
    reply = new Promise(resolve => { resolveRead = resolve; });
    captions.clear();
    captions.changed();
    await settle();
    peer.workspace = 'elsewhere';
    resolveRead({record: key, value: model});
    await settle();
    assert.equal(shown.at(-1), null);
    assert.equal(calls.length, 6);
    for (const call of calls) assert.deepEqual(call, ['tilo.invocations', key]);
  } finally {
    captions.dispose();
  }
});

test('a channel sends to its own published receiver, never a package or another channel after denial', async () => {
  const provider = 'so.tilo.chat';
  const channel = 'tl:so.tilo.chat:root-chat/channel';
  const sent = [];
  let offered = channel;
  const client = createWorkspaceClient({
    actions: {
      async catalogue(query) {
        const resource = query.target ? offered : 'tl:so.tilo.chat';
        return {rows: resource ? [{provider, action: {address: {resource, action: 'send'}}}] : []};
      },
      async once(target, argument) {
        sent.push([target.address.resource, argument]);
        return {state: 'succeeded'};
      },
    },
  });
  try {
    const post = () => client.invoke(provider, 'send', {body: 'Picnic'}, {resource: channel});
    await post();
    for (offered of [null, 'tl:so.tilo.chat', 'tl:so.tilo.chat:root-chat/elsewhere']) {
      await assert.rejects(post, /not offered/);
    }
    assert.deepEqual(sent, [[channel, {body: 'Picnic'}]]);
  } finally {
    client.dispose();
  }
});

test('createWorkspaceClient dispatches failed mutations strictly ONCE on "Unknown assignee" and "Model not found" and never replays', async () => {
  let onceCalls = 0;
  let catalogueCalls = 0;
  const peer = {
    actions: {
      async catalogue() {
        catalogueCalls++;
        return {
          rows: [
            {provider: 'so.tilo.tasks', address: {resource: 'so.tilo.tasks', action: 'assign'}},
            {provider: 'tilo.models', address: {resource: 'tilo.models', action: 'select'}},
            {provider: 'so.tilo.tasks', address: {resource: 'so.tilo.tasks', action: 'stale-op'}},
          ],
        };
      },
      async once(target) {
        onceCalls++;
        if (target.address?.action === 'assign') {
          return {state: 'failed', error: {code: 'invalid-argument', message: 'Unknown assignee'}};
        }
        if (target.address?.action === 'select') {
          return {state: 'failed', error: {code: 'not-found', message: 'Model not found'}};
        }
        return {state: 'failed', error: {code: 'unknown-action', message: 'No such action'}};
      },
    },
  };
  const client = createWorkspaceClient(peer);
  assert.equal('askAssistant' in client, false, 'unused askAssistant auto-replay helper must be removed');

  await assert.rejects(
    () => client.invoke('so.tilo.tasks', 'assign', {assignee: 'ghost'}),
    /Unknown assignee/,
  );
  assert.equal(onceCalls, 1, 'Unknown assignee must dispatch once strictly ONCE');

  await assert.rejects(
    () => client.invoke('tilo.models', 'select', {model: 'missing'}),
    /Model not found/,
  );
  assert.equal(onceCalls, 2, 'Model not found must dispatch once strictly ONCE');

  const beforeStaleCatCalls = catalogueCalls;
  await assert.rejects(
    () => client.invoke('so.tilo.tasks', 'stale_op', {}),
    /No such action/,
  );
  assert.equal(onceCalls, 3, 'Stale action error must still dispatch once strictly ONCE');

  // Catalogue cache was invalidated on stale action, so a future read refreshes it.
  await client.catalogue();
  assert.ok(catalogueCalls > beforeStaleCatCalls, 'stale action error invalidates cached catalogue for future actions');
  client.dispose();
});

test('createNotificationBridge suppresses notification and unread badge ONLY when visible, focused, AND on the matching conversation', () => {
  let visibilityState = 'visible';
  let focused = true;
  let active = {app: 'so.tilo.assistant', conversation: 'conv-1'};
  const toasts = [];
  const unreadEvents = [];

  const doc = {
    get visibilityState() { return visibilityState; },
    hasFocus: () => focused,
    addEventListener() {},
    removeEventListener() {},
  };
  const win = {
    focus() {},
    addEventListener() {},
    removeEventListener() {},
  };

  const bridge = createNotificationBridge({
    doc,
    win,
    NotificationCtor: undefined,
    getActiveContext: () => active,
    onToast: spec => {
      const handle = {closed: false, close() { this.closed = true; }};
      toasts.push({spec, handle});
      return handle;
    },
    onUnreadChange: ev => unreadEvents.push(ev),
  });

  // 1. Focused + visible + matching Assistant conversation -> suppressed (0 notifications, 0 unread).
  const r1 = bridge.ingest({
    id: 'reply-1',
    title: 'Assistant',
    words: 'Job finished',
    about: {app: 'so.tilo.assistant', record: 'conv-1'},
  });
  assert.equal(r1.delivered, false);
  assert.equal(r1.reason, 'suppressed');
  assert.equal(toasts.length, 0);
  assert.equal(bridge.unreadCount(), 0);

  // 2. Visible BUT unfocused (`hasFocus() === false`) on the same conversation -> DELIVERED!
  focused = false;
  const r2 = bridge.ingest({
    id: 'reply-2',
    title: 'Assistant',
    words: 'Second update',
    about: {app: 'so.tilo.assistant', record: 'conv-1'},
  });
  assert.equal(r2.delivered, true);
  assert.equal(r2.channel, 'toast');
  assert.equal(toasts.length, 1);
  assert.equal(bridge.unreadCount(), 1);

  // 3. Focused BUT hidden (`visibilityState === 'hidden'`) -> DELIVERED!
  focused = true;
  visibilityState = 'hidden';
  const r3 = bridge.ingest({
    id: 'reply-3',
    title: 'Assistant',
    words: 'Background reply',
    about: {app: 'so.tilo.assistant', record: 'conv-1'},
  });
  assert.equal(r3.delivered, true);
  assert.equal(toasts.length, 2);
  assert.equal(bridge.unreadCount(), 2);

  // 4. Focused + visible BUT viewing a different conversation -> DELIVERED!
  visibilityState = 'visible';
  focused = true;
  active = {app: 'so.tilo.assistant', conversation: 'conv-1'};
  const r4 = bridge.ingest({
    id: 'reply-4',
    title: 'Assistant',
    words: 'Other thread reply',
    about: {app: 'so.tilo.assistant', record: 'conv-2'},
  });
  assert.equal(r4.delivered, true);
  assert.equal(toasts.length, 3);

  // 5. Focused + visible BUT viewing a different app -> DELIVERED!
  active = {app: 'so.tilo.notes', conversation: 'note-9'};
  const r5 = bridge.ingest({
    id: 'reply-5',
    title: 'Assistant',
    words: 'While in Notes',
    about: {app: 'so.tilo.assistant', record: 'conv-1'},
  });
  assert.equal(r5.delivered, true);
  assert.equal(toasts.length, 4);

  bridge.dispose();
});

test('createNotificationBridge handles click, dismissal, silent record removal, and strictly-one native vs toast delivery', async () => {
  const nativeCreated = [];
  class FakeNotification {
    static permission = 'granted';
    constructor(title, opts) {
      this.title = title;
      this.opts = opts;
      this.closed = false;
      this.onclick = null;
      this.onclose = null;
      nativeCreated.push(this);
    }
    close() {
      if (this.closed) return;
      this.closed = true;
      // Real browsers fire onclose even on programmatic `.close()`.
      this.onclose?.();
    }
  }

  let focusCalls = 0;
  const openedTargets = [];
  const answers = [];
  const toasts = [];
  const doc = {visibilityState: 'hidden', hasFocus: () => false, addEventListener() {}, removeEventListener() {}};
  const win = {focus() { focusCalls++; }, addEventListener() {}, removeEventListener() {}};

  const bridge = createNotificationBridge({
    doc,
    win,
    NotificationCtor: FakeNotification,
    getActiveContext: () => ({app: 'so.tilo.notes', conversation: ''}),
    onOpenTarget: target => openedTargets.push(target),
    onToast: spec => {
      toasts.push(spec);
      return {close() {}};
    },
    sendAnswer: ans => answers.push(ans),
  });

  // Strictly ONE notification via native Notification API (zero toasts) even across repeated syncs.
  const recA = {id: 'n-click', title: 'Chat', words: 'Ping', about: {app: 'so.tilo.chat', record: 'chan-1'}};
  const recB = {id: 'n-dismiss', title: 'Chat', words: 'FYI', about: {app: 'so.tilo.chat', record: 'chan-2'}};
  const recC = {id: 'n-remove', title: 'Assistant', words: 'Done', about: {app: 'so.tilo.assistant', record: 'conv-9'}};

  bridge.sync([recA, recB, recC]);
  bridge.sync([recA, recB, recC]); // duplicate sync must not re-fire
  assert.equal(nativeCreated.length, 3);
  assert.equal(toasts.length, 0, 'native path must never double-notify with in-app toast');
  assert.equal(bridge.unreadCount(), 3);

  // 1. Click -> focuses window, opens target app/resource, sends 'opened' answer ONLY (no 'dismissed').
  nativeCreated[0].onclick();
  assert.equal(focusCalls, 1);
  assert.equal(openedTargets.length, 1);
  assert.equal(openedTargets[0].slug, 'chat');
  assert.equal(openedTargets[0].record, 'chan-1');
  assert.equal(nativeCreated[0].closed, true);
  assert.deepEqual(answers.map(a => [a.id, a.by]), [['n-click', 'opened']]);

  // 2. User dismissal -> sends 'dismissed' answer.
  nativeCreated[1].onclose();
  assert.deepEqual(answers.map(a => [a.id, a.by]), [['n-click', 'opened'], ['n-dismiss', 'dismissed']]);

  // 3. Record removal -> closes open notification WITHOUT sending a click or dismiss answer.
  bridge.sync([]);
  assert.equal(nativeCreated[2].closed, true);
  assert.equal(bridge.openCount(), 0);
  assert.equal(bridge.unreadCount(), 0);
  assert.deepEqual(
    answers.map(a => [a.id, a.by]),
    [['n-click', 'opened'], ['n-dismiss', 'dismissed']],
    'record removal must close open notification without sending click/dismiss answer',
  );

  // 4. When native permission is not granted, strictly ONE in-app toast is created (zero native Notifications).
  FakeNotification.permission = 'denied';
  bridge.ingest({id: 'n-toast-only', title: 'Tasks', words: 'Assigned', about: {app: 'so.tilo.tasks', record: 't-1'}});
  assert.equal(nativeCreated.length, 3);
  assert.equal(toasts.length, 1);

  bridge.dispose();
});

test('Browser page search distinguishes a missing receiver from a pending or refused lookup', async () => {
  const app = 'so.tilo.browser';
  const resource = 'tl:so.tilo.browser:pages/oak';
  const messages = parseMessages(readFileSync(new URL('../locales/de-DE.ftl', import.meta.url), 'utf8'));
  let answer = {rows:[]};
  let receipt = {state:'succeeded'};
  const sent = [];
  const client = createWorkspaceClient({actions:{
    async catalogue() { return answer; },
    async once(target, arg) { sent.push([target, arg]); return receipt; },
  }});
  try {
    for (const [action, argument, pattern] of [
      ['find_page_text', {text:'oak'}, /Seitensuche.*Browsers/],
      ['find_in_page', {text:'oak'}, /Seitensuche.*Browsers/],
      ['open_library', {section:'history'}, /Verlauf.*unvollständig/],
      ['open_library', {section:'bookmarks'}, /Lesezeichen.*unvollständig/],
      ['set_library_filter', {query:'oak'}, /Bibliotheksfilter/],
      ['clear_library_filter', {}, /Bibliotheksfilter/],
    ]) {
      const options = action.startsWith('find') ? {resource} : {};
      await assert.rejects(client.invoke(app, action, argument, options), error => {
        const text = browserCommandFailure({action, argument}, error, messages);
        assert.match(text, pattern);
        assert.doesNotMatch(text, /oak|keine Treffer|keine Seiten|keine Lesezeichen/i);
        assert.doesNotMatch(formatFriendlyError(action, error.message), /embedded pages/i);
        return true;
      });
    }
    assert.deepEqual(sent, []);
    const action = 'find_page_text';
    const feedback = error => browserCommandFailure({action}, error, messages);
    assert.match(feedback({code:'denied',message:'not offered'}), /abgelehnt/);
    assert.match(feedback(new Error('permission denied: not offered')), /abgelehnt/);
    assert.match(feedback(new Error('Workspace actions are not connected')), /Verbindung/);
    assert.match(feedback(new Error('not-supported')), /Seitensuche/);
    assert.equal(feedback(new Error('waiting for the app surface')), null);
    assert.equal(feedback(new Error('networkerror')), null);
    assert.equal(feedback(new Error('Action status unknown on host')), null);
    assert.equal(browserCommandFailure({action:'visit'}, new Error('not-supported'), messages), null);
    assert.match(formatFriendlyError(action, 'permission denied: not offered'), /permission/);
    assert.match(formatFriendlyError(action, 'waiting for the app surface'), /app version/);
    assert.match(formatFriendlyError(action, 'networkerror'), /connection/);

    const target = {provider:app, address:{resource, action}};
    const later = Promise.withResolvers();
    answer = later.promise;
    const arg = {text:'oak'};
    const result = client.invoke(app, action, arg, {resource});
    assert.deepEqual(sent, []);
    later.resolve({rows:[{target}]});
    await result;
    assert.deepEqual(sent, [[target,arg]]);
    receipt = {state:'failed', error:{code:'refused'}};
    await assert.rejects(client.invoke(app, action, arg, {resource}), e => /abgelehnt/.test(feedback(e)));
    receipt = {state:'cancelled'};
    await assert.rejects(client.invoke(app, action, arg, {resource}), e => /abgebrochen/.test(feedback(e)));
    receipt = {state:'failed', error:{code:'unknown-action', message:'No such action'}};
    await assert.rejects(client.invoke(app, action, arg, {resource}), e => /Seitensuche/.test(feedback(e)));
    assert.deepEqual(sent, [[target,arg],[target,arg],[target,arg],[target,arg]]);
  } finally { client.dispose(); }
});

test('A bare window search explains the missing presenter and restores a visible stop', () => {
  const feedback = [];
  const focused = [];
  const menu = {querySelector: () => ({focus() { focused.push('summary'); }})};
  const button = {
    dataset:{a:'search'},
    focus() { focused.push('button'); },
    closest: () => null,
  };
  const show = text => feedback.push(text);
  const messages = parseMessages(readFileSync(new URL('../locales/de-DE.ftl', import.meta.url), 'utf8'));
  explainWindowSearch(button, messages, show);
  button.closest = selector => selector.startsWith('details') ? menu : null;
  explainWindowSearch(button, null, show);
  button.closest = selector => selector.includes('[data-ev]') ? button : null;
  explainWindowSearch(button, messages, show);
  assert.deepEqual(focused, ['button', 'summary']);
  assert.deepEqual(feedback, ['Die Suche ist in dieser Ansicht nicht verfügbar.', 'Search isn’t available in this view.']);
});

test('formatFriendlyError distinguishes unavailable actions from permission denials, and helpers parse routes/panes', () => {
  assert.match(
    formatFriendlyError('run', 'Action "foo" is not offered on "so.tilo.tasks" for this caller'),
    /isn’t available/i,
  );
  assert.match(
    formatFriendlyError('delete', 'permission denied: viewer may not invoke delete'),
    /don’t have permission/i,
  );
  assert.doesNotMatch(
    formatFriendlyError('open', 'TypeError: Cannot read properties of undefined (reading "handle")'),
    /TypeError|Cannot read properties/i,
  );
  assert.doesNotMatch(
    formatFriendlyError('open', 'so.tilo.shell is no tilolang app installed here'),
    /tilolang app installed here/i,
  );
  assert.doesNotMatch(formatFriendlyError('read', 'api.catalogue is not a function'), /api\.|function/i);
  assert.equal(resolveSettingsPane('models'), 'agent_models');
  assert.equal(resolveSettingsPane('accounts'), 'accounts');
  assert.equal(resolveSettingsPane('workspace'), 'workspace');
  assert.equal(resolveSettingsPane('users'), 'users');
  assert.equal(resolveSettingsPane('permissions'), 'permissions');
  assert.equal(parseWorkspaceHash('#/w/ws-42?invite=abc'), 'ws-42');
  assert.equal(parseWorkspaceHash('#/w/team%20alpha/so.tilo.chat'), 'team alpha');
  assert.equal(parseWorkspaceHash('#/me/settings'), '');
  assert.deepEqual([...EXTRA_EMBED_PACKAGES], ['tasks', 'notes', 'browser', 'files', 'calendar']);
  assert.deepEqual(
    extractReadingRecord({records: [{absent: true}, {value: {devices: [{id: 'd1'}]}}]}),
    {devices: [{id: 'd1'}]},
  );
});

test('hydratePlatformReadings stages settings/governance/devices readings, computes may_invite accurately, and keeps identity separate from membership', async () => {
  const staged = new Map();
  const engine = {
    mod: {
      web_set_reading(_handle, resource, json) {
        staged.set(resource, JSON.parse(json));
        return JSON.stringify({ok: true, body: ''});
      },
    },
  };
  let allowInvite = false;
  const peer = {
    workspace: 'ws-9',
    workspaceName: 'Studio',
    userPublicKey: 'pk-ada',
    live: {publisherId: '42'.repeat(32)},
    member: {label: 'Ada', colour: '#5474d6'},
    membership: {
      async mayInvite() { return allowInvite; },
      async list() {
        return {
          workspace: 'ws-9',
          name: 'Studio',
          members: [
            {member: 'pk-bo', name: 'Bo', role: 'owner', administrator: false, self: false},
            {member: 'pk-ada', name: 'Ada', role: 'editor', administrator: false, self: true},
          ],
        };
      },
    },
    actions: {
      async read(app, record) {
        if (app === 'tilo.workspace' && record === 'workspace/members') {
          return {records: [{value: {people: [{actor: {member: {person: 'pk-bo'}}, name: 'Bo'}]}}]};
        }
        if (app === 'tilo.workspace' && record === 'workspace/access') {
          return {
            records: [{
              value: {
                known: true,
                workspaces: [{id: 'ws-9', name: 'Studio', grants: []}],
                governance: {
                  workspace: 'ws-9',
                  name: 'Studio',
                  can_administer: false,
                  can_invite: true,
                },
              },
            }],
          };
        }
        if (app === 'tilo.workspace' && record === 'workspace/content') {
          return {records: [{value: {file_bytes: 10485760, member_bytes: 0, hourly_bytes: 0, refusals: []}}]};
        }
        if (app === 'tilo.accounts') {
          return {records: [{value: {accounts: [{id: 'acc-1', name: 'Work Mail'}], connected: [], connections: []}}]};
        }
        if (app === 'so.tilo.devices' && record === 'devices') {
          return {records: [{value: {devices: [{id: 'dev-1', label: 'Laptop', online: true, local: false}]}}]};
        }
        if (app === 'so.tilo.settings' && record === 'devices/' + '42'.repeat(32) + '/settings/continuity') {
          return {records: [{value: {enabled: true, app_continuations: false}}]};
        }
        return {records: []};
      },
    },
  };
  const client = createWorkspaceClient(peer);

  await hydratePlatformReadings({engine, handle: 1, client});
  assert.equal(staged.get('workspace/access')?.governance?.can_invite, false);
  assert.equal(staged.get('workspace/access')?.governance?.can_administer, false);
  assert.equal(staged.get('session:people')?.may_invite, false);
  assert.equal(staged.get('session:people')?.me?.name, 'Ada');
  assert.equal(staged.get('session:people')?.me?.user_key, 'pk-ada');
  assert.equal(staged.get('workspace/content')?.file_bytes, 10485760);
  assert.equal(staged.get('accounts')?.accounts?.[0]?.id, 'acc-1');
  assert.deepEqual(staged.get('session:invite'), {link: '', ticket: ''});
  assert.ok(Array.isArray(staged.get('session:privacy')?.capabilities));
  assert.ok(staged.has('settings/appearance'));
  assert.deepEqual(staged.get('devices/{device}/settings/continuity'), {enabled: true, app_continuations: false});
  assert.equal(staged.has('settings/continuity'), false);
  assert.equal(staged.get('session:devices')?.devices?.[0]?.id, 'dev-1');

  // Re-check when mayInvite flips to true.
  allowInvite = true;
  peer.live.publisherId = '43'.repeat(32);
  await hydratePlatformReadings({engine, handle: 1, client});
  assert.equal(staged.get('devices/{device}/settings/continuity'), null);
  assert.equal(staged.get('workspace/access')?.governance?.can_invite, true);
  assert.equal(staged.get('session:people')?.may_invite, true);
  client.dispose();
});

test('browser identity actions reach tilo.device/devices directly and propagate read -> refusal -> recovery', async () => {
  const calls = [];
  let mode = 'ok';
  const peer = {
    actions: {
      async catalogue() {
        return {
          rows: [
            {provider: 'tilo.device', address: {resource: 'tilo.device/devices', action: 'identities'}},
            {provider: 'tilo.device', address: {resource: 'tilo.device/devices', action: 'useIdentity'}},
            {provider: 'tilo.device', address: {resource: 'tilo.device/devices', action: 'removeIdentity'}},
          ],
        };
      },
      async once(target, argument) {
        calls.push({target, argument});
        if (mode === 'denied') {
          return {state: 'failed', error: {code: 'permission-denied', message: 'Device refused identity read'}};
        }
        return {
          state: 'succeeded',
          output: {value: JSON.stringify([{identity_id: 'id-1', display_name: 'Ada', active: true}])},
        };
      },
    },
  };
  const client = createWorkspaceClient(peer);

  // 1. Successful device identity read reaches `tilo.device/devices#identities` directly.
  const first = await client.invoke('tilo.device', 'identities', {}, {resource: 'tilo.device/devices'});
  assert.equal(calls[0].target.provider, 'tilo.device');
  assert.equal(calls[0].target.address.resource, 'tilo.device/devices');
  assert.equal(calls[0].target.address.action, 'identities');
  assert.equal(first.value[0].identity_id, 'id-1');

  // 2. Refusal/denial fails cleanly (no auto-replay) so Settings clears stale `s.identities`.
  mode = 'denied';
  await assert.rejects(
    () => client.invoke('tilo.device', 'identities', {}, {resource: 'tilo.device/devices'}),
    /Device refused identity read/,
  );
  assert.equal(calls.length, 2);

  // 3. Recovery succeeds once device permits again.
  mode = 'ok';
  const recovered = await client.invoke('tilo.device', 'identities', {}, {resource: 'tilo.device/devices'});
  assert.equal(recovered.value[0].identity_id, 'id-1');
  assert.equal(calls.length, 3);
  client.dispose();
});

test('hydratePlatformReadings clears stale workspace/access grants and admin flags on absent, denied, or unsupported reads without fabricating from membership.list', async () => {
  const writes = [];
  const toasts = [];
  const engine = {
    mod: {
      web_set_reading(_handle, resource, payload) {
        writes.push({resource, payload});
        return JSON.stringify({ok: true});
      },
    },
  };
  let accessMode = 'admin';
  const peer = {
    userPublicKey: 'pk-owner',
    member: {label: 'Ada', colour: '#5474d6'},
    membership: {
      async mayInvite() { return true; },
      async list() {
        return {
          workspace: 'ws-1',
          name: 'Studio',
          members: [{member: 'pk-owner', name: 'Ada', role: 'owner', administrator: true, self: true}],
        };
      },
    },
    actions: {
      async read(app, record) {
        if (app === 'tilo.workspace' && record === 'workspace/members') {
          return {records: [{value: {people: [{actor: {member: {person: 'pk-owner'}}, name: 'Ada'}]}}]};
        }
        if (app === 'tilo.workspace' && record === 'workspace/access') {
          if (accessMode === 'admin') {
            return {
              records: [{
                value: {
                  known: true,
                  workspaces: [{
                    id: 'ws-1',
                    name: 'Studio',
                    grants: [{id: 'g-1', holder: 'Scout', allows: 'Read files', can_revoke: true}],
                  }],
                  governance: {
                    workspace: 'ws-1',
                    name: 'Studio',
                    can_administer: true,
                    can_grant: true,
                    can_transfer: true,
                    can_invite: true,
                  },
                },
              }],
            };
          }
          if (accessMode === 'absent') {
            return {absent: true, records: []};
          }
          if (accessMode === 'denied') {
            const err = new Error('Permission denied reading workspace/access');
            err.code = 'permission-denied';
            throw err;
          }
          if (accessMode === 'unsupported') {
            const err = new Error('Action not offered by host');
            err.code = 'not-offered';
            throw err;
          }
        }
        return {records: []};
      },
    },
  };
  const client = createWorkspaceClient(peer);

  // 1. Initial admin read stages grant + admin flags.
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  const accessWrites = () => writes.filter(w => w.resource === 'workspace/access');
  assert.equal(accessWrites().length, 1);
  const firstVal = JSON.parse(accessWrites()[0].payload);
  assert.equal(firstVal.governance.can_administer, true);
  assert.equal(firstVal.workspaces[0].grants[0].id, 'g-1');

  // 2. Subsequent absent read clears stale grants and can_administer to "null" (never fabricates from membership.list).
  accessMode = 'absent';
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.equal(accessWrites().length, 2);
  assert.equal(accessWrites()[1].payload, 'null');

  // 3. Re-stage admin, then permission-denied clears to "null", warns via toast, and never fabricates admin powers.
  accessMode = 'admin';
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  accessMode = 'denied';
  toasts.length = 0;
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.equal(accessWrites().at(-1).payload, 'null');
  assert.equal(toasts.length, 1);
  assert.match(toasts[0], /permission/i);

  // 4. Unsupported host clears to "null" without fabricating admin powers and without a permission-denied toast.
  accessMode = 'unsupported';
  toasts.length = 0;
  await hydratePlatformReadings({engine, handle: 1, client, onToast: m => toasts.push(m)});
  assert.equal(accessWrites().at(-1).payload, 'null');
  assert.equal(toasts.length, 0);

  client.dispose();
});

test('collectWorkspaceRecords forgets revoked docs including the last readable doc, handles per-key timeouts, and commits only on apply', async () => {
  const {collectWorkspaceRecords, isHydrationRelevantApp} = await import('./tilolang-view.mjs');
  let storeEntries = [
    {record: 'reader-a/tl.so.tilo.notes.Note/n-1~0', document: 'aa11'},
    {record: 'reader-a/tl.so.tilo.notes.Note/n-2~0', document: 'bb22'},
  ];
  let failTransient = false;
  let timeoutDocKey = '';
  let nullDocKey = '';
  const client = {
    async read(app, record, opts) {
      if (failTransient) throw new Error('network timeout');
      if (app === 'store:so.tilo.notes' && opts?.answer === 'listing') {
        return {records: storeEntries.map(e => ({record: e.record}))};
      }
      if (app === 'so.tilo.notes' && opts?.answer === 'document') {
        if (timeoutDocKey && record === timeoutDocKey) {
          throw new Error('document read timed out');
        }
        if (nullDocKey && record === nullDocKey) {
          return null;
        }
        const hit = storeEntries.find(e => e.record === record);
        return {records: hit ? [{record: hit.record, document: hit.document}] : []};
      }
      return {records: []};
    },
  };
  const hydratedDocKeys = new Map();
  const watchedApps = new Set(['so.tilo.notes']);

  // 1. Initial read loads both private docs; hydratedDocKeys updates only when commit() runs.
  const first = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.deepEqual([...first.byId.keys()].sort(), [
    'reader-a/tl.so.tilo.notes.Note/n-1~0',
    'reader-a/tl.so.tilo.notes.Note/n-2~0',
  ]);
  assert.deepEqual(first.forget, []);
  assert.equal(hydratedDocKeys.size, 0, 'must not commit hydratedDocKeys before web_hydrate succeeds');
  first.commit();

  // 2. Transient listing failure never forgets previously hydrated docs.
  failTransient = true;
  const transient = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.deepEqual(transient.forget, []);
  transient.commit();
  failTransient = false;

  // 3. Partial failure: n-1 is authoritatively omitted from listing while n-2 document read times out.
  //    Must forget n-1 and retain n-2; if apply fails (no commit), the next refresh retries forgetting n-1.
  storeEntries = [storeEntries[1]];
  timeoutDocKey = 'reader-a/tl.so.tilo.notes.Note/n-2~0';
  const failedApply = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.deepEqual(failedApply.forget, ['reader-a/tl.so.tilo.notes.Note/n-1~0']);
  assert.equal(failedApply.byId.size, 0);
  // Simulate web_hydrate returning ok: false (do NOT call commit).
  const retryAfterFailedApply = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.deepEqual(retryAfterFailedApply.forget, ['reader-a/tl.so.tilo.notes.Note/n-1~0']);
  retryAfterFailedApply.commit();
  assert.deepEqual([...hydratedDocKeys.get('so.tilo.notes')], ['reader-a/tl.so.tilo.notes.Note/n-2~0']);
  timeoutDocKey = '';

  // 3b. A null/non-array reading for a still-listed doc preserves it rather than forgetting it.
  nullDocKey = 'reader-a/tl.so.tilo.notes.Note/n-2~0';
  const nullRead = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.deepEqual(nullRead.forget, []);
  nullRead.commit();
  assert.deepEqual([...hydratedDocKeys.get('so.tilo.notes')], ['reader-a/tl.so.tilo.notes.Note/n-2~0']);
  nullDocKey = '';

  // 4. Authoritative refresh revokes the last readable doc (empty listing) -> forgets n-2.
  storeEntries = [];
  const lastRevoked = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.notes',
    watchedApps,
    client,
    hydratedDocKeys,
  });
  assert.equal(lastRevoked.byId.size, 0);
  assert.deepEqual(lastRevoked.forget, ['reader-a/tl.so.tilo.notes.Note/n-2~0']);
  lastRevoked.commit();
  assert.equal(hydratedDocKeys.get('so.tilo.notes').size, 0);

  // 5. Personal root (`so.tilo.settings`) is never forgotten.
  const settingsRes = await collectWorkspaceRecords({
    resolvedAppId: 'so.tilo.settings',
    watchedApps: new Set(['so.tilo.settings']),
    client,
    hydratedDocKeys,
  });
  assert.deepEqual(settingsRes.forget, []);

  // 6. Governance / policy / membership changes trigger hydration even for unrelated app names.
  assert.equal(isHydrationRelevantApp('so.tilo.notes', watchedApps), true);
  assert.equal(isHydrationRelevantApp('workspace/access', watchedApps), true);
  assert.equal(isHydrationRelevantApp('tilo.workspace', watchedApps), true);
  assert.equal(isHydrationRelevantApp('governance', watchedApps), true);
  assert.equal(isHydrationRelevantApp('so.tilo.clocks', watchedApps), false);
});

test('concurrent membership reads share one refusal but respect each caller’s error handling', async t => {
  let calls = 0;
  const client = createWorkspaceClient({actions: {
    async read() {
      calls++;
      throw new Error('permission denied');
    },
  }});
  t.after(() => client.dispose());
  for (const strictFirst of [true, false]) {
    const read = throwOnError => client.read('tilo.workspace', 'workspace/members', {throwOnError});
    const results = await Promise.allSettled([read(strictFirst), read(!strictFirst)]);
    const [strict, soft] = strictFirst ? results : results.reverse();
    assert.equal(strict.status, 'rejected');
    assert.match(strict.reason.message, /permission denied/);
    assert.deepEqual(soft, {status: 'fulfilled', value: null});
  }
  assert.equal(calls, 2);
});

test('a waiting read and a joined read never replace the current reading', async t => {
  const client = createWorkspaceClient({actions: {
    async read(app, record, options) { return options; },
  }});
  t.after(() => client.dispose());
  const options = [{after: 'a', waitMs: 200}, {after: 'b', waitMs: 200}, {joined: true}, {}];
  const results = await Promise.all(options.map(opts => client.read('so.tilo.notes', 'n', opts)));
  assert.deepEqual(results, options);
});

test('onChanges notifies open panes when the workspace refuses a removed member', async t => {
  let changesCalls = 0;
  const client = createWorkspaceClient({actions: {
    landed() {
      return {woke: Promise.resolve(), cancel() {}};
    },
    async changes(cursor) {
      changesCalls += 1;
      if (cursor === null) return {cursor: 'c1', changed: []};
      throw Object.assign(new Error('the person is not a member of this workspace'), {code: 'refused'});
    },
  }});
  t.after(() => client.dispose());
  const received = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('timed out waiting for refusal change event')), 2000);
    client.onChanges(changed => {
      clearTimeout(timer);
      resolve(changed);
    });
  });
  assert.equal(changesCalls >= 2, true);
  assert.deepEqual(received, [{app: 'workspace/access', reason: 'refused'}]);
});

test('an open assistant clears unavailable providers and accepts a later model reading', async t => {
  const values = new Map();
  const engine = {mod: {web_set_reading(_handle, key, value) {
    values.set(key, JSON.parse(value));
    return JSON.stringify({ok: true});
  }}};
  let mode = 'configured';
  const client = createWorkspaceClient({actions: {
    async read(app) {
      if (app !== 'tilo.models' || ['absent', 'fallback', 'refused'].includes(mode)) return {records: []};
      if (mode === 'denied') throw new Error('Permission denied');
      return {records: [{value: {providers: [{id: mode, configured: true}]}}]};
    },
    async catalogue() {
      const row = {provider: 'tilo.models', address: {resource: 'tilo.models', action: 'list'}};
      return {rows: [row]};
    },
    async once() {
      if (mode === 'fallback') {
        return {state: 'succeeded', output: {value: JSON.stringify({providers: [{id: mode}]})}};
      }
      return {state: 'failed', error: {message: 'Permission denied'}};
    },
  }});
  t.after(() => client.dispose());
  for (mode of ['configured', 'denied', 'restored', 'absent', 'fallback', 'refused']) {
    await hydratePlatformReadings({engine, handle: 1, client});
    if (['denied', 'absent', 'refused'].includes(mode)) {
      assert.equal(values.get('models'), null);
    } else {
      assert.equal(values.get('models')?.providers[0]?.id, mode);
    }
  }
});

test('a refusal on the first change read withdraws a cached note before the next wake', async t => {
  const {collectWorkspaceRecords, isHydrationRelevantApp} = await import('./tilolang-view.mjs');
  const app = 'so.tilo.notes';
  const watchedApps = new Set([app]);
  const hydratedDocKeys = new Map();
  const refused = () => Object.assign(new Error('membership ended'), {code: 'refused'});
  let removed = false;
  const client = createWorkspaceClient({actions: {
    async read(provider, key, {answer}) {
      if (!removed) return {records: [answer === 'listing' ? {record: 'note'} : {document: 'aa11'}]};
      if (provider === 'store:' + app) throw refused();
      throw new Error('resource lookup timed out');
    },
    async changes() { throw refused(); },
    landed() { return {woke: new Promise(() => {}), release() {}}; },
  }});
  t.after(() => client.dispose());
  const refresh = () => collectWorkspaceRecords({resolvedAppId: app, watchedApps, client, hydratedDocKeys});
  (await refresh()).commit();
  assert.deepEqual([...hydratedDocKeys.get(app)], ['note']);
  removed = true;
  const events = [];
  client.onChanges(changed => events.push(...changed));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(events.length, 1);
  assert.ok(isHydrationRelevantApp(events[0].app, watchedApps));
  const next = await refresh();
  assert.deepEqual(next.forget, ['note']);
  next.commit();
  assert.equal(hydratedDocKeys.get(app).size, 0);
});

test('a malformed listing cannot withdraw cached notes', async () => {
  const {collectWorkspaceRecords} = await import('./tilolang-view.mjs');
  const app = 'so.tilo.notes';
  const hydratedDocKeys = new Map([[app, new Set(['note'])]]);
  const next = await collectWorkspaceRecords({
    resolvedAppId: app, watchedApps: new Set([app]), hydratedDocKeys,
    client: {async read() { return {records: null}; }},
  });
  assert.deepEqual(next.forget, []);
  next.commit();
  assert.deepEqual([...hydratedDocKeys.get(app)], ['note']);
});

test('shell recovery-words request stays browser-local, surfaces non-secret fallback toast when unavailable, and never leaks errors', async () => {
  const {runRecoveryWordsRequest} = await import('./host.mjs');
  const toasts = [];
  let opened = 0;

  const ok = await runRecoveryWordsRequest(async () => {
    opened += 1;
    return {shown: true};
  }, msg => toasts.push(msg));
  assert.deepEqual(ok, {shown: true});
  assert.equal(opened, 1);
  assert.deepEqual(toasts, []);

  for (const reason of ['cancelled', 'busy']) {
    await runRecoveryWordsRequest(async () => ({shown: false, reason}), msg => toasts.push(msg));
  }
  assert.deepEqual(toasts, [], 'cancelling or repeating a request does not report a missing key');

  const missing = await runRecoveryWordsRequest(async () => ({shown: false, reason: 'no-local-root'}), msg => toasts.push(msg));
  assert.deepEqual(missing, {shown: false, reason: 'no-local-root'});
  assert.equal(toasts.length, 1);
  assert.match(toasts[0], /does not hold a local recovery key/i);

  const secret = 'abandon ability able about above absent absorb abstract absurd abuse access accident';
  const failed = await runRecoveryWordsRequest(async () => { throw new Error(secret); }, msg => toasts.push(msg));
  assert.deepEqual(failed, {shown: false, reason: 'error'});
  assert.equal(toasts.length, 2);
  assert.ok(!toasts[1].includes('abandon'), 'error toast never echoes secret words');
});

test('live clocks wake at the next visible change and stop when the last timer expires', () => {
  const clocks = [];
  const timers = [];
  const surface = {querySelectorAll: selector => selector.includes('data-zone') ? clocks : selector.includes('data-at') ? timers : []};
  const reading = {textContent: ''};
  const ring = {
    setAttribute(name, value) { this[name] = value; },
    classList: {toggle(name, active) { this[name] = active; }},
  };
  const timer = {
    dataset: {at: '90', total: '60'},
    querySelector: selector => selector === '.w-countdown-value' ? reading : ring,
  };
  assert.equal(refreshTimeWidgets(surface, 'en', 89500), null);
  timers.push(timer);
  assert.equal(refreshTimeWidgets(surface, 'en', 89500), 500);
  assert.equal(reading.textContent, '0:01');
  assert.equal(ring.classList.urgent, true);
  assert.equal(refreshTimeWidgets(surface, 'en', 90000), null);
  assert.equal(reading.textContent, '0:00');
  assert.equal(ring.classList.urgent, false);
  assert.equal(Number(ring['stroke-dashoffset']), 100);
  assert.equal(ring['stroke-opacity'], '0');
  timer.dataset.at = '120';
  assert.equal(refreshTimeWidgets(surface, 'en', 90000), 1000);
  assert.equal(Number(ring['stroke-dashoffset']), 50);
  assert.equal(ring['stroke-opacity'], '1');
  timer.dataset.at = '90';
  clocks.push({dataset: {zone: 'UTC'}, querySelector: () => ({})});
  assert.equal(refreshTimeWidgets(surface, 'en', 90000), 30000);
  timer.dataset.total = '0';
  assert.equal(refreshTimeWidgets(surface, 'en', 3815250), 750);
  assert.equal(reading.textContent, '1:02:05');
});

test('Enter and typing in the new line form a single signed passage edit', () => {
  const edit = (index, before, text) => ({resource: 'note', action: 'edit-block', _note: {field:'body'},
    argument: {block: 'body.' + index, before, text}});
  const split = edit(0, 'Elm', 'Elm\n');
  const typed = mergePendingEdits([split], [edit(1, '', 'Oak')]);
  assert.deepEqual(typed, [edit(0, 'Elm', 'Elm\nOak')]);
  assert.deepEqual(mergePendingEdits(typed, [edit(0, 'Elm\nOak', 'ElmOak')]), [edit(0, 'Elm', 'ElmOak')]);
});

test('pending field writes retain their typed values and original destinations', () => {
  const edit = {app: 'calendar', workspace: 'hall', resource: 'event',
    action: 'edit-text', argument: {field: 'location', value: 'East'}};
  const title = {...edit, argument: {field: 'title', value: 'Setup'}};
  const other = [{resource: 'other'}, {workspace: 'studio'}, {app: 'tasks'}, {provider: 'other'}]
    .map(scope => ({...edit, ...scope}));
  const flag = {...edit, action: 'edit-flag', argument: {field: 'busy', value: true}};
  const clear = {...edit, argument: {field: 'location', value: ''}};
  const free = {...flag, argument: {field: 'busy', value: false}};
  const pending = mergePendingEdits([edit, title, flag], other);
  assert.deepEqual(mergePendingEdits(pending, [clear, free]), [title, ...other, clear, free]);
});

test('pending edits stay ordered across cancellation, calls and unidentified writes', () => {
  const first = {resource: 'event', action: 'edit-text', argument: {field: 'title', value: 'Setup'}};
  const last = {...first, argument: {field: 'title', value: 'Cleanup'}};
  for (const step of [{resource: 'event', action: 'cancel'},
    {...first, call_id: 'one'}, {...first, argument: {value: 'No field'}},
    {...first, argument: {field: '', value: 'Empty key'}}, {...first, resource: ''}]) {
    const pending = mergePendingEdits([first], [step, step]);
    assert.deepEqual(mergePendingEdits(pending, [last]), [first, step, step, last]);
  }
});

test('pending Calendar field edits keep the latest invocation on either side of a command', () => {
  const resource = 'tl:so.tilo.calendar:events/meetup';
  const edit = (invocation, field, value) => ({resource, invocation, opens:false,
    resource_params:[], action:'edit-text', argument:{field, value}});
  const title = edit('1', '5b3dmvgx', 'Garden setup');
  const place = edit('2', 'mvt5vjkt', 'East hall');
  const rename = edit('3', '5b3dmvgx', 'Garden meetup');
  assert.deepEqual(mergePendingEdits([title], [place, rename]), [place, rename]);
  const command = {...place, action:'edit', argument:{text:'Reserve the hall'}};
  assert.deepEqual(mergePendingEdits([command], [command]), [command, command]);
  for (const step of [{...place, call_id:'2'}, {...title, action:'invite'},
    {...place, opens:true}, {...place, resource_params:['value']},
    {...place, argument:{...place.argument, before:'Room 2'}}, {...place, resource:' '}]) {
    assert.deepEqual(mergePendingEdits([title, step], [rename]), [title, step, rename]);
  }
});

test('pending passages retain their original text and cannot consume calls or format changes', () => {
  const peer = {};
  const resource = 'tl:so.tilo.notes:notes/map';
  const draft = {peer, workspace:'hall', person:'Ada', record:resource, field:'body'};
  const edit = (before, text) => ({resource, action:'edit-block', _note:draft,
    argument:{block:'body.0', before, text}});
  const start = edit('East', 'East ');
  const end = edit('East ', 'East hall');
  assert.deepEqual(mergePendingEdits([start], [end]), [edit('East', 'East hall')]);
  for (const change of [{call_id:'1'}, {action:'delete-block'}, {provider:'other'},
    {workspace:'other'}, {app:'other'}, {resource:'other'}, {resource:''},
    {_note:{...draft, peer:{}}}, {_note:{...draft, person:'Sam'}},
    {_note:{...draft, record:'other'}}, {_note:{...draft, field:'other'}},
    {_note:{...draft, sequence:{refused:true}}}]) {
    const next = {...end, ...change};
    assert.deepEqual(mergePendingEdits([start], [next]), [start, next]);
  }
  for (const argument of [{...end.argument, heading:2}, {...end.argument, block:'title.0'},
    {...end.argument, before:'West'}, {before:'East ', text:'East room'}]) {
    const next = {...end, argument};
    assert.deepEqual(mergePendingEdits([start], [next]), [start, next]);
  }
  const call = {...start, call_id:'2'};
  assert.deepEqual(mergePendingEdits([call], [end]), [call, end]);
});

function switchFixture(record = 'settings/appearance', field = 'high_contrast') {
  const input = {
    dataset:{record:'root-test', k:'preference'}, checked:false,
    setAttribute(name, value) { this[name] = value; },
    removeAttribute(name) { delete this[name]; },
  };
  const notices = [];
  const page = {epoch:1, workspace:'studio', person:'anya', attached:true};
  const switches = settingSwitches({contains: el => page.attached && el === input},
    edit => edit.epoch === page.epoch && edit.workspace === page.workspace && edit.person === page.person, text => notices.push(text));
  const click = () => {
    // The native checkbox activation (Space or pointer) precedes the click handler.
    input.checked = !input.checked;
    const call = {app:'so.tilo.settings.sections', resource:record,
      action:'set-' + field.replaceAll('_', '-'), argument:{value:input.checked}};
    const sent = [];
    switches.activate(input, page, cmd => {
      sent.push(cmd);
      return {ok:true, pressed:[call]};
    }, () => assert.fail('a write is still pending'));
    assert.deepEqual(sent, [{kind:'toggle', level:'root', key:'preference', checked:input.checked}]);
    return switches.write(call);
  };
  async function hydrate(value) {
    const engine = {mod:{web_set_reading(_handle, key, json) {
      if (key === record) input.checked = JSON.parse(json)?.[field] ?? false;
      return '{"ok":true}';
    }}};
    const client = {async read(_app, key) {
      if (key === record && value instanceof Error) throw value;
      return key === record && value != null ? {records:[{value:{[field]:value}}]} : null;
    }};
    await hydratePlatformReadings({engine, client, handle:1, settingReading:record => switches.reading(record, {...page})});
    switches.paint();
  }
  return {input, notices, switches, click, hydrate, page};
}

test('bound switch keeps the pending choice, rolls back refusal and distinguishes unavailable from off', async () => {
  const {input, notices, switches, click, hydrate} = switchFixture();
  const first = click();
  await hydrate(false);
  assert.equal(input.checked, true);
  assert.equal(input['aria-busy'], 'true');
  switches.finish(first, true);
  assert.equal(input.checked, false);
  assert.equal(input['aria-busy'], undefined);
  await hydrate(false);
  assert.equal(input.indeterminate, false);
  switches.finish(click(), false);
  await hydrate(true);
  assert.equal(input.checked, true);
  assert.equal(switches.preview({mode:'dark'}).high_contrast, true);
  switches.finish(click(), true);
  assert.equal(input.checked, true);
  await hydrate(null);
  assert.equal(input.checked, true);
  assert.equal(input.indeterminate, true);
  assert.equal(notices.length, 1);
  await hydrate(true);
  assert.equal(input.indeterminate, false);
  assert.equal(input.checked, true);
});

test('bound switch ignores older answers, stale reads and a different mount or workspace', async () => {
  const {input, switches, click, hydrate, page} = switchFixture('settings/accessibility', 'sticky_keys');
  const first = click();
  switches.finish(first, false);
  const stale = switches.reading('settings/accessibility');
  const second = click();
  stale({sticky_keys:true});
  switches.finish(first, true);
  assert.equal(input.checked, false);
  assert.equal(input['aria-busy'], 'true');
  switches.finish(second, false);
  await hydrate(false);
  assert.equal(input.checked, false);
  assert.equal(input['aria-busy'], undefined);
  for (const change of [{epoch:2}, {workspace:'other'}, {attached:false}]) {
    const edit = click();
    switches.finish(edit, false);
    const late = switches.reading('settings/accessibility');
    Object.assign(page, change);
    input.checked = false;
    late({sticky_keys:true});
    assert.equal(input.checked, false);
  }
});

test('bound switch ignores reordered reads, releases confirmed state and recovers after a thrown read', async () => {
  const {input, switches, click, hydrate, notices, page} = switchFixture();
  switches.finish(click(), false);
  const old = switches.reading('settings/appearance', {...page});
  await hydrate(true);
  old({high_contrast:false}, () => assert.fail('obsolete reading published'));
  assert.equal(input.checked, true);
  input.checked = false;
  switches.paint();
  assert.equal(input.checked, false);
  switches.finish(click(), false);
  await hydrate(new Error('offline'));
  assert.equal(input.indeterminate, true);
  assert.equal(notices.length, 1);
  await hydrate(false);
  assert.equal(input.indeterminate, false);
  assert.equal(input.checked, false);
  const late = switches.reading('settings/appearance', {...page});
  switches.dispose();
  late({high_contrast:true}, () => assert.fail('published after disposal'));
});

test('bound switches on one record settle independently in the existing command queue', async () => {
  const switches = settingSwitches({contains:() => true}, () => true, () => assert.fail());
  const inputs = ['high-contrast', 'reduce-motion'].map(key => ({
    dataset:{k:key, record:'root-test'}, checked:false,
    setAttribute(name, value) { this[name] = value; },
    removeAttribute(name) { delete this[name]; },
  }));
  let queue = Promise.resolve();
  const sent = [];
  function click(input, refused) {
    input.checked = !input.checked;
    switches.activate(input, {}, cmd => {
      const call = {resource:'settings/appearance', app:'so.tilo.settings.sections',
        action:'set-' + cmd.key, argument:{value:cmd.checked}};
      queue = queue.then(() => {
        sent.push([cmd.key, cmd.checked]);
        switches.finish(switches.write(call), refused);
      });
      return {ok:true, pressed:[call]};
    }, () => assert.fail());
  }
  click(inputs[0], true);
  click(inputs[1], false);
  click(inputs[0], false);
  await queue;
  assert.deepEqual(sent, [['high-contrast',true], ['reduce-motion',true], ['high-contrast',false]]);
  switches.reading('settings/appearance', {})({high_contrast:false, reduce_motion:true});
  assert.deepEqual(inputs.map(i => [i.checked, i.indeterminate]), [[false,false],[true,false]]);
});

test('bound switch keeps missing reads distinct after confirmation and cannot follow another person', async () => {
  const {input, switches, click, hydrate, page} = switchFixture();
  switches.finish(click(), false);
  await hydrate(true);
  await hydrate(null);
  assert.equal(input.checked, true);
  assert.equal(input.indeterminate, true);
  await hydrate(false);
  assert.equal(input.checked, false);
  assert.equal(input.indeterminate, false);
  const old = switches.reading('settings/appearance', {...page});
  page.person = 'boris';
  old({high_contrast:true}, () => assert.fail('cross-person reading'));
  assert.equal(switches.preview({mode:'dark'}).high_contrast, false);
  switches.paint();
  assert.equal(input.checked, false);
});

test('bound switch ignores previews, detached settlements, and commands for other resources', () => {
  const {switches, input, click, page} = switchFixture();
  input.closest = () => ({inert:true});
  switches.activate(input, page, () => assert.fail('preview dispatched'), () => assert.fail());
  input.closest = () => null;
  const other = {app:'so.tilo.settings.sections', resource:'settings/other',
    action:'set-high-contrast', argument:{value:false}};
  switches.activate(input, page, () => ({ok:true, pressed:[other]}), () => assert.fail());
  assert.equal(switches.write(other), undefined);
  const pending = click();
  page.attached = false;
  switches.finish(pending, true);
  assert.equal(input.checked, true);
  switches.dispose();
  page.attached = true;
  switches.finish(pending, true);
  assert.equal(input.checked, true);
  switches.activate(input, page, () => assert.fail('disposed switch dispatched'), () => assert.fail());
});

test('bound slider ignores late completions and reads from before settlement or teardown', () => {
  const attrs = new Map();
  const input = {
    dataset:{a:'edit', k:'scale', record:'root-page'}, type:'range', min:'0.8', max:'1.6',
    defaultValue:'1', value:'1', get valueAsNumber() { return Number(this.value); },
    closest:() => null, classList:{contains:() => false},
    style:{getPropertyValue:() => '', setProperty() {}},
    getAttribute:name => attrs.get(name), setAttribute:(name,value) => attrs.set(name,value),
    removeAttribute:name => attrs.delete(name), toggleAttribute:(name,on) => on ? attrs.set(name,'') : attrs.delete(name),
  };
  const notices = [];
  const controls = settingSwitches({contains:el => el === input}, () => true, e => notices.push(e));
  const record = 'settings/appearance';
  const render = value => {
    input.value = input._tiloAppVal = String(value);
    input.setAttribute('aria-valuetext', String(value));
    controls.paint();
  };
  const move = value => {
    const call = {call_id:String(value), app:'so.tilo.settings.sections', resource:record,
      action:'set-text-scale', argument:{value}};
    input.value = String(value);
    const preview = controls.range(input, {}, [call]);
    render(value);
    preview();
    return controls.write(call);
  };
  render(1);
  const first = move(1.05);
  const second = move(1.1);
  const early = controls.reading(record);
  controls.finish(second, false);
  early({text_scale:1}, () => render(1));
  assert.equal(input.value,'1.1');
  assert.ok(attrs.has('aria-busy'));
  const stale = controls.reading(record);
  controls.reading(record)({text_scale:1.15}, () => render(1.15));
  stale({text_scale:1}, () => assert.fail());
  controls.finish(first, true);
  assert.equal(input.value,'1.15');
  assert.ok(!attrs.has('aria-busy'));
  controls.reading(record)({text_scale:'missing'}, () => render(1));
  assert.equal(input.value,'1.15');
  assert.equal(notices.length,1);
  const last = move(1.2);
  const detached = controls.reading(record);
  controls.dispose();
  detached({text_scale:1.6}, () => assert.fail());
  controls.finish(last, true);
  assert.equal(input.value,'1.2');
});

test('a refused entry is available to copy but does not follow a reused list control', () => {
  const entry = value => ({nodeType:1, tagName:'INPUT', value,
    classList:{contains: type => type === 'entry'}, dataset:{k:'child', a:'edit', record:'root'}});
  const first = entry('Count maps');
  const next = entry('');
  const parent = {childNodes:[first]};
  first.replaceWith = node => { parent.childNodes[0] = node; };
  const sent = [];
  const refuse = cmd => { sent.push(cmd.text); return {ok:false}; };
  sendBoundEdit(first, refuse);
  assert.equal(first.value, 'Count maps');
  first.value += ' tomorrow';
  sendBoundEdit(first, refuse);
  assert.deepEqual(sent, ['Count maps']);
  morphChildren(parent, {childNodes:[next]}, first, true);
  assert.equal(parent.childNodes[0], next);
  assert.equal(next.value, '');
  next.value = 'Pack frames';
  sendBoundEdit(next, refuse);
  assert.deepEqual(sent, ['Count maps', 'Pack frames']);
  // A normal bound title can be corrected after a validation refusal.
  const title = entry('Hike');
  title.dataset.field = 'title';
  sendBoundEdit(title, refuse);
  title.value = 'Hike on Saturday';
  sendBoundEdit(title, (cmd, options) => {
    assert.equal(options.editor, title);
    assert.equal(options.debounceForward, true);
    assert.equal(cmd.mode, 'edit');
    sent.push(cmd.text);
    return {ok:true};
  });
  assert.deepEqual(sent.slice(-2), ['Hike', 'Hike on Saturday']);
});

test('a later workspace read failure does not report a failed calculator action', async () => {
  const app = 'so.tilo.calculator';
  const address = {resource:'tl:so.tilo.calculator', action:'calculate'};
  const target = {provider:app, address};
  const calls = [], notices = [], staged = new Map();
  let refused = '';
  const client = createWorkspaceClient({actions:{
    async catalogue() { return {rows:[{target}]}; },
    async once(to, args) {
      calls.push({to, args});
      return {state:'succeeded', output:{value:'{"result":"39"}'}};
    },
    async read(provider, record) {
      if (provider === 'tilo.workspace' && record === refused) {
        throw Object.assign(new Error('no such action is offered'), {code:'unknown_action'});
      }
      return {records:[]};
    },
  }});
  const engine = {mod:{web_set_reading(_handle, key, value) {
    staged.set(key, JSON.parse(value));
    return '{"ok":true}';
  }}};
  const read = () => hydratePlatformReadings({engine, handle:1, client, onToast:notice => notices.push(notice)});
  const args = {expr:'13*3', in_degrees:false, answer:0, memory:0};
  try {
    const out = await client.invoke(app, 'calculate', args, {resource:'tl:so.tilo.calculator:root-4ny5ora6'});
    assert.deepEqual(out.value, {result:'39'});
    await read();
    assert.deepEqual(notices, []);
    refused = 'workspace/members';
    await read();
    assert.equal(staged.get(refused), null);
    assert.equal(notices.length, 1);
    assert.match(notices[0], /workspace members/i);
    assert.doesNotMatch(notices[0], /action/i);
    refused = 'workspace/access';
    await read();
    assert.equal(staged.get(refused), null);
    assert.equal(notices.length, 2);
    assert.match(notices[1], /workspace permissions/i);
    assert.doesNotMatch(notices[1], /action/i);
    refused = '';
    await read();
    assert.equal(notices.length, 2);
    assert.deepEqual(calls, [{to:target, args}]);
  } finally { client.dispose(); }
});

test('a named link, bare desktop and app entry keep their own workspace intent', async () => {
  const {chosenRoute, initialRoute} = await import('../entry.mjs');
  const origin = 'https://studio.example';
  const home = {workspace: 'press', name: 'Print Studio', host: {origin}, app: 'so.tilo.notes'};
  const chosen = {workspace: 'books', origin};
  const press = {workspace: 'press', workspaceName: home.name, userPublicKey: 'artist'};
  const books = {workspace: 'books', workspaceName: 'Book Club', userPublicKey: 'artist'};
  const location = new URL(origin + '/#/w/press/so.tilo.notes');
  const explicit = {mode: 'desktop', target: {scope: {kind: 'workspace', host: origin, workspace: 'press'}, app: home.app}};
  const link = {parse(url) { assert.equal(url, location.href); return explicit; }};
  const request = {location, home, chosen, mode: 'desktop', link};
  assert.equal(chosenRoute(request), null);
  const pinned = initialRoute(request);
  assert.equal(pinned.target.app, home.app);
  const root = {};
  const shell = workspacePresentation(root);
  const first = shell.choose(pinned.target.scope.workspace);
  const client = createWorkspaceClient(press, {route: pinned});
  assert.equal(first.present(client, false), false, 'rail alone is not a visible app');
  assert.equal(root.workspace, undefined);
  assert.equal(first.present(client, true), true);
  assert.equal(root.workspace, 'Print Studio');

  const bare = {...request, location: new URL(origin)};
  const remembered = chosenRoute(bare);
  assert.equal(remembered.target.scope.workspace, 'books');
  assert.equal(chosenRoute({...bare, mode: 'app'}), null);
  assert.deepEqual(initialRoute({...bare, mode: 'app'}).target, pinned.target);

  const next = shell.choose(remembered.target.scope.workspace);
  assert.equal(root.workspace, undefined);
  assert.notEqual(root.arrival, 'done');
  assert.equal(next.present(null, true), false);
  assert.equal(next.present(client, true), false, 'still looking at the previous workspace');
  const missing = createWorkspaceClient({}, {route: remembered});
  assert.equal(missing.workspace, 'books', 'a route fallback is not a peer reading');
  assert.equal(next.present(missing, true), false);
  assert.equal(next.present(createWorkspaceClient({workspace: ''}), true), false);
  assert.notEqual(root.arrival, 'done');
  const late = Promise.resolve().then(() => next.present(createWorkspaceClient(books), true));
  assert.equal(await late, true);
  assert.equal(root.workspace, 'Book Club');
  assert.equal(root.arrival, 'done');

  // A new selection supersedes even a late response for the same earlier id.
  const old = shell.choose('press');
  const pending = Promise.resolve().then(() => old.present(client, true));
  shell.choose('books');
  const selected = shell.choose('press');
  assert.equal(await pending, false);
  old.unavailable();
  assert.equal(root.arrival, 'open');
  assert.equal(selected.present(client, true), true);
  assert.equal(root.workspace, 'Print Studio');
  shell.dispose();
  assert.equal(selected.present(client, true), false);
});

test('an empty or different destination stops before the workspace UI mounts', t => {
  const status = {};
  const dataset = {};
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'document');
  t.after(() => {
    if (saved) Object.defineProperty(globalThis, 'document', saved);
    else delete globalThis.document;
  });
  globalThis.document = {
    body: {}, documentElement: {dataset}, getElementById: id => id === 'status' ? status : null,
    defaultView: {fetch: async () => ({ok:false})},
  };
  const route = {target: {scope: {kind: 'workspace', workspace: 'press'}}};
  for (const workspace of [undefined, '', 'books']) {
    Object.assign(dataset, {arrival: 'done', entry: 'open', workspace: 'Book Club'});
    assert.equal(mountWebShell({route, peer: {workspace}}), null);
    assert.deepEqual(dataset, {arrival: 'stopped', entry: 'failed'});
    assert.match(status.textContent, /workspace/);
  }
});

test('Browser labels can return without opening a frame or confirming a workspace', async () => {
  const {mountWindowGroup, takeWindowGroup} = await import('./window-tabs.mjs');
  const app = 'so.tilo.browser';
  const peer = {
    workspace: 'press', workspaceName: 'Print Studio', userPublicKey: 'artist', actions: {},
    resourceScope: {workspace: 'press', origin: 'https://studio.example', hostDevice: 'studio'},
    getSnapshot: () => ({phase: 'ready', deviceId: 'desk',
      health: {transport: {authenticated: true, phase: 'connected'}}}),
  };
  const memory = new Map();
  const win = {
    crypto: globalThis.crypto, fetch: async () => ({ok: false}),
    ResizeObserver: class { observe() {} disconnect() {} },
    performance: {getEntriesByType: () => [{type: 'reload'}]},
    sessionStorage: {
      getItem: key => memory.get(key), removeItem: key => memory.delete(key),
      setItem: (key, value) => memory.set(key, value),
    },
  };
  const doc = {
    defaultView: win,
    createElement: () => ({
      dataset: {}, classList: {add() {}, toggle() {}},
      append() {}, remove() {}, addEventListener() {}, setAttribute() {},
    }),
  };
  let bar, visits = 0;
  async function render(saved) {
    let ready;
    const drawn = new Promise(resolve => { ready = resolve; });
    let group;
    group = mountWindowGroup({
      container: {ownerDocument: doc, append() {}}, client: {peer}, app, saved,
      mayOpen: async () => true, changed() { if (group?.readings().length) ready(); },
      mount(_panel, controls) {
        bar = controls;
        return {addressReady: () => true, canRepeatAddress: () => false, submitAddress() { visits++; }, setVisible() {}, dispose() {}};
      },
    });
    await drawn;
    return group;
  }
  const first = await render(null);
  const sites = ['paper', 'ink', 'wood', 'press', 'proof', 'book'];
  for (const [index, site] of sites.entries()) {
    if (index) {
      const beside = first.readings().find(tab => tab.focused).key;
      assert.equal(first.session({action: 'open-app', resource: 'desktop:chrome', argument: {app, beside}}), true);
    }
    const address = 'https://' + site + '.example';
    bar.onAddress(address, address);
  }
  const labels = group => group.readings().map(({title, focused}) => [title, focused]);
  const before = labels(first);
  assert.equal(before.length, sites.length);
  sites.forEach((site, index) => assert.ok(before[index][0].includes(site + '.example')));
  assert.equal(before.at(-1)[1], true);
  const saved = takeWindowGroup(win);
  first.dispose();
  const root = {};
  const destination = workspacePresentation(root).choose('press');
  const restored = await render(saved);
  assert.deepEqual(labels(restored), before);
  assert.equal(visits, 0, 'restoring captions must not navigate');
  assert.equal(destination.present(null, true), false);
  assert.notEqual(root.arrival, 'done');
  assert.equal(destination.present(createWorkspaceClient(peer), true), true);
  assert.equal(root.workspace, 'Print Studio');
  restored.dispose();
});

test('a quick entry survives its suggestion row but never follows another target', () => {
  const element = (tagName, cls, dataset, childNodes = []) => ({
    nodeType:1, tagName, classList:{contains:name => name === cls}, dataset, childNodes,
    firstElementChild:childNodes[0], matches:() => false, hasAttribute:() => false,
    getAttributeNames:() => [],
  });
  const entry = changes => {
    const input = element('INPUT', 'entry', {
      k:'draft', a:'edit', entryCancel:'', lvl:'root', workspace:'a', record:'one', field:'title', ...changes,
    });
    input.type = 'text';
    return element('DIV', 'w-input-hint', {}, [input]);
  };
  const hint = () => element('DIV', 'w-row', {k:'suggestion'});
  const original = entry();
  const editor = original.firstElementChild;
  const children = [original];
  const parent = {
    childNodes:children,
    get lastChild() { return children.at(-1); },
    insertBefore(node, before) {
      children.splice(before ? children.indexOf(before) : children.length, 0, node);
      node.remove = () => children.splice(children.indexOf(node), 1);
    },
  };
  original.remove = () => children.splice(children.indexOf(original), 1);
  const paint = (...childNodes) => morphChildren(parent, {childNodes}, editor, false);
  paint(hint(), entry());
  assert.equal(children[1], original);
  paint(entry());
  assert.equal(children[0], original);
  assert.equal(children[0].childNodes[0], editor);
  for (const change of [{k:'other'}, {record:'two'}, {field:'body'}, {workspace:'b'}, {lvl:'detail'}]) {
    const replacement = entry(change);
    paint(replacement);
    assert.equal(children[0], replacement);
    paint(entry());
    assert.notEqual(children[0], replacement);
  }
  paint();
  assert.equal(children.length, 0);
});

test('uploadFile reports acknowledged bytes and aborts a cancelled file between chunks', async () => {
  const file = new Blob([new Uint8Array(150000)]);
  let appended = 0, aborted = false;
  const client = createWorkspaceClient({actions:{put:{
    async begin(size) { assert.equal(size,file.size); return {upload:1}; },
    async append(id, offset, data) {
      assert.equal(offset,appended);
      appended += atob(data).length;
    },
    async abort() { aborted = true; },
    async finish() { throw Error('Unexpected completion'); },
  }}});
  try {
    let seen = 0;
    await assert.rejects(client.uploadFile(file, {
      current:() => !seen,
      progress:bytes => { seen = bytes; },
    }));
    assert.ok(aborted && seen > 0 && seen < file.size);
    assert.equal(seen,appended);
  } finally {
    client.dispose();
  }
});
