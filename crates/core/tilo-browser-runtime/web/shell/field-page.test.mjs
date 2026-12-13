import test from 'node:test';
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import {mkdtempSync, mkdirSync, writeFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {launch, serve} from '../../../../../tools/web/chrome.mjs';

async function fixture(t, engineModule) {
  const root = mkdtempSync(join(tmpdir(), 'tilo-forward-'));
  mkdirSync(join(root, 'tilolang-web'));
  writeFileSync(join(root, 'index.html'), '<!doctype html><body></body>');
  writeFileSync(join(root, 'tilolang-web/apps.json'), '{}');
  writeFileSync(join(root, 'tilolang-web/tilolang_web.js'), engineModule ?? `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok: true, handle: 1, body:
        '<button data-ev="press" data-k="start">Start</button><button data-ev="press" data-k="later">Later</button>'});
    }
    export function web_act(handle, raw) {
      const key = JSON.parse(raw).key;
      return JSON.stringify({ok: true, pressed: [{app: 'so.tilo.notes', action: key, call_id: key}]});
    }
    export function web_answer_call(handle, id) {
      const pressed = id === 'start' ? [{app: 'so.tilo.notes', action: 'follow', call_id: 'follow'}] : [];
      return JSON.stringify({ok: true, pressed});
    }
    export function web_close_app() {}
  `);
  const server = await serve(root, {also: [fileURLToPath(new URL('../', import.meta.url))]});
  let browser;
  t.after(async () => {
    await browser?.close();
    await server.close();
    rmSync(root, {recursive: true, force: true});
  });
  browser = await launch();
  const tab = await browser.tab();
  await tab.navigate(server.url + '/index.html');
  return tab;
}

test('a focused edit stays with its note when another note reuses the control', async t => {
  const tab = await fixture(t);
  const results = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    return ['input', 'textarea'].map(tag => {
      const surface = document.createElement('div');
      document.body.append(surface);
      function render(id, text) {
        const next = document.createElement('div');
        const field = document.createElement(tag);
        field.dataset.k = 'title';
        field.dataset.record = id;
        field.dataset.field = 'title';
        field.defaultValue = text;
        next.append(field);
        morphChildren(surface, next, document.activeElement, false);
        return surface.firstChild;
      }
      const first = render('one', 'First');
      first.focus();
      first.value = 'Draft';
      first.setSelectionRange(2, 2);
      const refreshed = render('one', 'First');
      const kept = refreshed === document.activeElement && refreshed.value === 'Draft' && refreshed.selectionStart === 2;
      const second = render('two', 'Second');
      return {kept, value: second.value, oldFocus: document.activeElement === first};
    });
  })()`);
  assert.deepEqual(results, Array(2).fill({kept: true, value: 'Second', oldFocus: false}));
});

test('a focused composer draft never crosses channel, thread, or state-field switches', async t => {
  const tab = await fixture(t);
  const results = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const surface = document.createElement('div');
    document.body.append(surface);
    function render(record, field, text) {
      const next = document.createElement('div');
      const composer = document.createElement('textarea');
      composer.dataset.k = 'composer';
      if (record != null) composer.dataset.record = record;
      if (field != null) composer.dataset.field = field;
      composer.textContent = text;
      next.append(composer);
      morphChildren(surface, next, document.activeElement, true);
      return surface.firstChild;
    }

    // Channel 1: focused composer preserves live typing across same-channel re-renders.
    const ch1 = render('chan-1', null, '');
    ch1.focus();
    ch1.value = 'Draft for channel one';
    ch1.setSelectionRange(5, 5);
    const ch1Refreshed = render('chan-1', null, '');
    const keptInChannel = ch1Refreshed === document.activeElement
      && ch1Refreshed.value === 'Draft for channel one'
      && ch1Refreshed.selectionStart === 5;

    // Switching to Channel 2 (unbound composer with new data-record) drops focus and draft.
    const ch2 = render('chan-2', null, '');
    const channelSwitchClean = ch2 !== ch1
      && document.activeElement !== ch1
      && ch2.value === '';

    // Switching from Channel 2 to a Thread (state-bound composer) drops focus and draft.
    ch2.focus();
    ch2.value = 'Draft for channel two';
    const thread = render('thread-1', 'Typed', '');
    const threadSwitchClean = thread !== ch2
      && document.activeElement !== ch2
      && thread.value === '';

    // Switching state fields on the same resource (e.g. Assistant Main draft -> Thread draft)
    // also replaces the focused composer and clears the draft.
    const main = render('assistant-root', 'Main draft', '');
    main.focus();
    main.value = 'Main chat draft';
    const subThread = render('assistant-root', 'Thread draft', '');
    const stateFieldSwitchClean = subThread !== main
      && document.activeElement !== main
      && subThread.value === '';

    return {keptInChannel, channelSwitchClean, threadSwitchClean, stateFieldSwitchClean};
  })()`);
  assert.deepEqual(results, {
    keptInChannel: true,
    channelSwitchClean: true,
    threadSwitchClean: true,
    stateFieldSwitchClean: true,
  });
});

test('a resumed workspace call finishes before the next press', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const calls = [];
    let ready;
    const mounted = new Promise(resolve => { ready = resolve; });
    const pane = mountTilolangApp({
      container: document.body, appDir: 'apps/tl/notes', appId: 'so.tilo.notes',
      client: {
        onChanges() { return () => {}; },
        async invoke(app, action) { calls.push(action); return {value: null}; },
      },
      onReady: ready,
    });
    try {
      await Promise.race([mounted, new Promise(resolve => setTimeout(resolve, 2000))]);
      for (const key of ['start', 'later']) pane.surface.querySelector('[data-k="' + key + '"]').click();
      await new Promise(resolve => setTimeout(resolve, 0));
      return calls;
    } finally { pane.dispose(); }
  })()`);
  assert.deepEqual(result, ['start', 'follow', 'later']);
});

test('slow channel creation retains in-progress draft, routes early first send once to daemon ID, and never steals focus after switching away', async t => {
  const channelEngine = `
    let activeChannel = 'tl:so.tilo.chat:chan-existing-1';
    let hydratedDaemonChannel = false;
    let draft = '';
    function renderBody() {
      return '<button data-ev="press" data-k="new-channel">New text channel</button>'
        + '<button data-a="open" data-open="tl:so.tilo.chat:chan-existing-1" data-k="open-existing">Existing</button>'
        + '<textarea data-a="edit" data-k="composer" data-record="' + activeChannel + '">' + draft + '</textarea>'
        + '<button data-ev="press" data-k="send">Send</button>'
        + '<button data-ev="press" data-k="add-origin">Add origin</button>';
    }
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok: true, handle: 1, body: renderBody()});
    }
    export function web_hydrate(handle, raw) {
      const parsed = JSON.parse(raw);
      const docs = Array.isArray(parsed) ? parsed : (parsed.documents || []);
      if (docs.some(([id]) => id === 'chat-root-doc')) hydratedDaemonChannel = true;
      return JSON.stringify({ok: true, body: renderBody()});
    }
    export function web_act(handle, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'open' && cmd.open) {
        activeChannel = cmd.open;
        draft = '';
        return JSON.stringify({ok: true, body: renderBody(), pressed: []});
      }
      if (cmd.kind === 'show_made' && cmd.opens && Array.isArray(cmd.resources) && cmd.resources[0]) {
        if (!hydratedDaemonChannel) return JSON.stringify({ok: false, message: 'show_made ran before hydrate'});
        activeChannel = cmd.resources[0];
        draft = '';
        return JSON.stringify({ok: true, body: renderBody(), pressed: []});
      }
      if (cmd.kind === 'edit' && cmd.key === 'composer') {
        draft = cmd.text;
        return JSON.stringify({ok: true, body: renderBody(), pressed: []});
      }
      if (cmd.key === 'new-channel') {
        activeChannel = 'tl:so.tilo.chat:root-conv0001/i1';
        draft = '';
        return JSON.stringify({
          ok: true,
          body: renderBody(),
          pressed: [{
            resource: 'tl:so.tilo.chat:conversations-root',
            action: 'new-channel',
            argument: {name: 'design'},
            opens: true,
            provisional: 'root-conv0001/i1',
          }],
        });
      }
      if (cmd.key === 'send') {
        const body = draft;
        draft = '';
        return JSON.stringify({
          ok: true,
          body: renderBody(),
          pressed: [{
            resource: activeChannel,
            action: 'send',
            argument: {
              to: activeChannel,
              body,
              url: activeChannel,
              note: activeChannel,
              linked: 'tl:so.tilo.notes:root-conv0001/i1',
            },
            resource_params: ['to', 'note', 'linked'],
            opens: false,
          }],
        });
      }
      if (cmd.key === 'add-origin') {
        return JSON.stringify({
          ok: true,
          body: renderBody(),
          pressed: [{
            resource: 'tl:so.tilo.chat:chan-existing-1',
            action: 'add-origin',
            argument: {url: 'tl:so.tilo.chat:root-conv0001/i1'},
            resource_params: [],
            opens: false,
          }],
        });
      }
      return JSON.stringify({ok: true, body: renderBody(), pressed: []});
    }
    export function web_close_app() {}
  `;

  await t.test('retains draft and focus when create settles before Send', async sub => {
    const tabA = await fixture(sub, channelEngine);
    const resA = await tabA.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const within = (p, label) => Promise.race([
        p,
        new Promise((_, reject) => setTimeout(() => reject(new Error('timeout waiting for ' + label)), 3000)),
      ]);
      const invocations = [];
      let daemonCreated = false;
      let releaseCreate;
      let createStarted;
      const createInFlight = new Promise(r => { createStarted = r; });
      const createBarrier = new Promise(r => { releaseCreate = r; });
      let sendDone;
      const sendSettled = new Promise(r => { sendDone = r; });
      let ready;
      const mounted = new Promise(r => { ready = r; });
      const pane = mountTilolangApp({
        container: document.body,
        appDir: 'apps/tl/chat',
        appId: 'so.tilo.chat',
        client: {
          onChanges() { return () => {}; },
          async read(provider, key, opts) {
            if (!daemonCreated) return {records: []};
            if (provider === 'store:so.tilo.chat' && opts?.answer === 'listing') {
              return {records: [{record: 'chat-root-doc'}]};
            }
            if (provider === 'so.tilo.chat' && key === 'chat-root-doc') {
              return {records: [{record: 'chat-root-doc', document: 'aa11'}]};
            }
            return {records: []};
          },
          async invoke(app, action, arg, opts) {
            invocations.push({app, action, arg, resource: opts?.resource ?? null});
            if (action === 'new-channel') {
              createStarted();
              await createBarrier;
              daemonCreated = true;
              return {value: null, resources: ['tl:so.tilo.chat:chan-daemon-42']};
            }
            if (action === 'send') {
              sendDone();
              return {value: null, resources: ['tl:so.tilo.chat:chan-daemon-42/msg-1']};
            }
            return {value: null, resources: []};
          },
        },
        onReady: ready,
      });
      try {
        await within(mounted, 'mounted');
        pane.surface.querySelector('[data-k="new-channel"]').click();
        await within(createInFlight, 'createInFlight');
        const provComposer = pane.surface.querySelector('[data-k="composer"]');
        provComposer.focus();
        provComposer.value = 'Draft typed during create';
        provComposer.setSelectionRange(11, 11);
        provComposer.dispatchEvent(new Event('input', {bubbles: true}));
        releaseCreate();
        const deadline = Date.now() + 3000;
        while (pane.surface.querySelector('[data-k="composer"]')?.dataset?.record !== 'tl:so.tilo.chat:chan-daemon-42') {
          if (Date.now() > deadline) {
            throw new Error('composer never switched to daemon channel: ' + pane.surface.querySelector('[data-k="composer"]')?.dataset?.record);
          }
          await new Promise(r => setTimeout(r, 5));
        }
        const promoted = pane.surface.querySelector('[data-k="composer"]');
        const retainedDraft = promoted.value;
        const retainedFocus = document.activeElement === promoted;
        const retainedCaret = promoted.selectionStart;
        pane.surface.querySelector('[data-k="send"]').click();
        await within(sendSettled, 'sendSettled');
        return {retainedDraft, retainedFocus, retainedCaret, invocations};
      } finally { pane.dispose(); }
    })()`);
    assert.equal(resA.retainedDraft, 'Draft typed during create');
    assert.equal(resA.retainedFocus, true);
    assert.equal(resA.retainedCaret, 11);
    assert.equal(resA.invocations.length, 2);
    assert.equal(resA.invocations[1].action, 'send');
    assert.equal(resA.invocations[1].resource, 'tl:so.tilo.chat:chan-daemon-42');
    assert.equal(resA.invocations[1].arg.to, 'tl:so.tilo.chat:chan-daemon-42');
    assert.equal(resA.invocations[1].arg.body, 'Draft typed during create');
  });

  await t.test('routes early Send pressed before create settles once to the daemon channel ID', async sub => {
    const tabB = await fixture(sub, channelEngine);
    const resB = await tabB.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const within = (p, label) => Promise.race([
        p,
        new Promise((_, reject) => setTimeout(() => reject(new Error('timeout waiting for ' + label)), 3000)),
      ]);
      const invocations = [];
      let daemonCreated = false;
      let releaseCreate;
      let createStarted;
      const createInFlight = new Promise(r => { createStarted = r; });
      const createBarrier = new Promise(r => { releaseCreate = r; });
      let sendDone;
      const sendSettled = new Promise(r => { sendDone = r; });
      let ready;
      const mounted = new Promise(r => { ready = r; });
      const pane = mountTilolangApp({
        container: document.body,
        appDir: 'apps/tl/chat',
        appId: 'so.tilo.chat',
        client: {
          onChanges() { return () => {}; },
          async read(provider, key, opts) {
            if (!daemonCreated) return {records: []};
            if (provider === 'store:so.tilo.chat' && opts?.answer === 'listing') {
              return {records: [{record: 'chat-root-doc'}]};
            }
            if (provider === 'so.tilo.chat' && key === 'chat-root-doc') {
              return {records: [{record: 'chat-root-doc', document: 'aa11'}]};
            }
            return {records: []};
          },
          async invoke(app, action, arg, opts) {
            invocations.push({app, action, arg, resource: opts?.resource ?? null});
            if (action === 'new-channel') {
              createStarted();
              await createBarrier;
              daemonCreated = true;
              return {value: null, resources: ['tl:so.tilo.chat:chan-daemon-42']};
            }
            if (action === 'send') {
              sendDone();
              return {value: null, resources: ['tl:so.tilo.chat:chan-daemon-42/msg-1']};
            }
            return {value: null, resources: []};
          },
        },
        onReady: ready,
      });
      try {
        await within(mounted, 'mounted');
        pane.surface.querySelector('[data-k="new-channel"]').click();
        await within(createInFlight, 'createInFlight');
        const provComposer = pane.surface.querySelector('[data-k="composer"]');
        provComposer.focus();
        provComposer.value = 'root-conv0001/i1';
        provComposer.dispatchEvent(new Event('input', {bubbles: true}));
        pane.surface.querySelector('[data-k="send"]').click();
        releaseCreate();
        await within(sendSettled, 'sendSettled');
        return {invocations, finalRecord: pane.surface.querySelector('[data-k="composer"]')?.dataset?.record ?? null};
      } finally { pane.dispose(); }
    })()`);
    assert.equal(resB.invocations.length, 2);
    assert.equal(resB.invocations[0].action, 'new-channel');
    assert.equal(resB.invocations[1].action, 'send');
    assert.equal(resB.invocations[1].resource, 'tl:so.tilo.chat:chan-daemon-42');
    assert.equal(resB.invocations[1].arg.to, 'tl:so.tilo.chat:chan-daemon-42');
    assert.equal(resB.invocations[1].arg.note, 'tl:so.tilo.chat:chan-daemon-42');
    assert.equal(resB.invocations[1].arg.body, 'root-conv0001/i1');
    assert.equal(resB.invocations[1].arg.url, 'tl:so.tilo.chat:root-conv0001/i1');
    assert.equal(resB.invocations[1].arg.linked, 'tl:so.tilo.notes:root-conv0001/i1');
    assert.equal(resB.finalRecord, 'tl:so.tilo.chat:chan-daemon-42');
  });

  await t.test('failed create suppresses provisional resource calls without blocking text params', async sub => {
    const tabD = await fixture(sub, channelEngine);
    const resD = await tabD.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const within = (p, label) => Promise.race([
        p,
        new Promise((_, reject) => setTimeout(() => reject(new Error('timeout waiting for ' + label)), 3000)),
      ]);
      const invocations = [];
      let rejectCreate;
      let createStarted;
      const createInFlight = new Promise(r => { createStarted = r; });
      const createBarrier = new Promise((_, rej) => { rejectCreate = rej; });
      let originDone;
      const originSettled = new Promise(r => { originDone = r; });
      let ready;
      const mounted = new Promise(r => { ready = r; });
      const pane = mountTilolangApp({
        container: document.body,
        appDir: 'apps/tl/chat',
        appId: 'so.tilo.chat',
        client: {
          onChanges() { return () => {}; },
          async read() { return {records: []}; },
          async invoke(app, action, arg, opts) {
            invocations.push({app, action, arg, resource: opts?.resource ?? null});
            if (action === 'new-channel') {
              createStarted();
              await createBarrier;
            }
            if (action === 'add-origin') {
              originDone();
            }
            return {value: null, resources: []};
          },
        },
        onReady: ready,
      });
      try {
        await within(mounted, 'mounted');
        pane.surface.querySelector('[data-k="new-channel"]').click();
        await within(createInFlight, 'createInFlight');
        const provComposer = pane.surface.querySelector('[data-k="composer"]');
        provComposer.focus();
        provComposer.value = 'Should never send to provisional channel';
        provComposer.dispatchEvent(new Event('input', {bubbles: true}));
        pane.surface.querySelector('[data-k="send"]').click();
        pane.surface.querySelector('[data-k="add-origin"]').click();
        rejectCreate(new Error('permission denied'));
        await within(originSettled, 'originSettled');
        return invocations;
      } finally { pane.dispose(); }
    })()`);
    assert.equal(resD.length, 2);
    assert.equal(resD[0].action, 'new-channel');
    assert.equal(resD[1].action, 'add-origin');
    assert.equal(resD[1].arg.url, 'tl:so.tilo.chat:root-conv0001/i1');
  });

  await t.test('never steals focus when the user switches away before create settles', async sub => {
    const tabC = await fixture(sub, channelEngine);
    const resC = await tabC.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const within = (p, label) => Promise.race([
        p,
        new Promise((_, reject) => setTimeout(() => reject(new Error('timeout waiting for ' + label)), 3000)),
      ]);
      let daemonCreated = false;
      let releaseCreate;
      let createStarted;
      const createInFlight = new Promise(r => { createStarted = r; });
      const createBarrier = new Promise(r => { releaseCreate = r; });
      let hydrateDone;
      const hydratedAfterCreate = new Promise(r => { hydrateDone = r; });
      let ready;
      const mounted = new Promise(r => { ready = r; });
      const pane = mountTilolangApp({
        container: document.body,
        appDir: 'apps/tl/chat',
        appId: 'so.tilo.chat',
        client: {
          onChanges() { return () => {}; },
          async read(provider, key, opts) {
            if (!daemonCreated) return {records: []};
            if (provider === 'store:so.tilo.chat' && opts?.answer === 'listing') {
              return {records: [{record: 'chat-root-doc'}]};
            }
            if (provider === 'so.tilo.chat' && key === 'chat-root-doc') {
              hydrateDone();
              return {records: [{record: 'chat-root-doc', document: 'aa11'}]};
            }
            return {records: []};
          },
          async invoke(app, action) {
            if (action === 'new-channel') {
              createStarted();
              await createBarrier;
              daemonCreated = true;
              return {value: null, resources: ['tl:so.tilo.chat:chan-daemon-42']};
            }
            return {value: null, resources: []};
          },
        },
        onReady: ready,
      });
      try {
        await within(mounted, 'mounted');
        pane.surface.querySelector('[data-k="new-channel"]').click();
        await within(createInFlight, 'createInFlight');
        pane.surface.querySelector('[data-k="open-existing"]').click();
        const existingComposer = pane.surface.querySelector('[data-k="composer"]');
        existingComposer.focus();
        existingComposer.value = 'Typing in existing channel';
        existingComposer.setSelectionRange(6, 6);
        releaseCreate();
        await within(hydratedAfterCreate, 'hydratedAfterCreate');
        await new Promise(r => setTimeout(r, 10));
        const activeAfter = pane.surface.querySelector('[data-k="composer"]');
        return {
          record: activeAfter?.dataset?.record ?? null,
          keptFocus: document.activeElement === existingComposer && activeAfter === existingComposer,
          value: activeAfter?.value ?? null,
          caret: activeAfter?.selectionStart ?? null,
        };
      } finally { pane.dispose(); }
    })()`);
    assert.deepEqual(resC, {
      record: 'tl:so.tilo.chat:chan-existing-1',
      keptFocus: true,
      value: 'Typing in existing channel',
      caret: 6,
    });
  });
});
