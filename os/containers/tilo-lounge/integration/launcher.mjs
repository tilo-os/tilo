// Exercise the shipped shell and its actual WebAssembly event bindings without
// rebuilding the entry server or starting a workspace for a launcher edit.
import assert from 'node:assert/strict';
import {cpSync, mkdtempSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {launch, serve} from '../../../../tools/web/chrome.mjs';
import {click, key, searcher, until} from './shell.mjs';
import {launcherStarts, launcherTabs} from './launcher-starts.mjs';
import {launcherCards} from './launcher-cards.mjs';
import {launcherLibrary} from './launcher-library.mjs';

const root = mkdtempSync(join(tmpdir(), 'tilo-launcher-'));
let browser, server;
try {
  // Give this tab only its own version, as after a deploy. A request for
  // the current site's unversioned engine or catalogue must not rescue it.
  const version = join(root, 'v', 'previous');
  cpSync('crates/core/tilo-browser-runtime/web', version, {recursive: true});
  symlinkSync(resolve(process.argv[2]), join(version, 'tilolang-web'));
  writeFileSync(join(root, 'blank.html'), '<!doctype html><body></body>');
  server = await serve(root);
  browser = await launch();
  await launcherLibrary(await browser.tab(), server.url);
  const tab = await browser.tab();
  await tab.navigate(server.url + '/blank.html');
  await tab.waitFor('location.pathname === "/blank.html" && !!document.body');
  // An ordinary Shell window and the desktop use the very same package.
  await tab.evaluate(`import('/v/previous/shell/tilolang-view.mjs').then(({mountTilolangApp}) => {
    window.settings = mountTilolangApp({
      container: document.body, appDir: 'apps/tl/shell', appId: 'so.tilo.shell',
      client: {onChanges() { return () => {}; }},
    });
  })`);
  await until(tab, "document.body.innerText.includes('Desktop layout')", 'the Shell settings window');
  // No fonts are served at the document root. Check actual glyph advances
  // and the shipped fallback even when the worker has local code fonts.
  const faces = await tab.evaluate(`(async () => {
    const code = document.createElement('pre');
    code.className = 'w-reading-code';
    code.style.width = 'max-content';
    document.querySelector('.ts-tl-host').append(code);
    const loaded = await document.fonts.load('400 13px "Tilo Code"');
    const sans = await document.fonts.load('400 14px "Tilo Sans"', 'Desktop');
    const widths = ['iiiiiiiiii', 'WWWWWWWWWW'].map(text => {
      code.textContent = text;
      return code.getBoundingClientRect().width;
    });
    code.remove();
    return [loaded.length, sans.length, ...widths];
  })()`);
  assert.ok(faces[0] && faces[1], 'code and body fonts load from the deployed release');
  assert.ok(faces[2] > 0 && faces[2] === faces[3], 'columns align in code listings');
  await tab.evaluate('settings.dispose()');
  await tab.evaluate(`import('/v/previous/shell/host.mjs').then(({mountWebShell}) => {
    window.allowed = true;
    window.reads = 0;
    mountWebShell({peer: {
      workspace: 'studio', userPublicKey: 'a'.repeat(64),
      membership: {
        mayInvite: async () => window.allowed,
        waitList: async () => { window.reads++; return []; },
      },
    }});
  })`);
  await until(tab, "document.documentElement.dataset.arrival === 'done'", 'the shell opening');
  await until(tab, `!!document.querySelector('.tilo-web-rail button[aria-haspopup=menu]') &&
    !document.querySelector('.tilo-web-rail').innerText.includes('Desktop layout')`, 'the desktop rail');
  const {search} = searcher({
    until, failed: assert.fail,
    dump: async tab => console.error(await tab.evaluate("document.querySelector('.tilo-web-rail').innerText")),
  });
  await search(tab, 2, 'set your name', 'Set your name');
  await until(tab, "!!document.querySelector('dialog[open] input[name=display-name]')", 'the name form');
  await key(tab, 'k', 2);
  assert.ok(await tab.evaluate(`document.activeElement.closest('dialog[open]') &&
    !document.querySelector('.tilo-web-rail :is(.w-autocomplete, [role=menu])')`), 'the modal keeps the keyboard');
  await key(tab, 'Escape');
  await until(tab, "!document.querySelector('dialog[open]')", 'the name form closing');

  // Permission can change after discovery. Choosing a cached command must
  // check again before it requests anyone's contact details.
  await tab.evaluate('window.allowed = false');
  await search(tab, 2, 'waiting', 'Waiting to join');
  await until(tab, "!!document.querySelector('.tilo-waiting .tilo-entry-error:not([hidden])')", 'the access refusal');
  assert.equal(await tab.evaluate('window.reads'), 0);
  for (const interrupt of [false, true]) {
    const compact = await browser.tab();
    await keyboardLaunch(compact, server.url, interrupt);
    await compact.close();
  }
  await railMenus(await browser.tab(), server.url);
  await launcherStarts(await browser.tab(), server.url);
  await launcherCards(await browser.tab(), server.url);
} finally {
  await browser?.close();
  await server?.close();
  rmSync(root, {recursive: true, force: true});
}

// Use the versioned engine and the real rail. The frame is a local, opaque
// page, and the only workspace data available to the tab is its fixture.
async function mountRail(tab, url, app) {
  await tab.send('Network.setUserAgentOverride', {
    userAgent: await tab.evaluate('navigator.userAgent'), acceptLanguage: 'de-DE',
  });
  await tab.navigate(url + '/blank.html?app=' + app);
  await tab.waitFor('location.pathname === "/blank.html" && !!document.body');
  await tab.evaluate(`import('/v/previous/shell/host.mjs').then(({mountWebShell}) => {
    const person = 'a'.repeat(64);
    window.shell = mountWebShell({peer: {
      workspace: 'studio', userPublicKey: person,
      resourceScope: {workspace: 'studio', origin: location.origin, hostDevice: 'host'},
      getSnapshot: () => ({phase: 'ready', deviceId: 'desktop',
        health: {transport: {authenticated: true, phase: 'connected'}}}),
      actions: {async read(app, record) {
        if (app === 'tilo.workspace' && record === 'workspace/members') {
          if (window.delay) await window.delay;
          return {records: [{value: {people: [{actor: {member: {person}}, role: 'editor', removed: false}]}}]};
        }
        return null;
      }},
    }});
    window.rail = document.querySelector('.tilo-web-rail');
    window.toggles = () => rail.querySelectorAll('.w-menu-wrap > button[data-a=menu_toggle]');
    window.workspaceButton = () => toggles()[0];
    window.profile = () => toggles()[1];
    window.strip = () => workspaceButton().closest('.w-row, .w-col');
    window.menu = () => rail.querySelector('.w-menu-wrap > [role=menu]');
    window.panel = () => document.querySelector('.w-window-panel:not([hidden])');
    window.focusVisible = () => {
      const active = document.activeElement;
      const r = active.getBoundingClientRect();
      return menu()?.contains(active) && r.top >= 0 && r.bottom <= innerHeight &&
        r.left >= 0 && r.right <= innerWidth &&
        active.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)) &&
        ![...rail.querySelectorAll('.ts-tl-host, .w-layer, .w-layer > *')].some(el => el.scrollLeft);
    };
  })`);
}

async function keyboardLaunch(tab, url, interrupt) {
  await tab.send('Emulation.setDeviceMetricsOverride', {width: 390, height: 844, deviceScaleFactor: 1, mobile: false});
  await mountRail(tab, url, 'assistant');
  await until(tab, "document.documentElement.dataset.arrival === 'done' && !!profile()", 'the compact rail');
  const point = await tab.evaluate(`(() => {
    const apps = [...rail.querySelectorAll('button')].find(b => b.ariaLabel === 'Alle Apps');
    const r = apps.getBoundingClientRect();
    return [r.x + r.width / 2, r.y + r.height / 2];
  })()`);
  await click(tab, ...point);
  const steps = await tab.evaluate(`[...rail.querySelectorAll('.w-panel-body .w-list-row')]
    .findIndex(row => row.innerText.trim() === 'Browser')`);
  assert.ok(steps >= 0);
  for (let i = 0; i < steps; i++) await key(tab, 'ArrowDown');
  assert.ok(await tab.evaluate("document.activeElement.innerText.trim() === 'Browser'"));
  await tab.evaluate('window.delay = new Promise(resolve => { window.finish = resolve; }); true');
  await key(tab, 'Enter');
  await until(tab, '!!panel()?.querySelector("input") && !rail.hasAttribute("data-launcher")', 'the first Browser tab');
  assert.ok(await tab.evaluate(`document.activeElement.matches('.w-split-primary[aria-label]:focus-visible') &&
    document.querySelector('.w-window-bar').hidden && document.activeElement.contains(panel())`),
    'the named pane holds focus while membership is pending');
  const tree = (await tab.send('Accessibility.getFullAXTree')).result.nodes;
  const pane = tree.find(node => !node.ignored && node.role.value === 'region' &&
    node.properties?.some(p => p.name === 'focused' && p.value.value));
  assert.ok(pane?.name.value && pane.name.value === await tab.evaluate('document.activeElement.ariaLabel'),
    'the focused app has the same accessible name as its pane');
  if (interrupt) {
    await key(tab, 'k', 2);
    await until(tab, 'document.activeElement.matches(".w-autocomplete input")', 'switching to Search');
    await tab.send('Input.insertText', {text: 'Dateien'});
  }
  await tab.evaluate('window.address = panel().querySelector("input"); finish()');
  await until(tab, '!document.querySelector(".w-window-bar").hidden', 'the verified tab bar');
  if (interrupt) {
    assert.ok(await tab.evaluate(`document.activeElement.matches('.w-autocomplete input') &&
      document.activeElement.value === 'Dateien' && !address.value`), 'a late answer cannot take focus from Search');
    return;
  }
  assert.ok(await tab.evaluate(`(() => {
    const r = address.getBoundingClientRect();
    return document.activeElement === address && document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === address;
  })()`), 'Enter in Apps reaches the visible address without a pointer');
  await tab.send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'd', code: 'KeyD', text: 'd'});
  await tab.send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'd', code: 'KeyD'});
  await tab.send('Input.insertText', {text: 'raft'});
  await key(tab, 'a', 2);
  for (const action of ['Escape', 'Enter']) {
    await key(tab, 'k', 2);
    await until(tab, 'document.activeElement.matches(".w-autocomplete input")', 'Search owning the keyboard');
    if (action === 'Enter') {
      await tab.send('Input.insertText', {text: 'Browser'});
      await until(tab, `!!rail.querySelector('[data-val="row:applications:so.tilo.browser"]')`, 'the app result');
    }
    await key(tab, action);
    await until(tab, '!rail.hasAttribute("data-launcher")', 'leaving Search');
    assert.ok(await tab.evaluate(`document.activeElement === address && address.value === 'draft' &&
      address.selectionStart === 0 && address.selectionEnd === 5 && !panel().querySelector('iframe')`),
      action + ' in Search preserves the address and selection');
  }
}

async function railMenus(tab, url) {
  const size = (width, height) => tab.send('Emulation.setDeviceMetricsOverride',
    {width, height, deviceScaleFactor: 2, mobile: false});
  await size(1200, 800);
  await mountRail(tab, url, 'browser');
  await until(tab, 'profile() && panel()?.querySelector("input") && !document.querySelector(".w-window-bar").hidden',
    'the Browser and the workspace menu');
  await tab.evaluate('shell.setTheme(false)');
  // A native button needs the character after keydown to activate with Enter.
  const nativeKey = async (name, shift = false) => {
    const pressed = {key: name, code: name, windowsVirtualKeyCode: name === 'Tab' ? 9 : 13, modifiers: shift ? 8 : 0};
    await tab.send('Input.dispatchKeyEvent', {type: 'keyDown', ...pressed, text: name === 'Enter' ? '\r' : ''});
    await tab.send('Input.dispatchKeyEvent', {type: 'keyUp', ...pressed});
  };
  const press = async (target, touch = false) => {
    const point = await tab.evaluate(`(() => {
      const button = ${target};
      const {x, y, width, height} = button.getBoundingClientRect();
      return [x + width / 2, y + height / 2];
    })()`);
    if (!touch) return click(tab, ...point);
    const [x, y] = point;
    await tab.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
    await tab.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
  };
  const open = async (target = 'workspaceButton()') => {
    await press(target);
    await until(tab, '!!menu()', 'the rail menu');
    const hits = await tab.evaluate(`(() => {
      const {x, y, width, height, right, bottom} = menu().getBoundingClientRect();
      const points = [0.1, 0.3, 0.5, 0.7, 0.9];
      return [x >= 0 && y >= 0 && right <= innerWidth && bottom <= innerHeight,
        ...points.flatMap(i => points.map(j => menu().contains(document.elementFromPoint(x + width * i, y + height * j))))];
    })()`);
    assert.ok(hits[0], 'the menu fits the viewport');
    assert.equal(hits.slice(1).filter(Boolean).length, 25, 'the menu receives hits across the app');
    assert.ok(await tab.evaluate('focusVisible()'), 'focus inside the visible menu');
  };
  for (let i = 1; i < 5; i++) {
    await press('document.querySelector(".w-window-bar > .w-window-icon:last-child")');
    await until(tab, `document.querySelectorAll('.w-window-tab').length === ${i + 1} && panel()?.querySelector('input')`,
      'a new Browser tab');
  }
  await closeWorkspacePage(tab, size, press, open);
  // Replace the draft through the same field that received the first edit.
  // Assigning .value would leave the last user edit as “Unsent address”.
  await press('panel().querySelector("input")');
  await key(tab, 'a', 2);
  const target = new URL('/blank.html', url).href;
  await tab.send('Input.insertText', {text: target});
  assert.equal(await tab.evaluate('document.activeElement === address && address.value'), target);
  await key(tab, 'Enter');
  await until(tab, '!!panel().querySelector("iframe[sandbox][src]")', 'the embedded page');
  assert.ok(await tab.evaluate(`(() => {
    const tabs = document.querySelectorAll('.w-window-tab [role=tab]');
    const pages = document.querySelectorAll('.w-window-panel iframe[sandbox][src]');
    return tabs.length === 5 && tabs[4].ariaSelected === 'true' &&
      tabs[4].getAttribute('aria-controls') === panel().id &&
      pages.length === 1 && panel().contains(pages[0]) && pages[0].src === location.origin + '/blank.html';
  })()`), 'only the selected fifth tab opens the submitted local page');
  await open();
  assert.ok(await tab.evaluate(`menu().innerText.includes('Neuer Arbeitsbereich')`));
  await tab.evaluate('window.first = document.activeElement');
  await nativeKey('Tab');
  assert.ok(await tab.evaluate('focusVisible() && document.activeElement !== first'), 'Tab moves without panning the rail');
  await nativeKey('Tab', true);
  assert.ok(await tab.evaluate('focusVisible() && document.activeElement === first'), 'Shift+Tab returns to the first row');
  await key(tab, 'ArrowDown');
  await key(tab, 'Escape');
  assert.ok(await tab.evaluate('!menu() && document.activeElement === workspaceButton()'));
  await nativeKey('Enter');
  await until(tab, 'focusVisible()', 'keyboard reopening');
  await press('panel().querySelector("iframe")');
  await until(tab, '!menu() && document.activeElement === panel().querySelector("iframe")', 'focus in the embedded page');
  await open();
  await nativeKey('Tab', true);
  assert.ok(await tab.evaluate('document.activeElement === workspaceButton()'));
  await nativeKey('Tab', true);
  await until(tab, '!menu() && document.activeElement !== workspaceButton()', 'tabbing back out of the page');
  await open('profile()');
  await key(tab, 'ArrowUp');
  await nativeKey('Enter');
  await until(tab, '!menu() && document.documentElement.style.colorScheme === "dark"', 'Switch appearance');
  await open();
  await press('document.querySelectorAll(".w-window-tab [role=tab]")[3]');
  assert.ok(await tab.evaluate('!menu() && document.querySelectorAll(".w-window-tab [role=tab]")[3].ariaSelected === "true"'));
  await key(tab, 'Delete');
  await until(tab, 'document.querySelectorAll(".w-window-tab").length === 4', 'close the selected tab');
  await launcherTabs(tab, press, nativeKey);
  await tab.evaluate("shell.openApp('shell')");
  await until(tab, `document.querySelector('.w-split-primary [data-tl-dir="apps/tl/shell"]')?.innerText.includes('Schreibtischlayout')`,
    'Shell settings in the app pane');
  assert.ok(await tab.evaluate("!!workspaceButton() && !rail.innerText.includes('Schreibtischlayout')"));
  await tab.evaluate("shell.openApp('files')");
  await until(tab, `document.querySelector('.w-split-primary [data-tl-dir="apps/tl/files"]')?.innerText.includes('Dateien')`, 'Files');
  await open();
  await key(tab, 'k', 2);
  await until(tab, 'document.activeElement.matches(".w-autocomplete input") && !menu()', 'Search takes focus');
  await key(tab, 'Escape');
  assert.deepEqual(await tab.evaluate(`({
    menu: !!menu(), search: !!rail.querySelector(".w-autocomplete"),
    overlay: rail.hasAttribute('data-launcher'),
    editing: document.activeElement.matches(".w-autocomplete input")
  })`), {menu:false, search:false, overlay:false, editing:false}, 'Escape dismisses Search and releases the keyboard');
  await open('profile()');
  await key(tab, 'ArrowUp');
  await nativeKey('Tab');
  assert.ok(await tab.evaluate('!menu() && document.activeElement.matches(".w-view-toggle")'), 'Tab leaves the last row');
  await size(1000, 300);
  await until(tab, 'strip().scrollHeight > strip().clientHeight', 'the short, scrollable rail');
  await open();
  await tab.send('Input.dispatchMouseEvent', {type: 'mouseWheel', x: 24, y: 120, deltaY: 700, deltaX: 0});
  await until(tab, 'strip().scrollTop > 0 && !menu() && profile().getBoundingClientRect().bottom <= innerHeight',
    'scrolling past the workspace button dismisses its popup');
  await open('profile()');
  await key(tab, 'ArrowUp');
  assert.ok(await tab.evaluate('focusVisible() && strip().scrollTop > 0'), 'the last row is reachable');
  await key(tab, 'Escape');
  assert.ok(await tab.evaluate('!menu() && document.activeElement === profile() && strip().scrollTop > 0'));
  await size(390, 844);
  await until(tab, 'strip()?.matches(".w-row") && workspaceButton().getBoundingClientRect().top > 700', 'the bottom rail');
  await open();
  await key(tab, 'Escape');
  assert.ok(await tab.evaluate('!menu() && document.activeElement === workspaceButton()'));
  await open('profile()');
  await press('profile()');
  assert.ok(await tab.evaluate('!menu()'));
  await size(320, 240);
  await until(tab, 'rail.getBoundingClientRect().width === innerWidth && profile().getBoundingClientRect().bottom <= innerHeight',
    'the short bottom rail');
  await open();
  await key(tab, 'ArrowUp');
  assert.ok(await tab.evaluate('focusVisible()'), 'the clipped list scrolls to the last row');
  await key(tab, 'Escape');
  await open('profile()');
  await key(tab, 'Escape');
}

// Leave an unsent address in the selected tab. No workspace action or
// keyboard shortcut should be necessary to get back to it.
async function closeWorkspacePage(tab, size, press, open) {
  await press('panel().querySelector("input")');
  await tab.send('Input.insertText', {text: 'Unsent address'});
  await tab.evaluate(`window.address = panel().querySelector("input");
    window.named = name => [...rail.querySelectorAll('button')].find(button =>
      (button.ariaLabel || button.innerText.trim()) === name)`);
  const leave = async (touch = false, escape = false) => {
    await until(tab, '!!named("Schließen") && !!address.closest("[inert]")', 'Workspaces covering the app');
    if (touch) {
      await tab.evaluate(`(() => {
        const page = rail.querySelector('.w-scroll');
        page.scrollTop = page.scrollHeight;
      })()`);
      await until(tab, 'rail.querySelector(".w-scroll").scrollTop > 0', 'the scrolled workspace page');
    }
    assert.ok(await tab.evaluate(`(() => {
      const button = named('Schließen');
      const r = button.getBoundingClientRect();
      return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth &&
        button.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    })()`), 'Close is visible and receives the press');
    if (escape) await key(tab, 'Escape');
    else await press('named("Schließen")', touch);
    await until(tab, '!!workspaceButton() && !address.closest("[inert]")', 'the uncovered app');
    assert.ok(await tab.evaluate('panel().querySelector("input") === address && address.value === "Unsent address"'));
  };
  await open();
  await press('named("Alle Arbeitsbereiche")');
  await leave();
  assert.ok(await tab.evaluate('document.activeElement === workspaceButton() && !menu()'), 'back on the layers button');

  for (const [width, height, escape] of [[1200, 800], [980, 260], [980, 260, true], [320, 240]]) {
    await size(width, height);
    const compact = width === 320;
    if (width === 980 && !escape) {
      // Scroll once. After Close the same button must be ready for the Escape round trip.
      await until(tab, 'strip().scrollHeight > strip().clientHeight', 'the short desktop rail');
      await tab.send('Input.dispatchMouseEvent', {type: 'mouseWheel', x: 24, y: 120, deltaY: 700, deltaX: 0});
      await until(tab, 'strip().scrollTop > 0 && named("Suchen").getBoundingClientRect().bottom <= strip().clientHeight',
        'Search in the scrolled rail');
    }
    if (compact) {
      await until(tab, 'strip()?.matches(".w-row")', 'the compact rail');
      await tab.send('Emulation.setTouchEmulationEnabled', {enabled: true, maxTouchPoints: 1});
      await press('named("Alle Apps")', true);
      await until(tab, '!!rail.querySelector(".w-panel-body .w-list-row")', 'the installed apps');
    }
    await press('named("Suchen")', compact);
    const row = `rail.querySelector('[data-val="do:workspaces"]')`;
    await until(tab, `!!${row}`, 'Workspaces in Search');
    await tab.evaluate(`new Promise(resolve => {
      ${row}.scrollIntoView({block: 'center'});
      requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
    })`);
    assert.ok(await tab.evaluate(`(() => {
      const option = ${row};
      const r = option.getBoundingClientRect();
      return r.height >= 44 && [r.top + 0.5, r.top + r.height / 2, r.bottom - 0.5].every(y =>
        option.contains(document.elementFromPoint(r.x + r.width / 2, y)));
    })()`), 'the full Workspaces row is reachable at ' + width + '×' + height);
    await press(row, compact);
    await leave(compact, escape);
    const trigger = compact ? 'Alle Apps' : 'Suchen';
    assert.ok(await tab.evaluate(`(() => {
      const button = named('${trigger}');
      const r = button.getBoundingClientRect();
      const bounds = strip().getBoundingClientRect();
      return document.activeElement === button && r.top >= bounds.top && r.bottom <= bounds.bottom &&
        button.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)) && !scrollX && !scrollY;
    })()`), 'the initiating launcher button is focused and visible in the rail');
  }
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled: false});
  await size(1200, 800);
  await until(tab, 'strip()?.matches(".w-col")', 'the desktop rail');
}
