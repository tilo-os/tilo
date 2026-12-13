import test from 'node:test';
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import {launch, serve} from '../../../../../tools/web/chrome.mjs';

test('a focused edit stays with its note when another note reuses the control', async t => {
  const server = await serve(fileURLToPath(new URL('../', import.meta.url)));
  t.after(() => server.close());
  const browser = await launch();
  t.after(() => browser.close());
  const tab = await browser.tab();
  await tab.navigate(server.url + '/shell/client.mjs');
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
  const server = await serve(fileURLToPath(new URL('../', import.meta.url)));
  t.after(() => server.close());
  const browser = await launch();
  t.after(() => browser.close());
  const tab = await browser.tab();
  await tab.navigate(server.url + '/shell/client.mjs');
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
