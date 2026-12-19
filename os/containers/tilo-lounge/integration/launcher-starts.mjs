// Both entrances use the same installed catalogue and the same desktop actions.
import assert from 'node:assert/strict';
import {click, key, until} from './shell.mjs';

// Exercise the live tab group from the rail test. Opening a window should
// both select the requested tab and give the keyboard back to it.
export async function launcherTabs(tab, press, nativeKey) {
  const windows = `rail.querySelectorAll('.w-ac-item[data-val^="win:"]')`;
  const tabs = `document.querySelectorAll('.w-window-tab [role=tab]')`;
  for (const index of [0, 1]) {
    await key(tab, 'k', 2);
    await until(tab, `document.activeElement.matches('.w-autocomplete input') &&
      ${windows}.length === ${tabs}.length`, 'Search offering each open tab');
    const target = `${windows}[${index}]`;
    assert.equal(await tab.evaluate(`${target}.innerText`), await tab.evaluate(`${tabs}[${index}].innerText`));
    const choice = await tab.evaluate(`'win:' + ${tabs}[${index}].dataset.val`);
    assert.equal(await tab.evaluate(`${target}.dataset.val`), choice);
    const events = index === 0 ? ['pointerdown', 'pointerup', 'click'] : ['click'];
    await tab.evaluate(`{
      window.tabInput = [];
      for (const type of ${JSON.stringify(events)}) document.addEventListener(type, event => {
        if (event.isTrusted) tabInput.push([type, event.target.closest('.w-ac-item')?.dataset.val ?? event.target.tagName]);
      }, {capture: true, once: true});
    }`);
    if (index === 0) {
      // Layout can see Search while Chromium still routes input to the
      // underlying frame. Get the composited view, then wheel the actual list.
      assert.ok(await tab.screenshot(), 'a frame of Search above the Browser');
      const wheel = await tab.evaluate(`(() => {
        const row = ${target};
        const list = row.closest('.w-ac-list');
        const r = row.getBoundingClientRect(), box = list.getBoundingClientRect();
        if (r.top >= box.top && r.bottom <= box.bottom) return null;
        const y = box.y + box.height / 2;
        window.searchScrolled = new Promise(done => list.addEventListener('scroll', () => done(true), {once: true}));
        return {x: box.x + box.width / 2, y, deltaX: 0, deltaY: Math.round(r.y + r.height / 2 - y)};
      })()`);
      if (wheel) {
        await tab.send('Input.dispatchMouseEvent', {type: 'mouseWheel', ...wheel});
        await until(tab, 'window.searchScrolled', 'the Search list scrolling over the Browser');
      }
      assert.ok(await tab.evaluate(`(() => {
        const row = ${target}, r = row.getBoundingClientRect();
        return row.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
      })()`), 'the displayed Search result receives hits at its centre');
      await press(target);
    } else {
      const steps = await tab.evaluate(`[...rail.querySelectorAll('.w-ac-item')].indexOf(${target}) + 1`);
      for (let i = 0; i < steps; i++) await key(tab, 'ArrowDown');
      assert.ok(await tab.evaluate(`document.activeElement === ${target}`));
      await nativeKey('Enter');
    }
    assert.deepEqual(await tab.evaluate('tabInput'), events.map(type => [type, choice]),
      `Search received the activation for tab ${index + 1}`);
    await until(tab, `!rail.querySelector('.w-autocomplete') && document.activeElement === ${tabs}[${index}] &&
      document.activeElement.ariaSelected === 'true' && !document.activeElement.closest('[inert]')`,
      `tab ${index + 1} active and uncovered`);
  }
}

export async function launcherStarts(tab, url) {
  const size = (width, height) => tab.send('Emulation.setDeviceMetricsOverride',
    {width, height, deviceScaleFactor: 1, mobile: false});
  await size(1200, 800);
  await tab.navigate(url + '/blank.html?app=assistant');
  await tab.waitFor('location.pathname === "/blank.html" && !!document.body');
  await tab.evaluate(`import('/v/previous/shell/host.mjs').then(({mountWebShell}) => {
    window.pending = [];
    mountWebShell({peer: {
      workspace: 'studio', userPublicKey: 'a'.repeat(64),
      getSnapshot: () => ({phase: 'ready'}),
      actions: {once(target, {needle}) {
        if (target.provider !== 'tilo.search' || target.address.resource !== 'search' ||
            target.address.action !== 'find' || !needle) throw new Error('Unexpected action');
        return new Promise(resolve => pending.push((label, id) => resolve({
          state: 'succeeded', output: {value: [{
            workspace: 'studio', app: 'so.tilo.notes', kind: 'record', open: 'open',
            resource: 'tl:so.tilo.notes:root-book/' + id, label,
          }]},
        })));
      }},
    }});
    window.rail = document.querySelector('.tilo-web-rail');
    window.field = () => rail.querySelector('.w-autocomplete input');
    window.rows = () => [...rail.querySelectorAll('.w-panel-body .w-list-row')];
    window.trigger = name => [...rail.querySelectorAll('button')].find(button =>
      (button.ariaLabel || button.innerText) === name);
  })`);
  await until(tab, "document.documentElement.dataset.arrival === 'done' && !!trigger('All apps')", 'the desktop');
  const press = async name => {
    const point = await tab.evaluate(`(() => {
      const button = trigger(${JSON.stringify(name)});
      const r = button.getBoundingClientRect();
      return [r.x + r.width / 2, r.y + r.height / 2];
    })()`);
    await click(tab, ...point);
  };
  await press('All apps');
  await until(tab, 'rows().length > 12 && rows()[0] === document.activeElement', 'the full application list');
  const firstTitle = await tab.evaluate('rows()[0].innerText.trim()');
  assert.ok(await tab.evaluate("!field() && !pending.length && trigger('All apps').ariaPressed === 'true'"));
  assert.ok(await tab.evaluate(`rows().every(row =>
    row.querySelector('.w-row-icon svg') && !row.innerText.includes('so.tilo.'))`));
  await key(tab, 'ArrowUp');
  assert.ok(await tab.evaluate('document.activeElement === rows().at(-1)'));
  await key(tab, 'ArrowDown');
  assert.ok(await tab.evaluate('document.activeElement === rows()[0]'));

  // Use the actual page keys, including their native scrolling default.
  const page = async key => {
    for (const type of ['rawKeyDown', 'keyUp']) {
      await tab.send('Input.dispatchKeyEvent', {type, key, code:key, windowsVirtualKeyCode:key === 'PageDown' ? 34 : 33});
    }
  };
  await tab.evaluate(`window.rowInView = () => {
    const row = document.activeElement;
    const r = row.getBoundingClientRect(), list = row.parentElement.getBoundingClientRect();
    return r.top >= list.top - 1 && r.bottom <= list.bottom + 1 &&
      row.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
  }`);
  await size(390, 844);
  await until(tab, 'innerWidth === 390 && rowInView()', 'the compact catalogue');
  await page('PageDown');
  const portrait = await tab.evaluate('rows().indexOf(document.activeElement)');
  assert.ok(portrait > 1 && portrait < await tab.evaluate('rows().length - 1') && await tab.evaluate('rowInView()'),
    'PageDown moves the keyboard to a visible app without opening it');
  await size(844, 270);
  await until(tab, `innerHeight === 270 && rows()[${portrait}] === document.activeElement && rowInView()`,
    'the same app visible after rotation');
  await page('PageDown');
  const landscape = await tab.evaluate('rows().indexOf(document.activeElement)');
  console.log('Catalogue PageDown indices', {portrait, landscape});
  assert.ok(landscape > portrait && landscape < portrait * 2 && await tab.evaluate('rowInView()'),
    'a shorter panel pages fewer apps');
  await page('PageUp');
  assert.ok(await tab.evaluate(`rows()[${portrait}] === document.activeElement && rowInView()`));
  await key(tab, 'End');
  await page('PageDown');
  assert.ok(await tab.evaluate('document.activeElement === rows().at(-1) && rowInView()'));
  await key(tab, 'Home');
  await page('PageUp');
  assert.ok(await tab.evaluate('document.activeElement === rows()[0] && rowInView() && !pending.length'));
  await size(1200, 800);
  await until(tab, 'innerWidth === 1200 && rowInView()', 'the catalogue back at desktop width');

  await press('Search');
  await until(tab, 'field() === document.activeElement && !field().value', 'a fresh query');
  assert.ok(await tab.evaluate("!!trigger('Open') && !rail.innerText.includes('so.tilo.')"));
  // The web rail can show Workspaces. The app without a tab group has
  // no focusable window, and this rail has no overview or notice centre.
  assert.deepEqual(await tab.evaluate(`[...rail.querySelectorAll('.w-ac-item')]
    .map(row => row.dataset.val).filter(key => /^(win|do):/.test(key))`), ['do:workspaces']);
  // First switch modes inside All apps, then enter directly through Search.
  for (const origin of ['All apps', 'Search']) {
    await tab.evaluate(`rail.querySelector('[data-val="do:workspaces"]').scrollIntoView({block: 'center'})`);
    await press('Workspaces');
    await until(tab, `!field() && rail.innerText.includes('Join a workspace')`, 'the workspace page');
    await key(tab, 'Escape');
    await until(tab, `document.activeElement === trigger(${JSON.stringify(origin)}) &&
      !document.querySelector('.w-split-primary').closest('[inert]')`, `returning to the original ${origin} trigger`);
    await press('Search');
    await until(tab, 'field() === document.activeElement', 'the reopened search field');
  }
  // Tab before the edit debounce expires, then let the workspace reply.
  await tab.send('Input.insertText', {text: 'brow'});
  for (const type of ['rawKeyDown', 'keyUp']) {
    await tab.send('Input.dispatchKeyEvent', {type, key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9});
  }
  await until(tab, "pending.length && document.activeElement.matches('.w-chip')", 'Tab reaching the Apps filter');
  await tab.evaluate(`window.chip = document.activeElement;
    pending.shift()('Brown', 'brown');`);
  await until(tab, "rail.innerText.includes('Brown')", 'the delayed workspace row');
  assert.ok(await tab.evaluate('chip === document.activeElement'));
  // Activating a filter changes the available choices, including when a
  // second kind arrives after the original choice has been made.
  await press('Apps');
  assert.ok(await tab.evaluate("!rail.innerText.includes('Brown') && rail.innerText.includes('Browser')"));
  await press('Apps');
  await press('Workspace');
  assert.ok(await tab.evaluate("rail.innerText.includes('Brown') && !rail.innerText.includes('Browser')"));

  await press('All apps');
  assert.ok(await tab.evaluate("!field() && !rail.innerText.includes('Brown') && rows().length > 12"));
  await press('All apps');
  await until(tab, "!rows().length && !!trigger('Search')", 'the repeated press closing the launcher');
  await size(320, 240);
  await until(tab, "trigger('Search')?.closest('.w-row') && trigger('Search').getBoundingClientRect().y > 180",
    'the bottom rail');
  assert.ok(await tab.evaluate(`['All apps', 'Search'].every(name => {
    const button = trigger(name);
    const r = button.getBoundingClientRect();
    return r.width >= 44 && r.height >= 44 &&
      button.contains(document.elementFromPoint(r.x + 22, r.y + 22));
  })`));
  await press('Search');
  assert.ok(await tab.evaluate("field() === document.activeElement && !field().value && !field().selectionStart"));
  await tab.send('Input.insertText', {text: 'brow'});
  await until(tab, 'pending.length > 0', 'a second request');
  await press('Apps');
  await tab.evaluate("pending.shift()('Brown', 'brown')");
  await until(tab, "!!trigger('Workspace')", 'a late filter becoming available');
  assert.ok(await tab.evaluate("!rail.innerText.includes('Brown') && rail.innerText.includes('Browser')"));
  await press('Apps');
  await until(tab, "rail.innerText.includes('Brown')", 'clearing a filter applied during a read');
  await tab.evaluate("field().focus()");
  await tab.send('Input.insertText', {text: 's'});
  await until(tab, 'pending.length > 0', 'a new query');
  await press('All apps');
  await tab.evaluate("pending.shift()('Browser draft', 'brown')");
  await key(tab, 'End');
  await until(tab, `(() => {
    const last = rows().at(-1);
    const r = last.getBoundingClientRect();
    return last === document.activeElement && last.contains(document.elementFromPoint(r.x + 8, r.y + r.height / 2));
  })()`, 'the last app visible on a small screen');
  await key(tab, 'Escape');
  await until(tab, "document.activeElement === trigger('Search')", 'focus on the remounted compact trigger');
  await key(tab, 'k', 2);
  assert.ok(await tab.evaluate("field() === document.activeElement && !field().value && !rail.innerText.includes('Browser draft')"));
  await page('PageDown');
  assert.ok(await tab.evaluate('document.activeElement === field()'), 'a page key never leaves the query');
  await key(tab, 'ArrowDown');
  await tab.evaluate('window.start = document.activeElement');
  await page('PageDown');
  assert.ok(await tab.evaluate(`document.activeElement !== start && document.activeElement.matches('.w-ac-item') &&
    rowInView() && !field().value`), 'paging the short results list only moves focus');
  await key(tab, 'Escape');
  await key(tab, 'k', 2);
  await tab.send('Input.insertText', {text: 'ca'});
  await key(tab, 'ArrowDown');
  await until(tab, "pending.length && document.activeElement.matches('.w-ac-item')", 'the first matching app');
  assert.ok(await tab.evaluate(`(() => {
    const item = document.activeElement;
    const r = item.getBoundingClientRect();
    return item.contains(document.elementFromPoint(r.x + 12, r.y + r.height / 2));
  })()`), 'the highlighted app is visible in the short panel');
  await tab.evaluate(`window.choice = document.activeElement;
    pending.shift()('Cake', 'cake');`);
  await until(tab, "rail.innerText.includes('Cake')", 'a new result group');
  assert.ok(await tab.evaluate('choice === document.activeElement'));
  await key(tab, 'Escape');
  await press('Workspace');
  await until(tab, "!!rail.querySelector('[role=menu]')", 'the workspace menu');
  await key(tab, 'k', 2);
  await until(tab, 'field() === document.activeElement', 'the shortcut over the menu');
  await key(tab, 'Escape');
  await until(tab, "document.activeElement === trigger('Workspace') && !rail.querySelector('[role=menu]')",
    'focus returning to the live workspace button');
  await press('All apps');
  assert.ok(await tab.evaluate('rows()[0] === document.activeElement && rowInView()'));
  await page('PageDown');
  const selected = await tab.evaluate("document.activeElement.innerText.trim()");
  assert.ok(selected && await tab.evaluate('rows().indexOf(document.activeElement) > 0 && rowInView()'));
  await key(tab, 'Enter');
  await until(tab, `!rows().length && document.title === ${JSON.stringify(selected + ' — Tilo')}`,
    'Enter opening the app reached by PageDown');
  // The compact rail remounts after the full-screen panel disappears.
  // A closed panel alone cannot establish that the next press reached it.
  await until(tab, `(() => {
    const button = trigger('All apps'), r = button?.getBoundingClientRect();
    return r?.height && button.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
  })()`, 'the restored All apps button receiving hits');
  await press('All apps');
  assert.ok(await tab.evaluate(`rows()[0] === document.activeElement && rowInView() &&
    rows()[0].innerText.trim() !== ${JSON.stringify(selected)}`), 'reopening Apps focuses a different row');
  await key(tab, 'Enter');
  await until(tab, "!rows().length && location.search !== '?app=assistant'", 'opening the focused application');
  assert.ok(await tab.evaluate("document.activeElement !== trigger('All apps')"));
  assert.equal(await tab.evaluate("document.title"), firstTitle + ' — Tilo');
  assert.ok(await tab.evaluate("document.querySelector('.w-split-primary').contains(document.activeElement)"),
    'the keyboard reaches the opened app');
}
