// A person on a workspace as a web page: the page the server renders, in
// headless Chromium beside the Lounge, walked as a person walks it — the
// site's entry makes the browser a device, the page opens, a note is opened
// and typed in, the browser goes Back and Forward, the page is reloaded at the
// note's address, looked at at a phone's width, opened again from a second
// browser profile, and then the workspace's own page and each app a person
// opens in their first hour. What each step saw is kept, with a picture of it.
//
// usage: node page-notes.mjs SITE_URL SERVER_ORIGIN WORKSPACE OUT_DIR
//
// Fails only when the page itself reports an exception, or when a step a person
// would notice never happened; what looks right is the reviewer's to judge.
import {mkdirSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {launch, pinnedCertificates, servedCertificate, sleep} from '../../../../tools/web/chrome.mjs';
import {confirmRecoveryWords} from './waits.mjs';

const [site, server, workspace, out] = process.argv.slice(2);
if (!site || !server || !workspace || !out) {
  console.error('usage: node page-notes.mjs SITE_URL SERVER_ORIGIN WORKSPACE OUT_DIR');
  process.exit(2);
}
mkdirSync(out, {recursive: true});

const report = {site, server, workspace, steps: [], exceptions: []};
const siteCertificate = await servedCertificate(site);
const serverCertificate = await servedCertificate(server);
const browser = await launch({args: [pinnedCertificates([siteCertificate, serverCertificate])]});
let tab = null;
const problems = [];

// A person's window, in the two shapes the page lays itself out for: a
// desktop's, where the columns stand beside each other, and a phone's.
const WIDE = {width: 1280, height: 800, deviceScaleFactor: 1, mobile: false};
const PHONE = {width: 390, height: 844, deviceScaleFactor: 2, mobile: true};
const sized = async size => tab.send('Emulation.setDeviceMetricsOverride', size);

const step = (name, data) => { report.steps.push({name, ...data}); console.log(name, JSON.stringify(data)); };
const shot = async name => { const png = await tab.screenshot().catch(() => null); if (png) writeFileSync(join(out, `${name}.png`), png); };
const until = async (expression, timeout = 10_000) => {
  const began = Date.now();
  const ok = await tab.waitFor(`(() => !!(${expression}))()`, {timeout}).then(() => true).catch(() => false);
  return ok ? Date.now() - began : null;
};

try {
  // What the page's own load put on the wire: the document with its script
  // inlined, and nothing else unless something else was fetched. What the
  // site's entry costs before it is read is counted the same way, so the web
  // build's own size has a number.
  const wire = {doc: 0, script: 0, other: 0, requests: [], track: new Map()};
  browser.on(({sessionId, method, params}) => {
    if (sessionId !== tab?.sessionId) return;
    if (method === 'Network.responseReceived') {
      wire.requests.push(`${params.type} ${new URL(params.response.url).pathname}`);
      wire.track.set(params.requestId,
        params.type === 'Document' ? 'doc' : params.type === 'Script' ? 'script' : 'other');
    }
    if (method === 'Network.loadingFinished' && wire.track.has(params.requestId)) {
      wire[wire.track.get(params.requestId)] += params.encodedDataLength;
    }
  });
  const resetWire = () => { wire.doc = 0; wire.script = 0; wire.other = 0; wire.requests = []; wire.track = new Map(); };

  // The entry offers the way in on its card, pressed as a person presses it.
  // Once the browser is a device of the workspace the entry hands it to the
  // page, so a person lands on the workspace itself.
  const arrive = async ({context, label}) => {
    tab = await browser.tab({context});
    await tab.send('Network.enable', {}).catch(() => {});
    // The browser's own window is small, and a page narrower than its widest
    // column shows one column at a time, as a narrow window does: a person at
    // a desktop sees every column beside the others.
    await sized(WIDE);
    tab.log.length = 0;
    // What the entry itself costs to read, before it hands the browser over.
    resetWire();
    await tab.navigate(site);
    let handed = null;
    let arrival = null;
    let last_words = null;
    for (let i = 0; i < 960; i++) {
      // The person is founded on the way in: their 24 recovery words are shown
      // once and hold the page until kept, so the card is confirmed as it comes.
      await confirmRecoveryWords(tab);
      const state = await tab.evaluate(`(() => {
        if (location.pathname.startsWith('/w/')) return 'handed';
        const arrival = document.documentElement.dataset.arrival;
        if (arrival === 'stopped') return 'stopped';
        if (arrival === 'done') return 'done';
        // The card's way in, pressed once: a failure screen's own offer is
        // the entry's to say, and pressing it again is not a person's choice.
        const join = [...document.querySelectorAll('button')].find(b => /^Join\b/i.test(b.textContent.trim()));
        if (join && !join.disabled && !join.dataset.pressed) { join.dataset.pressed = '1'; join.click(); return 'pressed'; }
        return document.body?.innerText?.trim().slice(0, 160) ?? '';
      })()`).catch(() => '');
      if (state === 'handed') { handed = i * 250; break; }
      if (state === 'stopped' || state === 'done') { arrival = state; break; }
      if (state && state !== 'pressed') last_words = state;
      await sleep(250);
    }
    // What the entry asked for, by path: an entry that never arrives says
    // what it kept asking for.
    const asked = new Map();
    for (const request of wire.requests) {
      const path = request.slice(request.indexOf(' ') + 1);
      asked.set(path, (asked.get(path) ?? 0) + 1);
    }
    const busiest = [...asked.entries()].sort((a, b) => b[1] - a[1]).slice(0, 12);
    step(`${label}: arrival`, {
      handed,
      arrival,
      words: last_words,
      path: await tab.evaluate('location.pathname').catch(() => null),
      entry: {documentBytes: wire.doc, scriptBytes: wire.script, otherBytes: wire.other, requests: wire.requests.length, busiest},
    });
    if (handed === null) problems.push(`${label}: the entry did not hand the browser to the page`);
    step(`${label}: devices this browser kept`, {
      kept: await tab.evaluate(`(() => { try { return Object.keys(JSON.parse(localStorage.getItem('tilo-browser-devices') ?? '{}')?.exact ?? {}).length; } catch { return 0; } })()`),
    });
    await shot(`${label}-arrived`);
  };

  // The page, as a person reads it: its address, its tab, what it shows.
  const look = async name => {
    let seen;
    try {
      seen = JSON.parse(await tab.evaluate(`(() => {
        const page = document.getElementById('tilo-page');
        return JSON.stringify({
          path: location.pathname + location.hash,
          title: document.title,
          history: history.length,
          state: page?.dataset.state ?? null,
          refused: page?.dataset.refused ?? null,
          asks: page?.dataset.asks ?? null,
          answers: page?.dataset.answers ?? null,
          asksLost: page?.dataset.asksLost ?? null,
          elements: page?.querySelectorAll('[data-p]').length ?? 0,
          selected: [...(page?.querySelectorAll('[aria-selected=true]') ?? [])].map(e => e.dataset.t ?? e.getAttribute('aria-label') ?? '').slice(0, 3),
          titleField: page?.querySelector('textarea')?.value ?? null,
          fields: [...(page?.querySelectorAll('textarea, input[type=text], [contenteditable]') ?? [])].map(e => (e.value ?? e.innerText ?? '').slice(0, 40)),
          headings: [...(page?.querySelectorAll('h1, h2') ?? [])].map(e => e.innerText.trim().slice(0, 40)),
          // What the page holds, for a reviewer of a step that did not do what
          // a person would expect: the elements it shows, in order.
          html: (page?.innerHTML ?? '').slice(0, 16000),
        });
      })()`));
    } catch (error) {
      seen = {error: String(error)};
    }
    step(name, seen);
    await shot(name);
    return seen;
  };

  // A page of the workspace, by the app's name: no name is the workspace's
  // own front page.
  const openPage = async (label, app = 'notes') => {
    resetWire();
    await tab.navigate(`${site}/w/${workspace}${app ? `/${app}` : ''}`);
    const shown = await until('document.querySelector("#tilo-page [data-p]")', 60_000);
    step(`${label}: page shown`, {
      ms: shown,
      state: await tab.evaluate(`document.getElementById('tilo-page')?.dataset.state ?? 'shown'`),
      marked: Math.round(await tab.evaluate(`performance.getEntriesByName('tilo-page-shown')[0]?.startTime ?? 0`).catch(() => 0)),
      documentBytes: wire.doc,
      scriptBytes: wire.script,
      otherBytes: wire.other,
      requests: wire.requests.slice(0, 8),
    });
    if (shown === null) problems.push(`${label}: the page never showed`);
    return shown;
  };

  const type = async text => {
    for (const ch of text) {
      await tab.send('Input.dispatchKeyEvent', {type: 'keyDown', key: ch, text: ch, unmodifiedText: ch});
      await tab.send('Input.dispatchKeyEvent', {type: 'keyUp', key: ch});
      await sleep(8);
    }
  };
  // A press as a person gives one: the pointer goes where the thing is drawn,
  // and what it lands on is reported, which is how a covered control shows.
  const click = async expression => {
    const at = await tab.evaluate(`(() => {
      const el = ${expression};
      if (!el) return '';
      el.scrollIntoView({block: 'nearest'});
      const r = el.getBoundingClientRect();
      const x = r.x + Math.min(r.width / 2, 40);
      const y = r.y + r.height / 2;
      const on = document.elementFromPoint(x, y);
      return JSON.stringify({x, y, on: on === el || el.contains(on) ? 'the thing' : (on?.outerHTML ?? '').slice(0, 120)});
    })()`);
    if (!at) return 'nothing to press';
    const {x, y, on} = JSON.parse(at);
    for (const type of ['mousePressed', 'mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, x, y, button: 'left', clickCount: 1});
    }
    return on;
  };
  // A press the walk needs to have landed: a person who finds nothing there,
  // or finds something covering it, has a page that does not work.
  const press = async (expression, what) => {
    const on = await click(expression);
    if (on === 'nothing to press') problems.push(`there was no ${what} to press`);
    else if (on !== 'the thing') problems.push(`pressing ${what} landed on ${on}`);
    return on;
  };

  // The control a person reads as `words`: the page names one by its label over what it says,
  // and one whose words are its own label (a button a person reads, never a picture of one).
  const control = words => `[...document.querySelectorAll('#tilo-page [data-a=activate]')].find(e => {
    const label = (e.getAttribute('aria-label') ?? '').trim();
    return label === ${JSON.stringify(words)} || (label === '' && (e.textContent ?? '').trim() === ${JSON.stringify(words)});
  })`;

  const rows = `[...document.querySelectorAll('#tilo-page [data-a=activate][data-t^="note-"]')]`;
  const title = `document.querySelector('#tilo-page textarea')`;

  await arrive({label: 'first'});

  // The workspace's own page, before any app: who is in the workspace, and who
  // of them is here now.
  await openPage('home', '');
  await look('00-home');
  const people = JSON.parse(await tab.evaluate(`(() => {
    const section = document.querySelector('#tilo-page .tilo-people');
    return JSON.stringify({
      count: section?.querySelector('.tilo-people-count')?.textContent ?? null,
      rows: [...(section?.querySelectorAll('.tilo-person') ?? [])].map(row => ({
        name: row.querySelector('.tilo-person-name')?.textContent ?? '',
        role: row.querySelector('.tilo-person-kind')?.textContent ?? '',
        present: row.hasAttribute('data-present'),
      })),
    });
  })()`));
  step('00-home people', people);
  if (!people.rows.length) problems.push('the workspace page lists no people');
  // Who is here is the live session's to say, and a page that says "0 here"
  // while someone reads it is wrong: the count stands only when it counts
  // someone, and it counts what the rows mark.
  const counted = /^\d+ here$/.exec(people.count ?? '');
  const marked = people.rows.filter(row => row.present).length;
  if (people.count !== 'People' && (!counted || Number(counted[0].split(' ')[0]) !== marked)) {
    problems.push(`the workspace page says ${JSON.stringify(people.count)} of ${marked} people marked here`);
  }

  // The system's search, as the workspace answers it: a field that takes the
  // caret, every app under it, and the apps narrowing as a person types. The
  // page keeps no index of its own.
  await openPage('search', 'search');
  const searching = await look('00b-search');
  if (searching.refused) problems.push(`search: refused (${searching.refused})`);
  if (!searching.headings.includes('Apps')) problems.push(`the search page offers no apps (${JSON.stringify(searching.headings)})`);
  const searchField = `document.querySelector('#tilo-page .tilo-search-field')`;
  if (await until(`document.activeElement === ${searchField}`, 15_000) === null) problems.push('the search field did not take the caret');
  const appsBefore = await tab.evaluate(`document.querySelectorAll('#tilo-page .tilo-search-group[aria-label="Apps"] .tilo-search-row').length`);
  await type('set');
  const narrowed = await until(
    `(() => { const rows = [...document.querySelectorAll('#tilo-page .tilo-search-group[aria-label="Apps"] .tilo-search-row')];
      return rows.length > 0 && rows.length < ${appsBefore} && rows.some(row => (row.innerText || '').includes('Settings')); })()`,
    30_000,
  );
  step('00b-search typed', {appsBefore, rows: await tab.evaluate(`[...document.querySelectorAll('#tilo-page .tilo-search-row')].map(a => (a.innerText || '').replace(/\\s+/g, ' ').trim()).slice(0, 8)`)});
  if (appsBefore === 0) problems.push('the search page lists no apps with nothing typed');
  if (narrowed === null) problems.push('typing did not narrow the search to Settings');
  await look('00c-search-narrowed');

  await openPage('first open');
  await look('01-notes-wide');

  await press(control('New note'), 'New note');
  if (await until(`document.activeElement === ${title}`, 15_000) === null) problems.push('a new note did not put the caret in its title');
  await type('Garden plan for the spring');
  if (await until(`${title}?.value === 'Garden plan for the spring'`, 15_000) === null) problems.push('typing a title did not show in the field');
  await sleep(800);
  await look('02-typed');

  await press(control('New note'), 'New note');
  if (await until(`document.activeElement === ${title}`, 15_000) === null) problems.push('a second new note did not put the caret in its title');
  await type('Groceries for the week');
  if (await until(`${title}?.value === 'Groceries for the week'`, 15_000) === null) problems.push('typing the second title did not show in the field');
  await sleep(800);
  await look('03-second-note');

  await press(`${rows}.find(r => (r.innerText || '').includes('Garden')) ?? null`, 'the Garden note in the list');
  if (await until(`${title}?.value === 'Garden plan for the spring'`, 15_000) === null) problems.push('a row click did not open that note');
  await sleep(500);
  await look('04-other-note');

  await tab.evaluate('history.back()');
  if (await until(`${title}?.value === 'Groceries for the week'`, 15_000) === null) problems.push('Back did not return to the note before');
  await sleep(500);
  await look('05-after-back');

  await tab.evaluate('history.forward()');
  if (await until(`${title}?.value === 'Garden plan for the spring'`, 15_000) === null) problems.push('Forward did not return to the note after');
  await sleep(500);
  await look('06-after-forward');

  resetWire();
  await tab.reload();
  const reloaded = await until('document.querySelector("#tilo-page [data-p]")', 60_000);
  await sleep(800);
  step('reload', {
    ms: reloaded,
    documentBytes: wire.doc,
    scriptBytes: wire.script,
    otherBytes: wire.other,
    marked: Math.round(await tab.evaluate(`performance.getEntriesByName('tilo-page-shown')[0]?.startTime ?? 0`).catch(() => 0)),
  });
  const afterReload = await look('07-reloaded');
  if (afterReload.titleField !== 'Garden plan for the spring') problems.push(`a reload did not show the note its address names (it showed ${JSON.stringify(afterReload.titleField)})`);

  await sized(PHONE);
  await sleep(800);
  await look('08-phone');
  const pressed = await press(`[...document.querySelectorAll('#tilo-page [data-a=back]')].find(e => e.offsetParent) ?? null`, 'the phone back');
  await sleep(900);
  step('phone back', {pressed, visibleRows: await tab.evaluate(`${rows}.filter(r => r.offsetParent).length`)});
  await look('09-phone-back');
  await sized(WIDE);

  // The workspace itself, which lists its apps, and each app a person opens
  // in their first hour: every one of them is the page the server renders.
  await openPage('home', '');
  const home = await look('11-home');
  if (home.refused) problems.push(`the workspace's own page was refused (${home.refused})`);
  const links = await tab.evaluate(`[...document.querySelectorAll('#tilo-page a[href^="/w/"]')].map(a => a.getAttribute('href'))`);
  step('home apps', {links});
  if (links.length < 5) problems.push(`the workspace's page offers ${links.length} apps`);
  await press(`document.querySelector('#tilo-page a[href$="/notes"]')`, 'Notes on the workspace page');
  // The page names what it opened: the app's page, and then the note inside
  // it that the app had open last.
  if (await until(`location.pathname.includes('/notes') && document.querySelector('#tilo-page [data-p]')`, 30_000) === null) {
    problems.push('an app on the workspace page did not open');
  }
  await look('12-home-to-notes');

  // The workspace's desktop: the shell's own view, the windows its people have open on any
  // device, each showing its app's own page in its well. The person picks the canvas, opens two
  // apps from the launcher, and moves one window by its frame and sizes it by its edge: the
  // page carries those gestures into the shell, which commits the same arranging actions it
  // commits on a device. A reload shows the windows where the layout keeps them, which is the
  // stored placement.
  await openPage('desktop', 'desktop');
  const desktop = await look('12b-desktop');
  if (desktop.refused) problems.push(`the desktop page was refused (${desktop.refused})`);
  // Two apps from the launcher, each a window on the workspace's layout.
  for (const app of ['Tasks', 'Settings']) {
    await press(`document.querySelector('#tilo-page [aria-label=Launcher]') ?? null`, 'the launcher');
    const listed = await until(
      `[...document.querySelectorAll('#tilo-page [data-a=activate]')].some(e => ((e.getAttribute('aria-label') || e.innerText || '').trim() === '${app}'))`,
      15_000,
    );
    if (listed === null) problems.push(`the launcher listed no ${app}`);
    // The launcher stays open while the person reads it: the press that opened it is the only
    // thing that closes it.
    await sleep(900);
    if (!(await tab.evaluate(`!!document.querySelector('#tilo-page [data-w=Autocomplete]')`))) {
      problems.push(`the launcher closed itself before ${app} was chosen`);
    }
    await press(
      `[...document.querySelectorAll('#tilo-page [data-a=activate]')].find(e => ((e.getAttribute('aria-label') || e.innerText || '').trim() === '${app}')) ?? null`,
      `${app} in the launcher`,
    );
  }
  const opened = await until(
    `document.querySelectorAll('#tilo-page [data-well] iframe').length >= 2`,
    30_000,
  );
  step('12b-desktop opened', {ms: opened, iframes: await tab.evaluate(
    `[...document.querySelectorAll('#tilo-page [data-well] iframe')].map(f => new URL(f.src).pathname)`,
  ).catch(() => [])});
  if (opened === null) problems.push('the two apps the person opened did not show as windows');
  await look('12c-desktop-window');
  // The person's canvas, picked from the shell's own style menu: the same windows, each in its
  // frame, moved and sized by its frame.
  await press(
    `[...document.querySelectorAll('#tilo-page [data-p]')].find(e => /style and workspaces$|^Showing /.test(e.getAttribute('aria-label') || '')) ?? null`,
    'the desktop’s style switch',
  );
  const styleRow = await until(
    `[...document.querySelectorAll('#tilo-page [data-a=activate]')].some(e => /in its own frame/i.test(e.innerText || ''))`,
    15_000,
  );
  if (styleRow === null) problems.push('the style menu offered no canvas to pick');
  await press(
    `[...document.querySelectorAll('#tilo-page [data-a=activate]')].find(e => /in its own frame/i.test(e.innerText || '')) ?? null`,
    'the canvas style',
  );
  const twoWindows = await until(
    `document.querySelectorAll('#tilo-page [data-w=Map]').length > 0
      && document.querySelectorAll('#tilo-page [data-w=WindowFrame]').length >= 2`,
    30_000,
  );
  step('12b-desktop canvas', {ms: twoWindows});
  if (twoWindows === null) problems.push('the desktop page did not draw the two windows on its canvas');
  // The canvas's own setting, in the style's settings panel: a window lands where it is let go,
  // not on the grid, so what the drag commits is what the person did.
  await press(
    `[...document.querySelectorAll('#tilo-page [data-p]')].find(e => /style and workspaces$|^Showing /.test(e.getAttribute('aria-label') || '')) ?? null`,
    'the canvas’s style switch',
  );
  const settingsRow = await until(
    `[...document.querySelectorAll('#tilo-page [data-a=activate]')].some(e => /^Settings for /.test((e.getAttribute('aria-label') || e.innerText || '').trim()))`,
    15_000,
  );
  if (settingsRow === null) problems.push('the style menu offered no settings for the canvas');
  await press(
    `[...document.querySelectorAll('#tilo-page [data-a=activate]')].find(e => /^Settings for /.test((e.getAttribute('aria-label') || e.innerText || '').trim())) ?? null`,
    'the canvas’s settings',
  );
  const snap = await until(
    `document.querySelectorAll('#tilo-page [data-w=FloatingPanel] [aria-label="Snap places to a grid"]').length > 0`,
    15_000,
  );
  if (snap === null) problems.push('the canvas settings offered no grid setting');
  await press(
    `document.querySelector('#tilo-page [data-w=FloatingPanel] [aria-label="Snap places to a grid"]') ?? null`,
    'the grid setting',
  );
  await until(
    `document.querySelectorAll('#tilo-page [data-w=FloatingPanel] [aria-label="Snap places to a grid"][aria-checked=false], #tilo-page [data-w=FloatingPanel] [aria-label="Snap places to a grid"][aria-pressed=false]').length > 0`,
    15_000,
  );
  await press(
    `document.querySelector('#tilo-page [data-w=FloatingPanel] [aria-label=Close]') ?? null`,
    'the settings panel’s close',
  );

  // The window's frame on the page, measured: where it is, how big, and which one shows Tasks.
  const frames = async () => JSON.parse(await tab.evaluate(`JSON.stringify(
    [...document.querySelectorAll('#tilo-page [data-w=WindowFrame]')].map(e => {
      const r = e.getBoundingClientRect();
      return {x: r.x, y: r.y, w: r.width, h: r.height, tasks: /tasks/.test(e.querySelector('iframe')?.src || '')};
    }))`));
  // A drag a person makes: the press, the motions, and the release, a few at a time.
  const drag = async (from, to) => {
    await tab.send('Input.dispatchMouseEvent', {type: 'mousePressed', x: from.x, y: from.y, button: 'left', clickCount: 1});
    for (let i = 1; i <= 6; i++) {
      await tab.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved',
        x: Math.round(from.x + (to.x - from.x) * i / 6),
        y: Math.round(from.y + (to.y - from.y) * i / 6),
        button: 'left',
        buttons: 1,
      });
      await sleep(30);
    }
    await tab.send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: to.x, y: to.y, button: 'left', clickCount: 1});
  };
  const before = await frames();
  const movedWindow = before.find(f => f.tasks) ?? before[0];
  if (before.length < 2) problems.push(`the desktop page showed ${before.length} windows`);
  // By the bar, clear of its controls at the trailing end, and away from the well.
  await drag({x: movedWindow.x + 26, y: movedWindow.y + 12}, {x: movedWindow.x + 146, y: movedWindow.y + 76});
  const moved = await until(
    `(() => { const r = [...document.querySelectorAll('#tilo-page [data-w=WindowFrame]')].map(e => e.getBoundingClientRect());
      return r.some(q => Math.abs(q.x - ${movedWindow.x}) > 60 || Math.abs(q.y - ${movedWindow.y}) > 30); })()`,
    30_000,
  );
  step('12d-desktop moved', {ms: moved, before: movedWindow, after: (await frames()).find(f => f.tasks)});
  if (moved === null) problems.push('dragging a window by its frame changed nothing');
  // Its bottom edge, just outside the frame where the canvas keeps the grip, and away from the
  // other window beside it: dragging it down sizes this window.
  const at = (await frames()).find(f => f.tasks) ?? (await frames())[0];
  const edge = {x: Math.round(at.x + at.w / 2), y: Math.round(at.y + at.h) + 3};
  await drag(edge, {x: edge.x, y: edge.y + 40});
  const grown = await until(
    `(() => { const q = [...document.querySelectorAll('#tilo-page [data-w=WindowFrame]')]
        .map(e => e.getBoundingClientRect()).find(r => Math.abs(r.height - ${at.h}) > 20);
      return !!q; })()`,
    30_000,
  );
  step('12e-desktop sized', {ms: grown, before: at, after: (await frames()).find(f => f.tasks)});
  if (grown === null) problems.push('dragging a window’s edge changed no size');
  // A window's app page again: moving a frame redraws the shell around the well, and the app's
  // page loads again in it.
  const drawn = async () => until(
    `[...document.querySelectorAll('#tilo-page [data-well] iframe')].every(f => { try { return !!f.contentDocument?.querySelector('[data-p]'); } catch { return false; } })`,
    30_000,
  );
  const drawnAgain = await drawn();
  step('12e2-desktop windows drawn', {ms: drawnAgain});
  if (drawnAgain === null) problems.push('the windows did not show their apps’ pages again');

  // The launcher over the desktop, as a person opens it: the field and the apps it lists, over
  // what they were working on, kept in a picture of its own.
  const launcherShots = async where => {
    await press(`document.querySelector('#tilo-page [aria-label=Launcher]') ?? null`, 'the launcher');
    const opened = await until(`document.querySelector('#tilo-page [data-w=Autocomplete]')`, 15_000);
    if (opened === null) problems.push(`the launcher opened nothing (${where})`);
    await look(where);
    // The dock's entry closes what it opened; a press that found it closed opens it, so a second
    // press is the way out either way.
    await press(`document.querySelector('#tilo-page [aria-label=Launcher]') ?? null`, 'the launcher, closed');
    if (await until(`!document.querySelector('#tilo-page [data-w=Autocomplete]')`, 5_000) === null) {
      await press(`document.querySelector('#tilo-page [aria-label=Launcher]') ?? null`, 'the launcher, closed again');
      await until(`!document.querySelector('#tilo-page [data-w=Autocomplete]')`, 15_000);
    }
  };

  // The two shapes a page shows the person's desktop in, so a reviewer sees both themes.
  const kept = await frames();
  await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'light'}]});
  await sleep(900);
  // A look the page draws whole: the windows' pages load again in it.
  await drawn();
  await look('12f-desktop-light');
  await launcherShots('12f2-launcher-light');
  await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'dark'}]});
  await sleep(900);
  await drawn();
  await look('12g-desktop-dark');
  await launcherShots('12g2-launcher-dark');
  await tab.send('Emulation.setEmulatedMedia', {features: []});
  // A phone's screen: the launcher over the desktop in its narrow shape.
  await sized(PHONE);
  await launcherShots('12g3-launcher-phone');
  await sized(WIDE);
  // A reload draws the windows from the layout the device stored: where they stand and how big
  // they are is what the gestures committed, not what the page remembered.
  resetWire();
  await tab.reload();
  const redrawn = await until('document.querySelectorAll("#tilo-page [data-w=WindowFrame]").length >= 2', 60_000);
  const after = await frames();
  const redrawnPages = await drawn();
  step('12h-desktop reloaded', {ms: redrawn, pages: redrawnPages, kept, after});
  if (redrawnPages === null) problems.push('a reload did not show the windows’ apps again');
  if (redrawn === null) problems.push('a reload did not show the two windows again');
  else {
    const one = (list) => list.find(f => f.tasks) ?? list[0];
    const was = one(kept);
    const now = one(after);
    if (Math.abs(now.x - was.x) > 4 || Math.abs(now.y - was.y) > 4) {
      problems.push(`a reload did not keep the window where it was moved (${JSON.stringify(was)} then ${JSON.stringify(now)})`);
    }
    if (Math.abs(now.w - was.w) > 4 || Math.abs(now.h - was.h) > 4) {
      problems.push(`a reload did not keep the window’s size (${JSON.stringify(was)} then ${JSON.stringify(now)})`);
    }
  }
  await look('12i-desktop-reloaded');
  // The apps a person opens in their first hour: each is the page the server
  // renders. An app that is not in this build's catalogue is said, not
  // failed: which apps the page serves is the catalogue's, and the walk is
  // here to prove the ones it does serve.
  for (const app of ['file-explorer', 'settings', 'tasks', 'chat', 'mail']) {
    await openPage(app, app);
    const seen = await look(`13-${app}`);
    if (seen.refused && seen.refused !== '"no_such_app"') problems.push(`${app}: refused (${seen.refused})`);
    else if (!seen.refused && !seen.elements) problems.push(`${app}: shows nothing`);
  }
  step('13-apps', {served: await tab.evaluate(`[...document.querySelectorAll('#tilo-page [data-p]')].length > 0`)});

  // The system's search, as the workspace answers it: the page keeps no index
  // of its own, so a word finds what the person's records hold and a row opens
  // the page that shows it.
  await openPage('search', 'search');
  const later = await look('14-search');
  if (later.refused) problems.push(`search: refused (${later.refused})`);
  if (await until(`document.activeElement === ${searchField}`, 15_000) === null) problems.push('the search field did not take the caret on the way back');
  await type('Groceries');
  const found = await until(
    `[...document.querySelectorAll('#tilo-page .tilo-search-row')].some(a => (a.innerText || '').includes('Groceries'))`,
    30_000,
  );
  const foundRows = await tab.evaluate(
    `[...document.querySelectorAll('#tilo-page .tilo-search-row')].map(a => ({text: (a.innerText || '').replace(/\\s+/g, ' ').trim(), href: a.getAttribute('href')})).slice(0, 10)`,
  );
  step('14-search found', {ms: found, rows: foundRows});
  if (found === null) problems.push('searching for a note the workspace holds found nothing');
  await look('15-search-found');
  await press(
    `[...document.querySelectorAll('#tilo-page .tilo-search-row')].find(a => (a.innerText || '').includes('Groceries')) ?? null`,
    'the note search found',
  );
  if (await until(`location.pathname.includes('/notes') && ${title}?.value === 'Groceries for the week'`, 30_000) === null) {
    problems.push('a search row did not open the note it found');
  }
  await look('16-search-opened');

  // The appearance the person's browser asks for: a page follows it, as a
  // window follows the system it runs on.
  await openPage('light appearance', '');
  await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-color-scheme', value: 'light'}]});
  await sleep(900);
  await look('17-light');
  await tab.send('Emulation.setEmulatedMedia', {features: []});

  const context = await browser.context();
  await arrive({context, label: 'second'});
  await openPage('second profile', '');
  await look('18-second-profile');
} catch (error) {
  report.error = String(error?.stack ?? error).slice(0, 4000);
  problems.push(report.error);
} finally {
  report.exceptions = (tab?.log ?? []).filter(line => /^EXC|error/i.test(line)).slice(-20);
  report.problems = problems;
  writeFileSync(join(out, 'report.json'), `${JSON.stringify(report, null, 2)}\n`);
  console.log('report', JSON.stringify({problems, exceptions: report.exceptions}));
  await Promise.race([browser.close().catch(() => {}), sleep(8000)]).catch(() => {});
  process.exit(problems.length ? 1 : 0);
}
