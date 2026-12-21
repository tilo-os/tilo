import './press-feedback.test.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {fileURLToPath} from 'node:url';
import {mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {launch, serve} from '../../../../../tools/web/chrome.mjs';

async function fixture(t, engineModule, files = {}, browserOptions = {}) {
  const root = mkdtempSync(join(tmpdir(), 'tilo-forward-'));
  mkdirSync(join(root, 'tilolang-web'));
  writeFileSync(join(root, 'index.html'), '<!doctype html><body></body>');
  writeFileSync(join(root, 'tilolang-web/apps.json'), JSON.stringify(files));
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
  const {hostedResult, ...launchOptions} = browserOptions;
  if (hostedResult) {
    const folder = join(root, 'w/home/word-processor/tl:so.tilo.word-processor:root');
    mkdirSync(folder, {recursive:true});
    writeFileSync(join(folder, 'plan.html'), hostedResult);
    writeFileSync(join(folder, 'notes.html'), hostedResult);
  }
  const server = await serve(root, {also: [fileURLToPath(new URL('../', import.meta.url))]});
  let browser;
  t.after(async () => {
    await browser?.close();
    await server.close();
    rmSync(root, {recursive: true, force: true});
  });
  browser = await launch(launchOptions);
  const tab = await browser.tab();
  await tab.navigate(server.url + '/index.html');
  // Navigation can commit before the parser creates the fixture's head and body.
  await tab.waitFor('location.pathname === "/index.html" && !!document.head && !!document.body');
  return tab;
}


const unavailableItem = 'This item is unavailable. Check your access or try again.';
const refusedToast = '.w-toast-host[aria-live="polite"] > [role="status"][data-toast-text="' + unavailableItem + '"]';

async function checkRefusal(tab, selector) {
  await tab.waitFor(`document.querySelector(${JSON.stringify(selector)})?.checkVisibility({visibilityProperty:true})`, {timeout:5000});
  assert.equal(await tab.evaluate(`document.querySelectorAll(${JSON.stringify(selector)}).length`), 1);
  const {result:{root}} = await tab.send('DOM.getDocument');
  const {result:{nodeId}} = await tab.send('DOM.querySelector', {nodeId:root.nodeId, selector});
  const {result:{node}} = await tab.send('DOM.describeNode', {nodeId});
  const {result:{nodes:tree}} = await tab.send('Accessibility.getFullAXTree');
  const status = tree.find(n => n.backendDOMNodeId === node.backendNodeId);
  assert.equal(status?.role?.value, 'status');
  assert.equal(status.ignored, false);
  const parents = new Map(tree.map(n => [n.nodeId,n.parentId]));
  assert.ok(tree.some(n => {
    if (n.ignored || n.role?.value !== 'StaticText' || n.name?.value !== unavailableItem) return false;
    for (let id = n.parentId; id; id = parents.get(id)) if (id === status.nodeId) return true;
    return false;
  }));
}

test('global Search opens the selected Notes anchor even when titles match', async t => {
  const tab = await fixture(t, `
    const app = 'so.tilo.notes';
    const field = '<div class="w-autocomplete"><input data-input-event="change" role="combobox" data-k="search" autofocus></div>';
    let next = 0, rows = [];
    const records = new Map();
    export default function init() {}
    export function web_open_app(_, path) {
      return JSON.stringify({ok:true, handle:++next, app:{app:path === 'apps/tl/notes' ? app : 'so.tilo.shell'}, body:'<nav></nav>'});
    }
    export function web_hydrate() { return '{"ok":true}'; }
    export function web_set_reading(_, name, raw) {
      const data = JSON.parse(raw);
      if (name === 'desktop:overlays') return JSON.stringify({ok:true, body:data.here === 'launcher' ? field : '<nav></nav>'});
      if (name === 'session:search') window.reading = data;
      if (name === 'session:search' && !data.open) return JSON.stringify({ok:true,body:field});
      if (name !== 'session:search' || !data.open) return '{"ok":true}';
      rows = data.groups.flatMap(group => group.rows);
      return JSON.stringify({ok:true, body:field + '<div role="listbox">' + rows.map((r,i) =>
        '<button role="option" data-ev="press" data-k="pick' + i + '">' + r.title + ' ' + r.subtitle + '</button>').join('') + '</div>'});
    }
    export function web_active_document(handle) {
      const record = records.get(handle);
      return JSON.stringify({ok:true, document:record ? {app, record, windowTitle:'Packing'} : null});
    }
    export function web_act(handle, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'open') {
        window.opened.push(cmd.open);
        const record = window.wrong ? 'root-book/decoy' : cmd.open;
        records.set(handle,record);
        return JSON.stringify({ok:true, body:'<article>' + record + '</article>' +
          '<textarea class="w-block-editor" data-k="words" data-a="edit" data-field="body" data-record="tl:' + app + ':' + record + '">Map</textarea>'});
      }
      if (cmd.note) return JSON.stringify({ok:true,pressed:[{resource:'tl:'+app+':'+records.get(handle),
        action:'edit-block',argument:{block:'body.0',before:cmd.note.before,text:cmd.text}}]});
      const row = rows.find((r,i) => 'pick' + i === cmd.key);
      if (!row && cmd.event !== 'change') return '{"ok":true}';
      return JSON.stringify({ok:true, pressed:[{app:'so.tilo.session', resource:'so.tilo.session',
        action:row ? 'choose-search-row' : 'search', argument:row ? {key:window.heldKey ?? row.key,row:row.index} : {query:cmd.value}}]});
    }
    export function web_close_app(handle) {records.delete(handle);}
  `, {'apps/tl/notes/app.tl':'app so.tilo.notes "Notes" ()', 'apps/tl/shell/app.tl':'app so.tilo.shell "Shell" ()'});
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const app = 'so.tilo.notes', workspace = 'meadow', resource = 'tl:' + app + ':root-book';
    const target = {provider:'tilo.search', address:{resource:'search',action:'find'}};
    const hit = id => ({workspace, app, resource, kind:'record', open:'open', label:'Packing',
      record:'book', item:true, shows:resource + '/' + id, arguments:{anchor:resource + '/' + id}});
    window.opened = [];
    window.queries = [];
    window.retire = new AbortController();
    window.peer = {workspace, resourceScope:{workspace}, userPublicKey:'af'.repeat(32), getSnapshot:() => ({phase:'ready'}),
      actions:{retired:retire.signal,
        catalogue:async ({target}) => {
          if (target?.action === 'edit-block') {
            window.offered = target.resource;
            await new Promise(resolve => {window.release = resolve;});
          }
          return {rows:[]};
        },
        async once(offered, arg) {
          if (JSON.stringify(offered) !== JSON.stringify(target)) throw new Error('Unexpected action');
          window.queries.push(arg.needle);
          if (arg.needle === 'delayed') return new Promise(resolve => {
            window.finishOld = () => resolve({state:'succeeded',output:{value:[hit('old')]}});
          });
          if (arg.needle === 'later') return new Promise((_, reject) => {
            window.finishLate = () => reject(new Error('Cancelled'));
          });
          if (arg.needle === 'Notes') throw new Error('Unavailable');
          if (arg.needle === 'refused') throw new Error('Denied');
          if (['paper receipts', 'direct first', 'paragraph first'].includes(arg.needle)) {
            const block = (id, suffix) => ({...hit(id), subtitle:'Packing', label:'Supplies…',
              arguments:{anchor:resource + '/' + id + suffix}});
            const match = block('two', '#olsyp3aw.8');
            if (arg.needle !== 'paper receipts') {
              const direct = {...hit('two'), label:'Current title', subtitle:'Note'};
              const neighbor = block('one', '#2lsyp3aw.0');
              const value = arg.needle === 'direct first' ? [direct, neighbor, match] : [match, neighbor, direct];
              return {state:'succeeded',output:{value}};
            }
            return {state:'succeeded',output:{value:[
              {...match, shows:hit('one').shows}, {...match, shows:null},
              {...block('locked', '#olsyp3aw.8'), locked:true}, {...block('away', '#olsyp3aw.8'), workspace:'away'},
              {...block('other', '#olsyp3aw.8'), opener:'so.tilo.tasks'},
              {...block('missing', '#olsyp3aw.8'), item:false},
              block('bad', '#olsyp3aw.-1'), block('nested', '#olsyp3aw.8#other'), block('unknown', '#section'),
              block('name', '#body.8'), block('digit', '#1lsyp3aw.8'), block('zero', '#olsyp3aw.08'),
              {...block('numeric', '#olsyp3aw.8'), label:42}, {...hit('blank'), label:'  '},
              match, block('two', '#olsyp3aw.9')]}};
          }
          if (arg.needle === 'Renamed') return {state:'succeeded',output:{value:[
            {...hit('one'),label:'Renamed plan'}, {...hit('two'),label:'Renamed list'}]}};
          const pair = window.context
            ? [{...hit('one'), place:'Dock', subtitle:'Note'}, {...hit('two'), place:'Loft', subtitle:'Note'}]
            : window.opened.length ? [hit('one'),hit('two')] : [hit('two'),hit('one')];
          return {state:'succeeded',output:{value:arg.needle === 'empty' ? [] :
            [{...hit('foreign'),workspace:'elsewhere'}, {...hit('locked'),locked:true},
              {...hit('unsupported'),open:'delete'}, {...hit('wrong'),shows:resource + '/one'},
              {...hit('missing'),arguments:{}}, {...hit('other'),opener:'so.tilo.tasks'},
              {...hit('args'),arguments:{anchor:resource + '/args',unexpected:true}},
              {...hit('foreign-owner'),shows:'tl:so.tilo.tasks:root-tasks/one'},
              ...pair, hit('two')]}};
        },
        async read(provider,key) {
          if (provider === 'store:' + app) return {records:[{record:'book'}]};
          if (provider === app && key === 'book') return {records:[{record:key,document:'aabb'}]};
          throw new Error('Unrelated read');
        }
      }};
    window.shell = mountWebShell({peer});
    window.picks = () => [...document.querySelectorAll('button[data-k^=pick]')];
  })()`);
  await tab.waitFor('document.documentElement.dataset.entry === "open"', {timeout:5000});
  const search = async text => {
    const count = await tab.evaluate('queries.length');
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'k',modifiers:2});
    await tab.waitFor('document.activeElement.role === "combobox"', {timeout:5000});
    await tab.send('Input.insertText', {text});
    await t.waitFor(async () => {
      assert.deepEqual(await tab.evaluate('[queries.length, queries.at(-1)]'), [count + 1, text]);
    }, {timeout:5000});
  };
  for (const id of ['one','two']) {
    const expected = id === 'one' ? ['Packing · 2 Notes', 'Packing · 1 Notes'] : ['Packing · 1 Notes', 'Packing · 2 Notes'];
    await search('Packing');
    await tab.waitFor('picks().length === 2', {timeout:5000});
    assert.deepEqual(await tab.evaluate('picks().map(b => b.innerText)'), expected);
    const {result: {nodes}} = await tab.send('Accessibility.getFullAXTree');
    assert.deepEqual(nodes.filter(n => n.role?.value === 'option').map(n => n.name.value), expected);
    await tab.evaluate('picks()[1].focus()');
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', code:'Enter', windowsVirtualKeyCode:13, text:'\r'});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
    await tab.waitFor(`document.querySelector('.w-split-pane article')?.innerText === 'root-book/${id}'`, {timeout:5000});
  }
  assert.deepEqual(await tab.evaluate('opened'), ['root-book/one','root-book/two']);
  // A stale row index cannot override the original key after a rename and reorder.
  await search('Renamed');
  await tab.waitFor('picks().length === 2', {timeout:5000});
  assert.deepEqual(await tab.evaluate('picks().map(b => b.innerText)'), ['Renamed plan Notes','Renamed list Notes']);
  await tab.evaluate('window.heldKey="res:tl:so.tilo.notes:root-book/missing"; picks()[1].click()');
  await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
  assert.deepEqual(await tab.evaluate('opened'), ['root-book/one','root-book/two']);
  assert.equal(await tab.evaluate('document.querySelector(".w-split-pane article")?.innerText'), 'root-book/two');
  await tab.evaluate('window.heldKey="res:tl:so.tilo.notes:root-book/one"; picks()[1].click()');
  await tab.waitFor('document.querySelector(".w-split-pane article")?.innerText === "root-book/one"', {timeout:5000});
  assert.deepEqual(await tab.evaluate('opened'), ['root-book/one','root-book/two','root-book/one']);
  await tab.evaluate('window.heldKey = null; window.wrong = window.context = true');
  await search('Packing');
  await tab.waitFor('picks().length === 2', {timeout:5000});
  assert.deepEqual(await tab.evaluate('picks().map(b => b.innerText)'), ['Packing Dock · Note','Packing Loft · Note']);
  await tab.evaluate('picks()[1].click()');
  await checkRefusal(tab, refusedToast);
  assert.equal(await tab.evaluate('document.body.innerText.includes("root-book/decoy")'), false);
  assert.equal(await tab.evaluate('document.querySelector(".w-split-pane article")?.innerText'), 'root-book/one');
  await tab.evaluate('window.wrong = false');
  for (const query of ['direct first', 'paragraph first']) {
    await search(query);
    await tab.waitFor('picks().length === 2', {timeout:5000});
    const key = 'res:tl:so.tilo.notes:root-book/two' + (query === 'direct first' ? '' : '#olsyp3aw.8');
    assert.deepEqual(await tab.evaluate('[picks().map(b => b.innerText), reading.groups.at(-1).rows[0].key]'),
      [['Current title Note', 'Packing Supplies…'], key]);
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Escape'});
  }
  await search('paper receipts');
  await tab.waitFor('picks().length === 1', {timeout:5000});
  assert.deepEqual(await tab.evaluate('[picks()[0].innerText, reading.groups.at(-1).rows[0].key]'),
    ['Packing Supplies…', 'res:tl:so.tilo.notes:root-book/two#olsyp3aw.8']);
  await tab.evaluate('picks()[0].click()');
  await tab.waitFor('document.querySelector(".w-split-pane article")?.innerText === "root-book/two"', {timeout:5000});
  await search('Packing');
  await tab.waitFor('picks().length === 2', {timeout:5000});
  await tab.evaluate('picks()[0].click()');
  await tab.waitFor('document.querySelector(".w-split-pane article")?.innerText === "root-book/one"', {timeout:5000});
  const escape = () => tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Escape'});
  const unavailable = 'document.body.innerText.includes("Workspace search is unavailable.")';
  await search('empty');
  assert.deepEqual(await tab.evaluate('[window.reading.open,window.reading.searching,picks().length]'), [true,false,0]);
  assert.equal(await tab.evaluate(unavailable), false);
  await escape();
  await search('refused');
  await tab.waitFor(unavailable, {timeout:5000});
  // Only a completed, open empty reading tells the launcher "Nothing matches".
  assert.equal(await tab.evaluate('window.reading.open || window.reading.searching'), false);
  await escape();
  assert.equal(await tab.evaluate(unavailable), false);
  await search('delayed');
  await escape();
  await search('later');
  assert.equal(await tab.evaluate('window.reading.open && window.reading.searching'), true);
  await escape();
  await tab.evaluate('shell.setLocale("de-DE")');
  await search('Notes');
  const german = 'document.body.innerText.includes("Die Suche im Arbeitsbereich ist nicht verfügbar.")';
  await tab.waitFor(german, {timeout:5000});
  assert.deepEqual(await tab.evaluate('[window.reading.open, window.reading.searching, picks().map(b => b.innerText)]'),
    [true, false, ['Notes']]);
  // Keep the compiled launcher's local suggestion selected as results arrive.
  assert.equal(await tab.evaluate('reading.groups[0].rows[0].key'), 'applications:so.tilo.notes');
  await escape();
  await search('Packing');
  await tab.waitFor('picks().length === 2', {timeout:5000});
  await tab.evaluate('finishOld(); finishLate(); new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
  assert.equal(await tab.evaluate(unavailable), false);
  assert.equal(await tab.evaluate(german), false);
  assert.deepEqual(await tab.evaluate('[window.reading.query, picks().length]'), ['Packing', 2]);
  await escape();
  await tab.evaluate(`window.draft = document.querySelector('.w-split-pane textarea');
    draft.focus(); draft.setSelectionRange(3,3)`);
  await tab.send('Input.insertText',{text:' board'});
  await tab.evaluate('draft.blur()');
  await tab.waitFor('window.offered === "tl:so.tilo.notes:root-book/one"', {timeout:5000});
  await search('Packing');
  await tab.waitFor('picks().length === 2');
  await tab.evaluate('picks()[1].click()');
  await tab.waitFor('document.activeElement.textContent === "Weiter bearbeiten"');
  await tab.evaluate('document.activeElement.click(); release()');
  assert.deepEqual(await tab.evaluate('[draft.isConnected,draft.value]'), [true,'Map board']);
  await search('Packing');
  await tab.waitFor('picks().length === 2');
  await tab.evaluate('retire.abort()');
  await tab.waitFor('picks().length === 0', {timeout:5000});
  assert.deepEqual(await tab.evaluate('opened'), [
    'root-book/one','root-book/two','root-book/one','root-book/two','root-book/two','root-book/one']);
  await tab.evaluate('shell.dispose()');
});

test('the native editor reports the displayed detail and withdraws it on loss of access', async t => {
  const tab = await fixture(t, `
    const app = 'so.tilo.notes';
    // Deliberately misleading input: native clients must use the renderer target.
    const body = '<input data-record="decoy"><button data-a="open" data-open="root-book/two">Other</button>';
    let record = null;
    export default function init() {}
    export function web_open_app() {
      record = null;
      return JSON.stringify({ok: true, app: {app}, handle: 1, packages: [{app: 'so.tilo.mail'}], body});
    }
    export function web_hydrate(handle, raw) {
      if (JSON.parse(raw).forget?.length) record = null;
      return JSON.stringify({ok: true, body});
    }
    export function web_set_reading() { throw new Error('Unexpected platform reading'); }
    export function web_active_document() {
      return JSON.stringify({ok: true, document: record ? {app, record, windowTitle: 'Plan'} : null});
    }
    export function web_act(handle, raw) {
      const {open} = JSON.parse(raw);
      record = open === 'root-book/missing' ? 'root-book/one' : open;
      return JSON.stringify({ok: true, body, pressed: []});
    }
    export function web_close_app() {}
  `, {'apps/tl/notes/app.tl': 'app so.tilo.notes "Notes" ()'});
  const result = await tab.evaluate(`(async () => {
    const {attachNativeHost} = await import('/native-host.mjs');
    const app = 'so.tilo.notes';
    let device, update, revoked = false, interrupted = false, reads = [], calls = 0;
    const peer = {
      userPublicKey: 'af'.repeat(32), workspace: 'ws-fixture', getSnapshot: () => ({phase: 'ready'}),
      actions: {
        catalogue: async () => ({rows: []}),
        once: async () => { calls++; throw new Error('Unexpected action'); },
        read: async (provider, key, opts) => {
          reads.push(provider);
          if (revoked) throw Object.assign(new Error('Denied'), {code: 'denied'});
          if (provider === 'store:' + app) return {records: [{record: 'book'}, {record: 'other'}]};
          if (interrupted && key === 'book') throw new Error('Transport stopped');
          if (provider === app && ['book', 'other'].includes(key)) return {records: [{record: key, document: 'aabb'}]};
          throw new Error('Unrelated read');
        },
      },
      live: {onDurable: receive => { update = receive; return () => {}; }},
    };
    const attached = attachNativeHost({peer, host: {device: value => { device = value; }}});
    const element = document.body.appendChild(document.createElement('div'));
    const open = record => device.openLive(element, {app, record, onStatus() {}});
    const primary = await open('@tilo:package-primary');
    const initially = primary.state().record;
    element.querySelector('button').click();
    const chosen = primary.state().record;
    primary.cleanup();
    let refused = false;
    try { await open('root-book/missing'); } catch { refused = true; }
    const explicit = await open('root-book/one');
    const confirmed = explicit.state().record;
    interrupted = true;
    update({record: {app}});
    await new Promise(resolve => setTimeout(resolve, 160));
    const incomplete = explicit.state().record;
    interrupted = false;
    update({record: {app}});
    await new Promise(resolve => setTimeout(resolve, 160));
    const recovered = explicit.state().record;
    revoked = true;
    update({record: {app: 'workspace/access'}});
    const withdrawn = explicit.state().record;
    await new Promise(resolve => setTimeout(resolve, 160));
    const after = explicit.state().record;
    await attached.dispose();
    return {initially, chosen, refused, confirmed, incomplete, recovered, withdrawn, after, closed: !element.firstChild,
      publicEntry: typeof window.tiloOpen, apps: [...new Set(reads)], calls};
  })()`);
  assert.deepEqual(result, {
    initially: null, chosen: 'root-book/two', refused: true, confirmed: 'root-book/one',
    incomplete: null, recovered: 'root-book/one', withdrawn: null, after: null, closed: true, publicEntry: 'undefined',
    apps: ['store:so.tilo.notes', 'so.tilo.notes'], calls: 0,
  });
});

async function splitNote(t, paragraph, withNotice = false) {
  const tab = await fixture(t, `
    const app = 'so.tilo.notes';
    const paragraph = ${paragraph};
    let next = 0;
    const rows = new Map();
    const render = h => {
      const row = rows.get(h);
      const bind = ' data-record="tl:' + app + ':' + row.id + '" data-a="edit"';
      const notice = ${withNotice} && row.id === 'root-book/main'
        ? '<div class="w-notices"><div class="w-notice" role="status"><span>Attachment pending</span></div></div>' : '';
      return JSON.stringify({ok:true,handle:h,app:{app},body:notice +
        (paragraph ? '<textarea class="w-block-editor" data-k="words" data-field="body"'
          : '<textarea data-single-line data-k="title" data-field="dpj7scfe"') + bind + '>' + row.title + '</textarea>'});
    };
    export default function init() {}
    export function web_open_app(_, path) {
      const h = ++next;
      rows.set(h,{id:'root-book/main',title:'Map'});
      if (path !== 'apps/tl/notes') return JSON.stringify({ok:true,handle:h,body:'<span></span>'});
      return render(h);
    }
    export function web_active_document(h) {
      return JSON.stringify({ok:true,document:{app,record:rows.get(h).id,windowTitle:rows.get(h).title}});
    }
    export function web_hydrate(h) {return render(h);}
    export function web_act(h, raw) {
      const cmd = JSON.parse(raw);
      const row = rows.get(h);
      if (cmd.kind === 'open') {
        row.id = cmd.open === 'root-book/missing' ? 'root-book/decoy' : cmd.open;
        if (row.id === 'root-book/decoy') row.title = 'Wrong destination';
        return render(h);
      }
      if (paragraph ? !cmd.note : cmd.kind !== 'edit') return '{"ok":true}';
      const resource = 'tl:' + app + ':' + row.id;
      row.title = cmd.text;
      return JSON.stringify({...JSON.parse(render(h)),pressed:[paragraph
        ? {resource,action:'edit-block',argument:{block:'body.0',before:cmd.note.before,text:cmd.text}}
        : {resource,action:'edit-text',argument:{field:'dpj7scfe',value:cmd.text}}]});
    }
    export function web_close_app(h) {rows.delete(h);}
  `, {'apps/tl/notes/app.tl': 'app so.tilo.notes "Notes" ()'});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:1400,height:840,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.calls = [];
    window.scope = {workspace:'garden'};
    window.retire = new AbortController();
    window.offer = Promise.withResolvers();
    window.pending = 0;
    window.peer = {
      userPublicKey:'editor', workspace:'garden', get resourceScope() {return window.scope;}, getSnapshot:()=>({phase:'ready'}),
      actions:{retired:retire.signal,
        async read(provider,key,opts) {
          if (provider === 'store:so.tilo.notes') {
            if (window.delay) {
              const next = window.delay;
              window.delay = null;
              window.waiting = true;
              await next.promise;
            }
            return {records:[{record:'book'}]};
          }
          if (provider === 'so.tilo.notes' && key === 'book') return {records:[{record:key,document:window.savedSide ? 'ccdd' : 'aabb'}]};
          return {records:[]};
        },
        async catalogue({provider,target}) {
          if (!target) return {rows:[]};
          if (target.resource.endsWith('/side')) {
            window.pending++;
            await offer.promise;
            window.pending--;
          }
          return {rows:[{provider,address:target}]};
        },
        async once(target,arg) {
          calls.push([target.address.resource,target.address.action,arg]);
          if (${paragraph}) throw new Error('Rejected');
          if (target.address.resource.endsWith('/side')) window.savedSide = true;
          return {state:'succeeded'};
        },
      },
    };
    window.shell = mountWebShell({peer,route:{app:'so.tilo.notes'},
      switchWorkspace:async workspace => ({...peer,workspace,resourceScope:{workspace},actions:{...peer.actions}})});
    window.main = () => document.querySelector('.w-split-primary textarea');
    window.discard = () => document.querySelector('dialog[open] button:last-child')?.click();
    window.side = () => document.querySelector('.w-split-pane textarea');
    window.start = field => {field.focus();field.setSelectionRange(field.value.length,field.value.length)};
  })()`);
  await tab.waitFor('main() && document.documentElement.dataset.entry === "open"',{timeout:5000});
  assert.equal(await tab.evaluate("shell.openSplitPane({app:'so.tilo.notes',record:'root-book/side'})"),true);
  assert.deepEqual(await tab.evaluate("[main(),side()].map(f=>[!!f.offsetWidth,f.dataset.record])"),
    [[true,'tl:so.tilo.notes:root-book/main'],[true,'tl:so.tilo.notes:root-book/side']]);
  const until = expression => t.waitFor(async () => assert.equal(await tab.evaluate(expression),true),{timeout:5000});
  return {tab, until};
}

async function browserPress(t, library = false) {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,body:'${library ? '<button data-ev="choose" data-k="library">Library</button>' : '<button data-ev="press" data-k="find">Find</button>'}<button data-a="back">Back</button>' });
    }
    export function web_act(_, raw) {
      if (JSON.parse(raw).key !== '${library ? 'library' : 'find'}') return '{"ok":true}';
      return JSON.stringify({ok:true,pressed:window.batch || [{resource:window.pageId,action:window.findAction || 'find_in_page',
        invocation:String(++window.presses),argument:window.libraryArgs || {text:'oak'}}]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const {browserCommandFailure} = await import('/shell/window-tabs.mjs');
    const {createWorkspaceClient} = await import('/shell/client.mjs');
    const app = 'so.tilo.browser';
    window.pageId = 'tl:so.tilo.browser:pages/oak';
    window.presses = 0;
    window.lookups = 0;
    window.sent = [];
    window.notices = [];
    const peer = {workspace:'garden', userPublicKey:'reader',
      resourceScope:{workspace:'garden',origin:location.origin,hostDevice:'desk'}, actions:{
        async catalogue({provider,target}) {
          lookups++;
          const availability = !window.findAction && presses === 1 ? {state:'unavailable',code:'offline',reason:'Offline'} : {state:'available'};
          return {rows:[{provider,action:{address:target,contract:{availability}}}],exhausted:true};
        },
        async once(target) {
          sent.push(target);
          if (presses === 2) return {state:'failed',error:{code:'unknown_action',message:'private detail'}};
          return {state:'unknown',message:'not offered'};
        },
      }};
    window.client = createWorkspaceClient(peer);
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/browser',appId:app,client,locale:'de-DE',onReady,onToast:x=>notices.push(x),
      windowBar:{selected:()=>!window.replaced,commandFailure:browserCommandFailure,onAddress(){},onAddressReady(){}}}));
  })()`);
  return tab;
}

test('a direct Browser press distinguishes an unavailable command from an unknown outcome', async t => {
  const tab = await browserPress(t);
  for (const count of [1,2,3]) {
    await tab.evaluate('pane.surface.querySelector("button[data-k=find]").click()');
    // Translation finishes asynchronously. The callback doesn't change the DOM.
    await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'), count), {timeout:5000});
    assert.deepEqual(await tab.evaluate('[presses, lookups, sent.length]'), [count, count, count - 1]);
  }
  const target = {provider:'so.tilo.browser',
    address:{resource:'tl:so.tilo.browser:pages/oak',action:'find_in_page'}};
  assert.deepEqual(await tab.evaluate('sent'), [target,target]);
  const notices = await tab.evaluate('notices');
  assert.deepEqual(notices.map(x=>x.pressFailure), [true,true,true]);
  assert.match(notices[0].title, /Seitensuche.*Browsers/);
  assert.equal(notices[1].title, notices[0].title);
  assert.match(notices[2].title, /nicht bestätigt/);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Browser Find reports only its own negative page answers, including after observation', async t => {
  const tab = await browserPress(t);
  const until = expression => t.waitFor(async () => assert.equal(await tab.evaluate(expression), true), {timeout:5000});
  await tab.evaluate(`{
    window.observed = [];
    window.results = [];
    client.onEvent(e => { if (e.type === 'action') results.push(e.output.value); });
    window.denied = {ok:false, code:'refused', message:'private detail'};
    window.allowed = {ok:true, code:'', message:'private result'};
    window.complete = value => ({state:'succeeded',output:{value,resources:[]}});
    client.peer.actions.once = async target => {
      sent.push(target);
      if (mode === 'lost') throw new Error('refused: private detail');
      if (mode === 'wait') return {state:'accepted',invocation:'provider-'+presses};
      if (mode === 'empty') return complete(undefined);
      return complete(mode === 'allow' ? allowed : denied);
    };
    client.peer.actions.observe = id => {
      observed.push(id);
      return new Promise(resolve => window.finish = resolve);
    };
    window.press = (action, delivery) => {
      window.findAction = action;
      window.mode = delivery;
      pane.surface.querySelector('button[data-k=find]').click();
    };
  }`);
  await tab.evaluate("press('find_in_page','deny')");
  await until('notices.length === 1');
  await tab.evaluate("press('find_page_text','wait')");
  await until('observed.length === 1');
  assert.equal(await tab.evaluate('notices.length'), 1);
  await tab.evaluate("finish(complete({ok:false,code:'failed',message:'private detail'}))");
  await until('notices.length === 2');
  await tab.evaluate("press('find_in_page','allow')");
  await until('results.length === 3');
  await tab.evaluate("press('find_page_text','empty')");
  await until('results.length === 4');
  await tab.evaluate("press('stop_finding','deny')");
  await until('results.length === 5');
  await tab.evaluate("pageId = 'tl:so.tilo.notes:book/oak'; press('find_in_page','deny')");
  await until('results.length === 6');
  await tab.evaluate("pageId = 'tl:so.tilo.browser:pages/oak'; press('find_in_page','wait')");
  await until('observed.length === 2');
  await tab.evaluate(`pane.surface.querySelector('[data-a=back]').click(); finish(complete(denied))`);
  await until('results.length === 7');
  await tab.evaluate("press('find_page_text','lost')");
  await until('notices.length === 3');
  await tab.evaluate("press('find_in_page','wait')");
  await until('observed.length === 3');
  await tab.evaluate("client.peer.userPublicKey = 'other'; finish(complete(denied))");
  await until('results.length === 8');
  assert.deepEqual(await tab.evaluate('[presses,lookups,observed]'), [9,9,['provider-2','provider-7','provider-9']]);
  assert.deepEqual(await tab.evaluate('sent'), ['find_in_page','find_page_text','find_in_page','find_page_text',
    'stop_finding','find_in_page','find_in_page','find_page_text','find_in_page'].map((action,i) => i === 5 ? {
      provider:'so.tilo.notes',address:{resource:'tl:so.tilo.notes:book/oak',action},
    } : ({
      provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:pages/oak',action},
    })));
  assert.equal(await tab.evaluate(`results[0] === denied && results[1].code === 'failed' && results[1].ok === false &&
    results[2] === allowed && results[3] === undefined && results.slice(4).every(value => value === denied)`), true);
  assert.deepEqual(await tab.evaluate('notices'), [
    'Die Seitensuche wurde abgelehnt.', 'Die Seitensuche ist fehlgeschlagen.',
    'Das Ergebnis dieses Versuchs konnte nicht bestätigt werden.',
  ].map(title => ({title,pressFailure:true})));
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('a linked task keeps its draft, press feedback and the primary Undo independent', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    const tasks = 'so.tilo.tasks', notes = 'so.tilo.notes';
    let next = 0, serial = 0;
    const pages = new Map();
    function check(key) {
      return '<div class="w-list-item" data-resource="tl:so.tilo.tasks:root-list/'+key+'">' +
        '<div class="w-list-row"><label class="w-row-check-target" data-stop-prop="true">' +
        '<input class="w-row-check" type="checkbox" data-ev="check" data-k="'+key+'" data-stop-prop="true"></label>' +
        '<span class="w-row-title">'+key+'</span></div></div>';
    }
    function render(h, pressed = []) {
      const {app,record} = pages.get(h);
      const field = '<textarea data-single-line data-a="edit" data-k="title" data-field="oidkt4g5" data-record="tl:' +
        app+':'+record+'">Hafen</textarea>';
      const body = app === tasks ? field + check('ferry') + check('train') :
        app === notes && record === 'root-book/main' ? field + '<p>Klartext ohne Formatierung</p>' +
        '<div class="w-notices"><div class="w-notice" role="status"><span class="w-notice-msg">Archiviert</span>' +
        '<button class="w-btn" data-ev="press" data-k="undo">Rückgängig</button></div></div>' :
        app === notes ? field : '<nav></nav>';
      return JSON.stringify({ok:true,handle:h,app:{app},body:'<div class="w-root">'+body+'</div>',pressed});
    }
    export default function init() {}
    export function web_open_app(_,path) {
      const h = ++next, app = 'so.tilo.' + path.split('/').pop();
      pages.set(h,{app,record:app === tasks ? 'root-list/main' : 'root-book/main'});
      return JSON.stringify({...JSON.parse(render(h)),css:${JSON.stringify(css)}});
    }
    export function web_active_document(h) {
      return JSON.stringify({ok:true,document:{...pages.get(h),windowTitle:'Hafen'}});
    }
    export function web_hydrate(h) {
      if (pages.get(h).app === tasks) window.refreshes++;
      return render(h);
    }
    export function web_act(h,raw) {
      const cmd = JSON.parse(raw), page = pages.get(h);
      if (cmd.kind === 'open') { page.record = cmd.open; return render(h); }
      const resource = 'tl:'+page.app+':'+page.record;
      if (cmd.kind === 'edit') return JSON.stringify({ok:true,pressed:[
        {resource, action:'edit-text', argument:{field:'oidkt4g5',value:cmd.text}}]});
      if (cmd.kind === 'fire' && cmd.event === 'check' && page.app === tasks) {
        return JSON.stringify({ok:true,pressed:[{invocation:'local-'+(++serial),action:'check',
          resource:'tl:so.tilo.tasks:root-list/'+cmd.key,argument:{done:cmd.value}}]});
      }
      if (cmd.event === 'press' && cmd.key === 'undo' && page.app === notes && page.record === 'root-book/main')
        return JSON.stringify({ok:true,pressed:[{app:'tilo.host',workspace:'garden',provider:'tilo.invocations',
          action:'undo',resource:'archive-7',argument:{}}]});
      return '{"ok":true}';
    }
    export function web_set_locale(h, language) {
      if (pages.get(h).record === 'root-book/other') window.linkedLocale = language;
      return '{"ok":true}';
    }
    export function web_close_app(h) {pages.delete(h);}
  `, {'apps/tl/tasks/app.tl':'app so.tilo.tasks "Tasks" ()',
      'apps/tl/tasks/locales/de-DE.ftl':'d-so-tilo-tasks = Aufgaben',
      'apps/tl/notes/app.tl':'app so.tilo.notes "Notes" ()'});
  const size = (width, height) => tab.send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor:1,mobile:false});
  const settled = () => tab.evaluate(`(async () => {
    await new Promise(resolve => requestAnimationFrame(resolve));
    await Promise.all(document.getAnimations().filter(a => Number.isFinite(a.effect.getComputedTiming().endTime))
      .map(a => a.finished.catch(() => {})));
    await new Promise(resolve => requestAnimationFrame(resolve));
    return true;
  })()`);
  const until = expression => t.waitFor(async () => assert.equal(await tab.evaluate(expression),true),{timeout:5000});
  await size(1024,640);
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.calls = []; window.observed = []; window.refreshes = 0;
    window.replies = [Promise.withResolvers(),Promise.withResolvers()];
    window.finished = 0;
    window.peer = {
      userPublicKey:'editor',workspace:'garden',getSnapshot:()=>({phase:'ready'}),
      get resourceScope(){return {workspace:'garden',origin:location.origin,hostDevice:'desk'};},
      actions:{retired:new AbortController().signal,
        async read(provider,key) {
          if (provider === 'store:so.tilo.tasks') return {records:[{record:'list'}]};
          if (provider === 'store:so.tilo.notes') return {records:[{record:'book'}]};
          if ((provider === 'so.tilo.tasks' && key === 'list') || (provider === 'so.tilo.notes' && key === 'book'))
            return {records:[{record:key,document:'aabb'}]};
          return {records:[]};
        },
        async catalogue({provider,target}) {return {rows:target ? [{provider,address:target}] : []};},
        async once({provider,address},arg) {
          calls.push([provider,address.resource,address.action,arg]);
          if (address.action === 'edit-text') return {state:'failed',error:{code:'permission-denied'}};
          if (address.action === 'undo') return {state:'succeeded'};
          return {state:'accepted',invocation:'remote-'+address.resource.split('/').pop()};
        },
        async observe(id) {
          observed.push(id);
          const receipt = await replies[observed.length-1].promise;
          finished++;
          return receipt;
        }
      },
    };
    window.shell = mountWebShell({peer,route:{app:'so.tilo.notes'}});
    window.one = selector => {
      const nodes = document.querySelectorAll(selector);
      return nodes.length === 1 ? nodes[0] : null;
    };
    window.hit = el => {
      if (!el?.checkVisibility({visibilityProperty:true,opacityProperty:true})) return null;
      const r = el.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2;
      return r.width && r.height && r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight &&
        el.contains(document.elementFromPoint(x,y)) ? {x,y} : null;
    };
    window.titleField = () => one('.w-split-pane textarea');
    window.parentField = () => one('.w-split-primary textarea');
    window.undoButton = () => one('.w-split-primary [data-k=undo]');
    window.warning = () => one('.w-toast-host [role=status]:not([data-press-failure])');
    window.failure = () => one('.w-toast-host [data-press-failure]');
    window.guard = () => !dispatchEvent(new Event('beforeunload',{cancelable:true}));
    window.safe = () => !/INTERNAL_TEST|unknown_action|permission-denied|remote-ferry/.test(document.body.innerText);
  })()`);
  await until('!!parentField() && document.documentElement.dataset.entry === "open"');
  await tab.evaluate('shell.setLocale("de-DE")');
  assert.equal(await tab.evaluate('shell.openSplitPane({app:"so.tilo.tasks",record:"root-list/ferry"})'),true);
  await settled();
  const click = async expression => {
    const point = await tab.evaluate('hit('+expression+')');
    assert.ok(point,expression);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent',{type,button:'left',buttons:type === 'mousePressed' ? 1 : 0,clickCount:1,...point});
    }
  };
  assert.deepEqual(await tab.evaluate(`[window.primary = parentField(),window.original = titleField()]
    .map(el=>[el.dataset.record,el.value,!!hit(el)])`),[
    ['tl:so.tilo.notes:root-book/main','Hafen',true],['tl:so.tilo.tasks:root-list/ferry','Hafen',true]]);
  // Sample the actual hit target on arrival, even if the test process sees the warning later.
  await tab.evaluate(`window.undoOnArrival = new Promise(resolve => {
    const observer = new MutationObserver(() => {
      if (!warning()) return;
      observer.disconnect();
      resolve(!!hit(undoButton()));
    });
    observer.observe(one('.w-toast-host'),{childList:true});
  }); true`);
  await click('original');
  await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'End',code:'End',windowsVirtualKeyCode:35});
  await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key:'End',code:'End',windowsVirtualKeyCode:35});
  await tab.send('Input.insertText',{text:' planen'});
  await until('!!warning()');
  assert.equal(await tab.evaluate('undoOnArrival'),true);
  const draft = 'original === titleField() && original.value === "Hafen planen" && guard() && primary === parentField() && primary.value === "Hafen"';
  const shown = '!!hit(warning()) && !!hit(undoButton()) && !!hit(one(".w-split-primary p")) && safe()';
  assert.ok(await tab.evaluate(draft+' && '+shown+' && document.activeElement === original && !failure()'));
  const edit = ['so.tilo.tasks','tl:so.tilo.tasks:root-list/ferry','edit-text',{field:'oidkt4g5',value:'Hafen planen'}];
  const check = id => ['so.tilo.tasks','tl:so.tilo.tasks:root-list/'+id,'check',{done:true}];
  assert.deepEqual(await tab.evaluate('calls'),[edit]);
  await click('one(".w-split-pane [data-k=ferry]")');
  await until('observed.length === 1');
  assert.deepEqual(await tab.evaluate('calls'),[edit,check('ferry')]);
  assert.ok(await tab.evaluate(draft+' && '+shown+' && !failure()'));
  await click('original');
  await tab.evaluate(`original.setSelectionRange(1,4,'backward'); window.prior = warning();
    window.before = refreshes; replies[0].resolve({state:'failed',error:{code:'unknown_action',message:'INTERNAL_TEST'}})`);
  await until('!!failure() && refreshes > before');
  const translations = await tab.evaluate('[warning()?.querySelector("span")?.textContent, failure()?.querySelector("strong")?.textContent, failure()?.querySelector("span")?.textContent]');
  for (const [width,height] of [[1024,640],[1440,1000]]) {
    await size(width,height);
    await settled();
    assert.ok(await tab.evaluate(draft+' && '+shown+` && prior === warning() && !!hit(failure()) &&
      !!hit(original) && !!hit(primary) && original === document.activeElement &&
      original.selectionStart === 1 && original.selectionEnd === 4 && original.selectionDirection === 'backward' &&
      one('.w-split-primary p').textContent === 'Klartext ohne Formatierung' &&
      warning().getBoundingClientRect().bottom <= failure().getBoundingClientRect().top`));
  }
  await click('undoButton()');
  await until('calls.length === 3');
  const undo = ['tilo.invocations','archive-7','undo',{}];
  assert.deepEqual(await tab.evaluate('calls'),[edit,check('ferry'),undo]);
  assert.ok(await tab.evaluate(draft+' && '+shown));
  await click('failure().querySelector("button")');
  await click('one(".w-split-pane [data-k=train]")');
  await until('observed.length === 2');
  assert.deepEqual(await tab.evaluate('observed'),['remote-ferry','remote-train']);
  assert.equal(await tab.evaluate('shell.closeSplitPane()'),false);
  await until('one("dialog[open] button:last-child")?.textContent === "Änderungen verwerfen"');
  assert.ok(await tab.evaluate(draft+' && !failure() && finished === 1'));
  await click('one("dialog[open] button:last-child")');
  assert.ok(await tab.evaluate('!original.isConnected && !warning() && !guard()'));
  assert.equal(await tab.evaluate('shell.openSplitPane({app:"so.tilo.notes",record:"root-book/other"})'),true);
  await settled();
  await click('titleField()');
  await tab.evaluate(`window.replacement = titleField();
    peer.userPublicKey = 'visitor';
    replies[1].resolve({state:'failed',error:{code:'not-admitted',message:'INTERNAL_TEST'}})`);
  await until('finished === 2');
  await settled();
  const replaced = `primary === parentField() && replacement === titleField() &&
    replacement.dataset.record === 'tl:so.tilo.notes:root-book/other' && replacement.value === 'Hafen' &&
    replacement === document.activeElement && !!hit(replacement) && !document.querySelector('.w-toast-host [role=status]') && safe()`;
  assert.ok(await tab.evaluate(replaced));
  await tab.evaluate('shell.setLocale("en-US")');
  assert.equal(await tab.evaluate('window.linkedLocale'),'en-US');
  await settled();
  assert.ok(await tab.evaluate('!guard() && !document.querySelector(".w-toast-host [role=status]") && safe()'));
  assert.deepEqual(await tab.evaluate('calls'),[edit,check('ferry'),undo,check('train')]);
  await tab.evaluate('shell.dispose()');
  assert.deepEqual(translations,['Deine Änderungen konnten nicht gespeichert werden. Kopiere sie, bevor du die Seite verlässt.',
    'Aufgaben','Die Aktion war bei diesem Versuch nicht verfügbar.']);
});

test('a refused replacement keeps the editor and retires only its own notice on recovery', async t => {
  const {tab} = await splitNote(t, true, true);
  const otherNotice = 'document.querySelector(".w-split-primary .w-notice[role=status]")';
  await tab.evaluate(`window.original = side(); start(original);
    window.openNote = key => shell.openSplitPane({app:'so.tilo.notes',record:'root-book/'+key});
    window.activePane = document.querySelector('.w-split-pane');
    window.gate = window.delay = Promise.withResolvers();
    window.attempt = openNote('missing'); true`);
  await tab.waitFor('window.waiting === true', {timeout:5000});
  assert.deepEqual(await tab.evaluate(`(() => {
    const next = activePane.querySelector('.w-split-body[aria-busy=true]');
    const progress = getComputedStyle(activePane, '::after');
    const box = next.getBoundingClientRect();
    const pane = activePane.getBoundingClientRect();
    if (Math.abs(box.x-pane.x) > 1 || Math.abs(box.width-pane.width) > 1 ||
        Math.abs(box.height-pane.height) > 1 || progress.content === 'none' ||
        progress.pointerEvents !== 'none' || progress.visibility !== 'visible') {
      throw Error('Pending editor or loading indicator escaped the side pane');
    }
    next.querySelector('textarea')?.focus();
    return [next.inert, getComputedStyle(next).visibility, activePane.ariaLabel, document.activeElement === original];
  })()`), [true,'hidden','Map',true]);
  assert.equal(await tab.evaluate('gate.resolve(); attempt'), false);
  assert.equal(await tab.evaluate("getComputedStyle(activePane,'::after').content"), 'none');
  await checkRefusal(tab, refusedToast);
  assert.equal(await tab.evaluate(otherNotice + '.innerText'), 'Attachment pending');
  assert.equal(await tab.evaluate('activePane.innerText.includes("Wrong destination")'), false);
  assert.deepEqual(await tab.evaluate(`[activePane.ariaLabel,side() === original,document.activeElement === original,
    original.dataset.record,activePane.querySelectorAll('textarea').length,!!activePane.querySelector('[aria-busy]')]`),
    ['Map',true,true,'tl:so.tilo.notes:root-book/side',1,false]);
  assert.equal(await tab.evaluate("openNote('other')"), true);
  assert.equal(await tab.evaluate(`!!document.querySelector(${JSON.stringify(refusedToast)})`), false);
  assert.equal(await tab.evaluate(otherNotice + '.innerText'), 'Attachment pending');
  assert.deepEqual(await tab.evaluate('[side().dataset.record,original.isConnected,calls]'),
    ['tl:so.tilo.notes:root-book/other',false,[]]);
  await tab.evaluate('shell.closeSplitPane()');
  assert.equal(await tab.evaluate("openNote('missing')"), false);
  await checkRefusal(tab, '.w-split-pane:not([hidden]) > .w-split-body:not([aria-busy]) > .w-empty[role=status]');
  assert.equal(await tab.evaluate('side() === null'), true);
  assert.equal(await tab.evaluate("openNote('other')"), true);
  assert.equal(await tab.evaluate("activePane.querySelector('.w-empty[role=status]') === null"), true);
  await tab.evaluate('shell.dispose()');
});

test('a delayed document cannot displace a new draft or a more recent pane', async t => {
  const {tab, until} = await splitNote(t, true);
  const defer = async () => {
    await tab.evaluate(`window.waiting=false; window.gate=window.delay=Promise.withResolvers();
      window.result=shell.openSplitPane({app:"so.tilo.notes",record:"root-book/late"}); true`);
    await until('window.waiting === true');
  };
  await defer();
  assert.equal(await tab.evaluate('shell.openSplitPane({app:"so.tilo.notes",record:"root-book/side"})'), true);
  assert.equal(await tab.evaluate('gate.resolve(); result'), false);
  await defer();
  await tab.evaluate('start(side())');
  await tab.send('Input.insertText', {text:' board'});
  await tab.evaluate('side().blur()');
  await until('pending === 1');
  assert.equal(await tab.evaluate('gate.resolve(); result'), false);
  assert.deepEqual(await tab.evaluate('[side().dataset.record,side().value,calls]'),
    ['tl:so.tilo.notes:root-book/side','Map board',[]]);
  await tab.evaluate('offer.resolve()');
  await until('calls.length === 1');
  await tab.evaluate('shell.dispose()');
});

for (const action of ['shell.closeSplitPane()', 'shell.openSplitPane({app:"so.tilo.notes",record:"root-book/other"})',
    'shell.switchWorkspace("workshop", {fromHash:true})']) {
  test('unconfirmed split draft survives ' + action, async t => {
    const {tab, until} = await splitNote(t, true);
    await tab.evaluate('start(side())');
    await tab.send('Input.insertText', {text:' board'});
    await tab.evaluate('side().blur()');
    await until('pending === 1');
    await tab.evaluate(action);
    assert.equal(await tab.evaluate('side()?.value'), 'Map board');
    assert.equal(await tab.evaluate('document.activeElement.textContent'), 'Keep editing');
    await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Escape',windowsVirtualKeyCode:27});
    await until('!document.querySelector("dialog[open]")');
    await tab.evaluate('offer.resolve()');
    await until('calls.length === 1 && document.body.innerText.includes("Copy your changes")');
    assert.deepEqual(await tab.evaluate('[side().value,calls[0][0]]'), ['Map board','tl:so.tilo.notes:root-book/side']);
    await tab.evaluate('shell.dispose()');
  });
}

test('a split paragraph checks live scope and keeps a refusal with its own pane', async t => {
  const {tab, until} = await splitNote(t, true);
  const edit = async () => {
    await tab.evaluate('start(side())');
    await tab.send('Input.insertText', {text:' board'});
    await tab.evaluate('side().blur()');
  };
  const warning = `[...document.querySelectorAll('[role=status]')].some(el => el.innerText.includes('Copy your changes'))`;
  await edit();
  await until('pending === 1');
  await tab.evaluate('offer.resolve()');
  await until(warning);
  const target = 'tl:so.tilo.notes:root-book/side';
  assert.deepEqual(await tab.evaluate('calls'), [[target,'edit-block',
    {block:target+'#body.0',before:'Map',text:'Map board'}]]);
  assert.equal(await tab.evaluate('side().value'), 'Map board');
  const reopen = async () => {
    await tab.evaluate('shell.closeSplitPane(); discard()');
    assert.equal(await tab.evaluate(`shell.openSplitPane({app:'so.tilo.notes',record:'root-book/side'})`), true);
    assert.equal(await tab.evaluate(warning), false);
  };
  await tab.evaluate('window.scope = undefined');
  await reopen();
  await edit();
  await until(warning);
  assert.equal(await tab.evaluate('calls.length'), 1);
  await tab.evaluate('window.scope = {workspace:"garden"}');
  for (const change of ['peer.userPublicKey="former"', 'peer.workspace="old"',
      'window.scope={workspace:"other"}', 'peer.actions={...peer.actions}',
      'shell.openSplitPane({app:"so.tilo.notes",record:"root-book/replacement"})',
      'shell.closeSplitPane()', 'retire.abort()']) {
    await reopen();
    await tab.evaluate('window.offer = Promise.withResolvers(); window.original = peer.actions');
    await edit();
    await until('pending === 1');
    await tab.evaluate(change);
    if (change.startsWith('shell.')) await tab.evaluate('discard()');
    await tab.evaluate('offer.resolve()');
    await until('pending === 0');
    await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
    assert.equal(await tab.evaluate('calls.length'), 1, change);
    if (change.startsWith('window.scope')) await until(warning);
    else assert.equal(await tab.evaluate(warning), false, change);
    if (change === 'retire.abort()') assert.equal(await tab.evaluate('side() === null'), true);
    await tab.evaluate('peer.actions=original; peer.userPublicKey="editor"; peer.workspace="garden"; window.scope={workspace:"garden"}');
  }
  await tab.evaluate('shell.dispose()');
});

test('a split paragraph cannot follow a workspace switch while the offer is pending', async t => {
  const {tab, until} = await splitNote(t, true);
  await tab.evaluate('start(side())');
  await tab.send('Input.insertText', {text:' board'});
  await tab.evaluate('side().blur()');
  await until('pending === 1');
  assert.equal(await tab.evaluate('shell.switchWorkspace("workshop", {fromHash:true})'), false);
  await tab.evaluate('discard()');
  await until('shell.client.workspace === "workshop"');
  await tab.evaluate('offer.resolve()');
  await until('pending === 0');
  await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
  assert.deepEqual(await tab.evaluate('[calls, side() === null, document.body.innerText.includes("Copy your changes")]'),
    [[],true,false]);
  await tab.evaluate('shell.dispose()');
});

test('a split title keeps its restricted receiver through a focus change and stops on replacement', async t => {
  const {tab, until} = await splitNote(t, false);
  await tab.evaluate('start(side())');
  await tab.send('Input.insertText',{text:' south'});
  await tab.evaluate('start(main())');
  await tab.send('Input.insertText',{text:' north'});
  await tab.evaluate('main().blur()');
  await until("pending === 1 && calls.length === 1");
  await tab.evaluate('start(main())');
  await tab.evaluate('offer.resolve()');
  await until('calls.length === 2');
  await until('document.querySelector(".w-split-pane").getAttribute("aria-label") === "Map south"');
  assert.equal(await tab.evaluate('main() === document.activeElement'), true);
  const right = 'tl:so.tilo.notes:root-book/side', left = 'tl:so.tilo.notes:root-book/main';
  assert.deepEqual(await tab.evaluate('calls'), [
    [left,'edit-text',{field:'dpj7scfe',value:'Map north'}],
    [right,'edit-text',{field:'dpj7scfe',value:'Map south'}],
  ]);

  await tab.evaluate('window.offer = Promise.withResolvers(); start(side())');
  await tab.send('Input.insertText',{text:' east'});
  await tab.evaluate('side().blur()');
  await until('pending === 1');
  assert.equal(await tab.evaluate("shell.openSplitPane({app:'so.tilo.notes',record:'root-book/other'})"),true);
  assert.equal(await tab.evaluate('side().value'), 'Map south east');
  await tab.evaluate('discard()');
  await until('side()?.dataset.record.endsWith("/other") === true');
  await tab.evaluate('offer.resolve()');
  await until('pending === 0');
  await tab.evaluate('start(side())');
  await tab.send('Input.insertText',{text:' west'});
  await tab.evaluate('side().blur()');
  await until('calls.length === 3');
  assert.deepEqual(await tab.evaluate('calls.slice(2)'), [
    ['tl:so.tilo.notes:root-book/other','edit-text',{field:'dpj7scfe',value:'Map west'}],
  ]);
  await tab.evaluate('shell.dispose()');
});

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

// Exercise the mounting boundary separately from the packaged notebook.
// The fixture can withdraw an offer or replace a reading while a real
// native selection (or the input method) still belongs to the old field.
test('only a visible current document selection follows its pane on resize', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return web_set_reading(1,'record','one'); }
    export function web_set_reading(_, id, record) {
      const lines = Array(14).fill("Über den Steg zum Wald");
      const readonly = window.mode === 'readonly' ? ' readonly' : '';
      const preview = window.mode !== 'styled' ? '' :
        '<div class="w-block-prose" hidden>' + lines.map(s => '<div><strong>' + s + '</strong></div>').join('') + '</div>';
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-scroll" style="overflow:auto;height:calc(100dvh - 80px)">' +
        '<div class="w-prose-field"><textarea class="w-block-editor" data-autogrow data-k="text" data-a="edit" ' +
        'data-record="tl:so.tilo.notes:book/' + record + '" data-field="body" style="width:100%;height:364px;line-height:25px"' +
        readonly + '>' + lines.join('\\n') + '</textarea>' + preview + '</div></div><button>Ende</button>'});
    }
    export function web_act() { window.commands++; return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.start = async mode => {
      window.pane?.dispose();
      window.mode = mode;
      window.commands = 0;
      window.selected = true;
      window.retire = new AbortController();
      window.peer = {workspace:'woods',userPublicKey:'editor',actions:{retired:retire.signal},
        resourceScope:{workspace:'woods',origin:location.origin,hostDevice:'host'}};
      const client = {workspace:peer.workspace,peer,onChanges(){},async read(){return null;}};
      await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,client,
        appDir:'apps/tl/notes',appId:'so.tilo.notes',windowBar:{selected:() => window.selected},onReady}));
      window.view = pane.surface.querySelector('.w-scroll');
      window.editor = view.querySelector('textarea:not([hidden]),.w-block-prose:not([hidden])');
      window.focused = false;
      editor.addEventListener('focus', e => { window.focused = e.isTrusted; }, {once:true});
      window.composing = false;
      editor.addEventListener('compositionstart', e => { window.composing = e.isTrusted; });
      editor.addEventListener('compositionend', () => { window.composing = false; });
    };
    window.paint = () => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(true))));
  })()`);
  const height = async height => {
    await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height,deviceScaleFactor:1,mobile:false});
    await tab.evaluate('paint()');
  };
  const press = async (key, windowsVirtualKeyCode, modifiers = 0) => {
    for (const type of ['rawKeyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode,modifiers});
    }
  };
  for (const mode of ['edit','styled','readonly','composition','moved','retired','inactive','different','replaced']) {
    await height(676);
    await tab.evaluate(`start('${mode}')`);
    const xy = await tab.evaluate(`(() => {
      const end = editor.isContentEditable ? null : editor.createValueRange(editor.textLength,editor.textLength);
      const r = (end ?? editor).getBoundingClientRect();
      end?.disconnect();
      return {x:r.left+5,y:r.top+9,button:'left',clickCount:1};
    })()`);
    for (const type of ['mousePressed','mouseReleased']) await tab.send('Input.dispatchMouseEvent',{type,...xy});
    if (mode === 'styled') await press('End',35,2);
    await tab.evaluate('paint()');
    assert.ok(await tab.evaluate(`focused && document.activeElement === editor && view.scrollTop === 0 &&
      (editor.isContentEditable ? editor.lastElementChild.contains(getSelection().focusNode) :
        editor.selectionEnd === editor.textLength) && editor.getBoundingClientRect().bottom <= view.getBoundingClientRect().bottom`), mode);
    if (mode === 'composition') {
      await tab.send('Input.imeSetComposition',{text:'ä',selectionStart:1,selectionEnd:1});
      assert.ok(await tab.evaluate('composing'));
    }
    if (mode === 'moved') await press('Tab',9);
    if (mode === 'inactive') await tab.evaluate('window.selected = false');
    if (mode === 'retired') await tab.evaluate('retire.abort()');
    if (mode === 'different') await tab.evaluate('peer.resourceScope = {...peer.resourceScope,workspace:"other"}; true');
    if (mode === 'replaced') {
      assert.ok(await tab.evaluate('pane.setReading("record","two")'));
      assert.ok(await tab.evaluate('pane.surface.querySelector("textarea").dataset.record === "tl:so.tilo.notes:book/two"'));
    }
    await tab.evaluate('window.prior = document.activeElement; window.sent = commands; true');
    if (mode === 'moved') assert.ok(await tab.evaluate('prior.matches("button")'));
    await height(300);
    const result = await tab.evaluate(`[view.scrollTop > 0, document.activeElement === prior, sent === commands, composing,
      editor.isConnected, document.activeElement === editor]`);
    assert.deepEqual(result, [mode === 'edit' || mode === 'styled',true,true,mode === 'composition',
      mode !== 'replaced',mode !== 'moved' && mode !== 'replaced'], mode);
    if (mode === 'composition') await tab.send('Input.imeSetComposition',{text:'',selectionStart:0,selectionEnd:0});
  }
});

test('peer paragraphs follow a live note without moving the selection to other words', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_set_reading(_, id, words) {
      return JSON.stringify({ok:true, handle:1, body:'<textarea class="w-block-editor" data-k="words"'
        + ' data-field="body" data-record="tl:so.tilo.notes:root-book/one">' + words + '</textarea>'});
    }
    export function web_open_app() { return web_set_reading(1, 'body', 'Oak\\nGreen lake'); }
    export function web_close_app() {}
  `);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const ready = Promise.withResolvers();
    const pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady:ready.resolve,
    });
    await ready.promise;
    const field = pane.surface.querySelector('textarea');
    field.focus();
    field.setSelectionRange(10, 14, 'backward');
    pane.setReading('body', 'Oak tree 🌳\\nGreen lake');
    const other = [field.value, field.value.slice(field.selectionStart, field.selectionEnd),
      field.selectionDirection, field === document.activeElement];
    pane.setReading('body', 'Oak tree 🌳\\nBlue stream');
    const held = field.value;
    field.blur();
    const left = field.value;
    pane.dispose();
    return {other, held, left};
  })()`);
  assert.deepEqual(result, {
    other: ['Oak tree 🌳\nGreen lake', 'lake', 'backward', true],
    held: 'Oak tree 🌳\nGreen lake', left: 'Oak tree 🌳\nBlue stream',
  });
});

test('styled paragraphs follow peer edits and send the text surrounding a real keystroke', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_set_reading(_, id, heading) {
      return JSON.stringify({ok:true, handle:1, body:'<div class="w-prose-field">'
        + '<textarea class="w-block-editor" data-a="edit" data-k="words" data-field="body"'
        + ' data-record="tl:so.tilo.notes:root-book/one">' + heading + '\\nGreen lake</textarea>'
        + '<div class="w-block-prose" hidden><div role="heading">' + heading + '</div>'
        + '<div><strong>Green</strong> lake</div></div></div>'});
    }
    export function web_open_app() { return web_set_reading(1, 'body', 'Oak'); }
    export function web_act(_, raw) {
      window.sent = JSON.parse(raw);
      return web_set_reading(1, 'body', 'Old answer');
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const client = {workspace:'garden', peer:{userPublicKey:'editor'}, onChanges(){return ()=>{};}};
    await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
    window.prose = pane.surface.querySelector('.w-block-prose');
    prose.focus();
    document.getSelection().collapse(prose.querySelector('strong').firstChild, 5);
    pane.setReading('body', 'Oak tree');
  })()`);
  await tab.send('Input.insertText', {text:'🌿'});
  assert.deepEqual(await tab.evaluate(`[sent.note.before, sent.text, prose.innerText,
    prose === document.activeElement, prose.querySelector('strong').textContent]`),
    ['Oak tree\nGreen lake', 'Oak tree\nGreen🌿 lake', 'Oak tree\nGreen🌿 lake', true, 'Green🌿']);
  await tab.evaluate('document.getSelection().collapse(prose.lastChild, prose.lastChild.childNodes.length)');
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
  assert.equal(await tab.evaluate('sent.text'), 'Oak tree\nGreen🌿 lake\n');
  await tab.evaluate('document.getSelection().selectAllChildren(prose.firstChild)');
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Backspace',code:'Backspace',windowsVirtualKeyCode:8});
  assert.equal(await tab.evaluate('sent.text'), '\nGreen🌿 lake\n');
});

for (const fallback of [false, true]) {
  test('a first question keeps its action and caret through keyboard and pane resizes' +
      (fallback ? ' without field-sizing' : ''), async t => {
    const {tab, css} = await assistantReadingFixture(t);
    await tab.send('Emulation.setDeviceMetricsOverride', {width:800, height:740, deviceScaleFactor:1, mobile:false});
    await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion', value:fallback ? 'reduce' : 'no-preference'},
    ]});
    const result = await tab.evaluate(`(async () => {
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      if (${fallback}) {
        const supports = CSS.supports.bind(CSS);
        CSS.supports = (...args) => args[0] !== 'field-sizing' && supports(...args);
        style.textContent += 'textarea {field-sizing:fixed!important}';
      }
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      await new Promise(onReady => window.app = mountTilolangApp({container:document.body,
        appDir:'apps/tl/assistant', appId:'so.tilo.assistant', onReady}));
      const tools = ${fallback}
        ? '<button class="w-btn plain">Models &amp; keys</button><div class="w-spacer"></div><button class="w-btn primary">Start chat</button>'
        : '<button class="w-btn plain">Choose a model</button>';
      const greeting = ${fallback}
        ? '<div class="w-empty inline introduction"><div class="w-empty-icon"></div><div class="w-empty-title">What would you like to do?</div></div>'
        : '<div class="w-row"><h2 class="w-text role-title">What would you like to do?</h2></div>';
      app.setReading('draft', '<div class="w-nav-content"><div class="w-scroll fill" style="width:560px;height:520px;overflow:auto;flex:none">' +
        '<div class="w-col" style="padding:10px"><div class="w-col" style="gap:14px">' +
        greeting +
        '<section class="w-card"><div class="w-card-body"><textarea rows="1" class="w-input w-rich-input" data-submit data-autogrow></textarea>' +
        '<div class="w-row" style="flex-wrap:wrap;padding:10px;gap:10px">' + tools + '</div></div></section></div></div></div></div>');
      const pane = app.surface.querySelector('.w-scroll'), field = pane.querySelector('textarea');
      const button = pane.querySelector('button:last-child');
      const settle = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const visible = () => {
        const bounds = pane.getBoundingClientRect(), b = button.getBoundingClientRect();
        return field.getBoundingClientRect().top >= bounds.top && b.bottom <= bounds.bottom &&
          document.elementFromPoint(b.left + b.width/2, b.top + b.height/2) === button;
      };
      field.focus();
      const question = 'Compare the recent changes in my notes and the release plan. '.repeat(6);
      field.value = question;
      field.setSelectionRange(question.length, question.length);
      field.dispatchEvent(new Event('input', {bubbles:true}));
      field.scrollTop = field.scrollHeight;
      await settle();
      pane.style.height = ${fallback} ? '220px' : '139px';
      pane.style.width = '310px';
      await settle();
      const compact = visible() && field.scrollTop > 0 &&
        field.scrollHeight - field.clientHeight - field.scrollTop <= 1;
      field.scrollTop = 0;
      await settle();
      pane.style.width = '280px';
      await settle();
      const reading = field.scrollTop === 0;
      field.setSelectionRange(15, 23);
      pane.style.height = '520px';
      pane.style.width = '560px';
      await settle();
      return {compact, reading, restored:visible(), focused:document.activeElement === field,
        preserved:field.value === question && field.selectionStart === 15 && field.selectionEnd === 23};
    })()`);
    assert.deepEqual(result, {compact:true, reading:true, restored:true, focused:true, preserved:true});
  });

  test('an inline comment keeps Send in view when wrapping' + (fallback ? ' without field-sizing' : ''), async t => {
    const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
    const html = '<div class="w-scroll" style="height:230px;width:400px;overflow:auto;flex:none">' +
      '<div style="min-height:320px">Earlier comments</div><div class="w-row" style="align-items:center">' +
      '<textarea class="w-input w-rich-input" rows="1" data-submit data-autogrow data-fill></textarea>' +
      '<button class="w-btn plain icon-only" data-icon="send">Send</button></div><div style="min-height:50px"></div></div>';
    const tab = await fixture(t, `
      export default function init() {}
      export function web_open_app() {
        return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
      }
      export function web_close_app() {}
    `);
    await tab.send('Emulation.setDeviceMetricsOverride', {width:480,height:740,deviceScaleFactor:1,mobile:false});
    if (fallback) await tab.evaluate(`(() => {
      const supports = CSS.supports.bind(CSS);
      CSS.supports = (...args) => args[0] !== 'field-sizing' && supports(...args);
      document.head.appendChild(document.createElement('style')).textContent = 'textarea {field-sizing:fixed!important}';
    })()`);
    await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
    const result = await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      await new Promise(onReady => window.app = mountTilolangApp({container:document.body,
        appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
      const pane = app.surface.querySelector('.w-scroll'), draft = pane.querySelector('textarea');
      const send = pane.querySelector('button');
      const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const visible = () => {
        const r = send.getBoundingClientRect();
        return r.height >= 44 && r.bottom <= pane.getBoundingClientRect().bottom &&
          document.elementFromPoint(r.left + r.width / 2, r.bottom - 3) === send;
      };
      draft.scrollIntoView({block:'end'});
      draft.focus({preventScroll:true});
      await frame();
      const idle = draft.clientHeight;
      const compact = idle < 50 && visible();
      draft.value = 'Could we place the order before the summer holidays? We need six chairs.';
      draft.dispatchEvent(new Event('input', {bubbles:true}));
      await frame();
      const wide = draft.clientHeight;
      const grew = wide > idle && visible();
      pane.style.width = '255px';
      await frame();
      const wrapped = draft.clientHeight > wide && visible() && document.activeElement === draft;
      draft.value = '';
      draft.dispatchEvent(new Event('input', {bubbles:true}));
      await frame();
      return {compact, grew, wrapped, shrank:draft.clientHeight === idle};
    })()`);
    assert.deepEqual(result, {compact:true, grew:true, wrapped:true, shrank:true});
  });
}

test('standalone touch document pages tools without clipping the document or covering actions', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const buttons = Array.from({length:14}, (_,i) =>
    (i && i % 4 === 0 ? '<span class="w-toolbar-sep"></span>' : '') +
    '<button class="w-btn icon-only">' + i + '</button>').join('');
  const html = '<div style="width:320px"><header class="w-nav-head"><div class="w-nav-head-lead">' +
    '<button class="w-btn w-sidebar-toggle">☰</button></div><div class="w-toolbar">' + buttons +
    '</div><div class="w-nav-actions"><button class="w-btn icon-only">+</button></div></header>' +
    '<textarea rows="1" class="w-block-editor" data-autogrow>' + 'Line\n'.repeat(30) + '</textarea></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const layout = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
    const root = pane.surface;
    const tools = root.querySelector('.w-toolbar');
    const note = root.querySelector('textarea');
    const [prev, next] = root.querySelectorAll('.w-tool-page');
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const rect = el => el.getBoundingClientRect();
    const start = prev.disabled && !next.disabled;
    const tick = () => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    const seen = new Set();
    function inspect() {
      const bounds = rect(tools);
      for (const button of tools.querySelectorAll('button')) {
        const r = rect(button);
        const visible = Math.min(bounds.right, r.right) - Math.max(bounds.left, r.left);
        if (visible <= 1) continue;
        if (visible < r.width - 1 || r.width < 44) throw Error('Clipped tool ' + button.textContent);
        seen.add(button.textContent);
      }
    }
    for (const dir of ['rtl','ltr']) {
      tools.parentElement.dir = dir;
      tools.scrollLeft = 0;
      await tick();
      inspect();
      for (let i = 0; i < 8; i++) {
        tools.dispatchEvent(new WheelEvent('wheel', {bubbles:true, cancelable:true, deltaY:7}));
      }
      await tick();
      if (Math.abs(tools.scrollLeft) < 1) throw Error('Fine wheel input was lost');
      inspect();
      for (let i = 0; i < 15 && !next.disabled; i++) {
        next.click();
        await tick();
        inspect();
      }
      if (!next.disabled || seen.size !== 14) throw Error('Skipped tools in ' + dir + ': ' + [...seen]);
      seen.clear();
    }
    const header = tools.parentElement.parentElement;
    header.style.width = '268px';
    await tick();
    if (prev.offsetWidth || next.offsetWidth) throw Error('Too narrow for paging');
    tools.scrollLeft = 0;
    await tick();
    const marker = () => getComputedStyle(tools).backgroundPositionX;
    const leading = marker();
    tools.scrollLeft = tools.scrollWidth;
    await tick();
    inspect();
    if (CSS.supports('animation-timeline: scroll(self inline)')) {
      if (marker() === leading) throw Error('Static scroll marker');
      if (tools.offsetHeight !== tools.clientHeight || rect(tools).height > 56) {
        throw Error('A second scroll indicator crowds the window controls');
      }
    }
    header.style.width = '760px';
    await tick();
    if (prev.offsetWidth || next.offsetWidth || tools.scrollWidth > tools.clientWidth) throw Error('Unneeded paging');
    header.style.width = '320px';
    await tick();
    tools.scrollLeft = tools.scrollWidth;
    await tick();
    inspect();
    return [start, next.offsetWidth, next.disabled, !prev.disabled,
      rect(tools.lastElementChild).right <= rect(next).left + 1,
      rect(next).right <= rect(root.querySelector('.w-nav-actions')).left + 1,
      note.clientHeight > 180 && note.scrollHeight <= note.clientHeight + 1];
  })()`);
  assert.deepEqual(layout, [true, 44, true, true, true, true, true]);
});

test('a paragraph offer that arrives after a workspace switch cannot write the note', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const resource = 'tl:so.tilo.notes:root-book/one';
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:'<textarea class="w-block-editor" data-a="edit"'
        + ' data-k="words" data-field="body" data-record="' + resource + '"></textarea>'});
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      return JSON.stringify({ok:true, pressed:cmd.note ? [{
        resource, action:'edit-block', argument:{block:'body.0', text:cmd.text},
      }] : []});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.sent = [];
    const lookup = Promise.withResolvers();
    const refusal = Promise.withResolvers();
    window.checked = lookup.promise;
    window.refused = refusal.promise;
    const client = {
      workspace:'garden', peer:{workspace:'garden', userPublicKey:'editor', resourceScope:{workspace:'garden'}},
      onChanges() { return () => {}; },
      resolveTarget(provider, action, {resource}) {
        return new Promise(resolve => {
          window.switchWorkspace = () => {
            client.workspace = 'workshop';
            resolve({provider, address:{resource, action}});
          };
          lookup.resolve(true);
        });
      },
      async invoke(target) { window.sent.push(target); },
    };
    window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/notes', appId:'so.tilo.notes', client,
      onToast:refusal.resolve,
    });
  })()`);
  await tab.waitFor('!!document.querySelector("textarea")');
  await tab.evaluate('document.querySelector("textarea").focus()');
  await tab.send('Input.insertText', {text: 'Oak'});
  await tab.waitFor('window.checked', {timeout: 5000});
  await tab.evaluate('window.switchWorkspace()');
  await tab.waitFor('window.refused', {timeout: 5000});
  assert.deepEqual(await tab.evaluate('window.sent'), []);
  await tab.evaluate('window.pane.dispose()');
});

test('removing progress above the composer preserves a live caret without pulling it back', async t => {
  const tab = await fixture(t);
  const rows = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const other = document.body.appendChild(document.createElement('input'));
    return [true, false].map(atomic => {
      const surface = document.body.appendChild(document.createElement('div'));
      if (!atomic) surface.moveBefore = undefined;
      const render = keys => {
        const next = document.createElement('div');
        for (const key of keys) {
          const row = next.appendChild(document.createElement('div'));
          row.dataset.k = key;
          if (key === 'composer') row.innerHTML = '<textarea data-k="ask">Prior</textarea>';
        }
        morphChildren(surface, next, document.activeElement, true);
      };
      render(['progress', 'status', 'composer', 'tools']);
      const field = surface.querySelector('textarea');
      let blurred = 0;
      field.onblur = () => { blurred++; };
      field.focus();
      field.value = 'Next draft';
      field.setSelectionRange(3, 5);
      render(['composer', 'status', 'tools']);
      const result = [document.activeElement === field, field.value, field.selectionStart, field.selectionEnd,
        blurred, [...surface.children].map(row => row.dataset.k)];
      other.focus();
      render(['tools', 'composer']);
      result.push(document.activeElement === other);
      return result;
    });
  })()`);
  for (const row of rows) {
    assert.deepEqual(row, [true, 'Next draft', 3, 5, 0, ['composer', 'status', 'tools'], true]);
  }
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

test('workspace and app notices leave a conversation draft reachable', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app(_, path) {
      const body = path === 'apps/tl/shell' ? '<nav></nav>'
        : '<div class="w-root"><main class="w-nav-main"><div class="w-docked">' +
          '<div class="w-docked-content">Conversation</div><div class="w-docked-foot">' +
          '<textarea class="w-rich-input" style="height:116px;width:100%">Unsent</textarea></div></div></main>' +
          '<div class="w-notices"><div class="w-notice"><span class="w-notice-msg">' +
          'attachment-'.repeat(8) + ' failed</span><button class="w-notice-dismiss">×</button></div></div></div>';
      return JSON.stringify({ok:true, handle:++next, body});
    }
    export function web_set_reading() { return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:390,height:700,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const {mountWebShell} = await import('/shell/host.mjs');
    window.shell = mountWebShell({peer:{workspace:'test'}});
  })()`);
  await tab.waitFor('document.documentElement.dataset.entry === "open"');
  await tab.evaluate(`(async () => {
    const field = document.querySelector('.w-split-primary textarea');
    field.focus();
    await shell.showRecoveryWords();
  })()`);
  for (const width of [390, 1050]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width,height:700,deviceScaleFactor:1,mobile:false});
    await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
    const positions = await tab.evaluate(`(() => {
      const rect = query => document.querySelector(query).getBoundingClientRect().toJSON();
      const app = rect('.w-notice'), host = rect('.w-toast-host > div'), draft = rect('.w-split-primary textarea');
      const close = rect('.w-notice-dismiss');
      return {app,host,draft,close,focused:document.activeElement.value==='Unsent'};
    })()`);
    const {app,host,draft,close,focused} = positions;
    assert.ok(focused && app.width > 0 && app.top >= 0 && app.right <= width && close.right <= width &&
      host.height > 0 && app.bottom < host.top && host.bottom < draft.top, JSON.stringify(positions));
  }
  const stack = await tab.evaluate(`(async () => {
    const group = document.querySelector('.w-notices');
    for (let i = 0; i < 6; i++) group.append(group.firstElementChild.cloneNode(true));
    await new Promise(requestAnimationFrame);
    group.scrollTop = group.scrollHeight;
    const last = group.lastElementChild.getBoundingClientRect();
    const host = document.querySelector('.w-toast-host').getBoundingClientRect();
    const draft = document.querySelector('.w-split-primary textarea').getBoundingClientRect();
    return group.scrollTop > 0 && last.bottom < host.top && host.bottom < draft.top &&
      document.activeElement.value === 'Unsent';
  })()`);
  assert.ok(stack);
  await tab.evaluate('shell.dispose()');
});

test('the launcher takes the first key, keeps app drafts private and returns the caret on Escape', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app(_, path) {
      const body = path === 'apps/tl/shell' ? '<nav></nav>'
        : '<textarea data-k="chat" data-submit="1">Harbor</textarea>';
      return JSON.stringify({ok:true, handle:++next, body});
    }
    export function web_set_reading(_, name, json) {
      if (name !== 'desktop:overlays') return '{"ok":true}';
      const body = JSON.parse(json).here === 'launcher'
        ? '<div class="w-autocomplete"><input data-input-event="change" role="combobox" data-k="search" autofocus></div>'
        : '<nav></nav>';
      return JSON.stringify({ok:true, body});
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      window.events.push([cmd.key, cmd.event, cmd.value]);
      if (cmd.event === 'change') {
        // The rail resized before the search answered with the new query.
        const body = '<div class="w-autocomplete"><input data-input-event="change" role="combobox" data-k="search" autofocus value=""></div>';
        return JSON.stringify({ok:true, body});
      }
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.events = [];
    window.shell = mountWebShell({peer:{workspace:'test'}});
  })()`);
  await tab.waitFor('document.documentElement.dataset.entry === "open"');
  await tab.evaluate(`{
    const draft = document.querySelector('.w-split-primary textarea');
    draft.focus();
    draft.setSelectionRange(2, 4);
  }`);
  const press = (key, modifiers = 0) => tab.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key, modifiers});
  await press('k', 2);
  // A redraw between edits must leave the caret after the first letter.
  await tab.send('Input.insertText', {text: 'T'});
  assert.deepEqual(await tab.evaluate('[document.activeElement.selectionStart, document.activeElement.selectionEnd]'), [1, 1]);
  await tab.send('Input.insertText', {text: 'asks'});
  assert.equal(await tab.evaluate('document.activeElement.value'), 'Tasks');
  await tab.evaluate("document.querySelector('.w-split-primary textarea').focus()");
  await press('Enter');
  await press('Escape');
  assert.deepEqual(await tab.evaluate(`(() => {
    const draft = document.activeElement;
    const result = [draft.value, draft.selectionStart, draft.selectionEnd, window.events];
    window.shell.dispose();
    return result;
  })()`), ['Harbor', 2, 4, [['search', 'change', 'T'], ['search', 'change', 'Tasks'], ['search', 'accept', 'Tasks']]]);
});

test('launcher navigation returns to its rail button and exposes only live search results', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    const rail = '<button data-k="grid" data-ev="press" aria-label="Apps"></button>'
      + '<button data-k="find" data-ev="press" aria-label="Search" data-icon="search"></button>';
    function search(empty = false) {
      return '<div class="w-autocomplete"><input data-input-event="change" role="combobox" data-k="query" autofocus>'
        + (empty ? '<div class="w-ac-status">No matches</div>' :
          '<div class="w-ac-list" role="listbox"><div class="w-ac-heading">Apps</div>'
          + '<button class="w-ac-item selected" role="option" data-k="query" data-ev="accept" data-val="notes">Notes</button>'
          + '<button class="w-ac-item" role="option" data-k="query" data-ev="accept" data-val="tasks">Tasks</button></div>')
        + '</div>';
    }
    export function web_open_app(_, path) {
      return JSON.stringify({ok:true, handle:++next, body:path === 'apps/tl/shell' ? rail : '<textarea autofocus data-k="draft"></textarea>'});
    }
    export function web_set_reading(_, name, json) {
      if (name !== 'desktop:overlays') return '{"ok":true}';
      const {here} = JSON.parse(json);
      return JSON.stringify({ok:true, body:here === 'launcher' ? search() : here === 'apps'
        ? '<button data-ev="press" data-k="find">Search</button><div class="w-panel-body"><button class="w-list-row interactive">Notes</button></div>'
        : rail});
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (window.recordLauncher && cmd.kind === "fire") window.recordLauncher.push([cmd.event, cmd.value]);
      if (cmd.event === "change") return JSON.stringify({ok:true, body:search(!!cmd.value)});
      const call = cmd.event === 'accept'
        ? {app:'so.tilo.session', action:'open-app', argument:{app:'so.tilo.' + cmd.value}}
        : {app:'so.tilo.device', action:'show-surface', argument:{surface:cmd.key === 'grid' ? 'apps' : 'launcher'}};
      return JSON.stringify({ok:true, pressed:[call]});
    }
    export function web_close_app() {}
  `, {'apps/tl/tasks/app.tl':'app so.tilo.tasks "Tasks" ()'});
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.shell = mountWebShell({peer:{workspace:'test'}});
    window.rail = document.querySelector('.tilo-web-rail');
    window.hit = key => rail.querySelector('[data-k="' + key + '"]').click();
    window.combo = () => rail.querySelector('[role=combobox]');
  })()`);
  await tab.waitFor('document.documentElement.dataset.entry === "open"', {timeout:3000});
  const press = key => tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key});
  // Activation need not focus a button, as with a pointer on WebKit.
  const point = await tab.evaluate(`(() => {
    document.querySelector('.w-split-primary textarea').focus();
    const button = rail.querySelector('[data-k=find]');
    button.addEventListener('mousedown', event => event.preventDefault(), {once:true});
    const {x, y, width, height} = button.getBoundingClientRect();
    return {x:x + width / 2, y:y + height / 2};
  })()`);
  for (const type of ['mousePressed', 'mouseReleased']) {
    await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1});
  }
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  await press('Escape');
  assert.equal(await tab.evaluate('document.activeElement.dataset.k'), 'find');
  await tab.evaluate('document.activeElement.blur()');
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'k', modifiers:2});
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  await press('Escape');
  assert.equal(await tab.evaluate('document.activeElement.dataset.k'), 'find');
  await tab.evaluate('rail.querySelector("[data-k=grid]").focus()');
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', code:'Enter', windowsVirtualKeyCode:13, text:'\r'});
  await tab.waitFor('document.activeElement.matches(".w-list-row")', {timeout:3000});
  await tab.evaluate('hit("find")');
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  assert.deepEqual(await tab.evaluate(`(() => {
    const input = combo();
    const list = document.getElementById(input.getAttribute('aria-controls'));
    const option = document.getElementById(input.getAttribute('aria-activedescendant'));
    return [input.getAttribute('aria-expanded'), list === rail.querySelector('[role=listbox]'),
      option?.textContent, option?.getAttribute('aria-selected')];
  })()`), ['true', true, 'Notes', 'true']);
  await tab.evaluate(`for (const ime of [{isComposing:true}, {keyCode:229}]) {
    combo().dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true, ...ime}));
  }`);
  assert.equal(await tab.evaluate('document.activeElement === combo()'), true);
  await tab.evaluate("window.recordLauncher = []");
  const modifiedEnter = async () => {
    for (const [key, code, modifiers] of [
      ["Alt", "AltLeft", 1], ["Control", "ControlLeft", 2],
      ["Meta", "MetaLeft", 4], ["Shift", "ShiftLeft", 8],
    ]) {
      await tab.send("Input.dispatchKeyEvent", {type:"rawKeyDown", key, code, modifiers});
      await tab.send("Input.dispatchKeyEvent", {type:"rawKeyDown", key:"Enter", code:"Enter", modifiers});
      await tab.send("Input.dispatchKeyEvent", {type:"keyUp", key:"Enter", code:"Enter", modifiers});
      await tab.send("Input.dispatchKeyEvent", {type:"keyUp", key, code, modifiers:0});
      assert.deepEqual(await tab.evaluate("window.recordLauncher"), []);
    }
  };
  await tab.evaluate(`for (const ime of [{isComposing:true}, {keyCode:229}]) {
    combo().dispatchEvent(new KeyboardEvent("keydown", {key:"Enter", bubbles:true, ...ime}));
  }`);
  assert.deepEqual(await tab.evaluate("window.recordLauncher"), []);
  await modifiedEnter();
  assert.equal(await tab.evaluate("combo()?.checkVisibility() && document.activeElement === combo()"), true);
  await press('ArrowDown');
  assert.equal(await tab.evaluate('document.activeElement.getAttribute("role")'), 'option');
  await modifiedEnter();
  assert.equal(await tab.evaluate("document.activeElement.matches('.w-ac-item:focus')"), true);
  await press('Escape');
  assert.equal(await tab.evaluate('document.activeElement.dataset.k'), 'grid');
  await tab.evaluate('hit("find")');
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  await tab.send('Input.insertText', {text:'xyz'});
  await tab.waitFor('rail.querySelector(".w-ac-status")', {timeout:3000});
  assert.deepEqual(await tab.evaluate(`[combo().value, combo().getAttribute('aria-expanded'),
    combo().hasAttribute('aria-controls'), combo().hasAttribute('aria-activedescendant')]`),
    ['xyz', 'false', false, false]);
  await tab.evaluate("window.recordLauncher = []");
  await modifiedEnter();
  assert.equal(await tab.evaluate("document.activeElement === combo()"), true);
  await tab.evaluate('rail.click()');
  assert.equal(await tab.evaluate('document.activeElement.dataset.k'), 'find');
  await tab.evaluate('hit("find")');
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  await tab.evaluate('window.other = document.body.appendChild(document.createElement("button")); other.focus()');
  await press('Escape');
  assert.equal(await tab.evaluate('!combo() && document.activeElement === other'), true);
  await tab.evaluate('hit("find")');
  await tab.waitFor('combo() && document.activeElement === combo()', {timeout:3000});
  await tab.evaluate("window.recordLauncher = []");
  await press('Enter');
  await tab.waitFor('!combo() && document.title.startsWith("Notes")', {timeout:3000});
  assert.equal(await tab.evaluate('document.activeElement.matches(".w-split-primary textarea")'), true);
  assert.deepEqual(await tab.evaluate("window.recordLauncher"), [["accept", "notes"]]);
  await tab.evaluate('shell.dispose()');
});

test('two autocompletes keep their own live options and leave focus with the reader', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return '{"ok":true,"handle":1,"body":"<main></main>"}'; }
    export function web_set_reading(_, name, json) {
      return JSON.stringify({ok:true, body:JSON.parse(json)});
    }
    export function web_act(_, raw) {
      window.events.push(JSON.parse(raw));
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.events = [];
    const other = document.body.appendChild(document.createElement('button'));
    other.id = 'tilo-ac-1';
    other.focus();
    await new Promise(onReady => window.app = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell', appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
    const control = (key, mode, supplied) => {
      const row = value => '<button class="w-ac-item' + (value === 'a' ? ' selected' : '') +
        '" role="option" data-val="' + value + '" data-k="' + key + '" data-ev="accept"' +
        (supplied ? ' id="choice-' + value + '"' : '') + '>' + value + '</button>';
      return '<div class="w-autocomplete"><input role="combobox" data-input-event="change" data-k="' + key + '">' +
        (mode === 'absent' ? '' : '<div role="listbox" class="w-ac-list" ' + mode +
          (supplied ? ' id="languages"' : '') + '>' + row('a') + row('b') + '</div>') + '</div>';
    };
    window.render = mode => app.setReading('choices', JSON.stringify(
      control('one', mode, false) + control('two', '', true)));
    window.inputs = () => [...app.surface.querySelectorAll('input')];
    window.read = () => inputs().map(i => {
      const list = document.getElementById(i.getAttribute('aria-controls'));
      const row = document.getElementById(i.getAttribute('aria-activedescendant'));
      return [i.getAttribute('aria-expanded'), i.parentNode.contains(list), list?.contains(row) ?? false,
        list?.id ?? null, row?.id ?? null, row?.getAttribute('aria-selected') ?? null];
    });
    render('');
    inputs()[0].focus();
    other.focus();
  })()`);
  const [first, second] = await tab.evaluate('read()');
  assert.deepEqual(first.slice(0, 3), ['true', true, true]);
  assert.deepEqual(second, ['true', true, true, 'languages', 'choice-a', 'true']);
  assert.ok(await tab.evaluate(`[...document.querySelectorAll('[id]')].every(e =>
    document.querySelectorAll('#' + CSS.escape(e.id)).length === 1)`));
  for (const mode of ['hidden', 'aria-hidden=true', 'style="display:none"', 'absent']) {
    assert.deepEqual(await tab.evaluate(`render(${JSON.stringify(mode)}); read()`),
      [['false', false, false, null, null, null], second]);
    assert.deepEqual(await tab.evaluate(`[document.activeElement.id, events.length,
      inputs()[0].hasAttribute('aria-controls'), inputs()[0].hasAttribute('aria-activedescendant')]`),
      ['tilo-ac-1', 0, false, false]);
  }
  await tab.evaluate("render('hidden'); inputs()[0].focus()");
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'ArrowDown'});
  assert.ok(await tab.evaluate('document.activeElement === inputs()[0] && !events.length'));
  await tab.evaluate("render(''); app.setVisible(false)");
  assert.deepEqual(await tab.evaluate("read().map(row => row.slice(0, 3))"), Array(2).fill(['false', false, false]));
  assert.deepEqual(await tab.evaluate("app.setVisible(true); read()[1]"), second);
  await tab.evaluate('app.dispose()');
});

test('the board primary focuses its draft without firing an empty creation', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      window.presses = [];
      const body = '<button data-ev="press" data-k="add" data-entry-key="root:draft">Neue Aufgabe</button>'
        + '<input type="text" data-k="draft" data-a="edit" data-submit="1" data-entry-key="detail:draft">'
        + '<div data-entry-key="root:draft"><input type="text" data-a="edit" data-submit="1" data-k="draft" value="Call Jo"></div>'
        + '<button data-ev="press" data-k="other">Other</button>'
        + '<button data-ev="press" data-k="typed" data-entry-key="root:draft" data-val="001">Typed</button>';
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.event === 'press') window.presses.push([cmd.key, cmd.value ?? null]);
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  assert.deepEqual(await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const ready = Promise.withResolvers();
    const pane = mountTilolangApp({container:document.body, appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks', onReady:ready.resolve});
    await ready.promise;
    const [add, other, typed] = pane.surface.querySelectorAll('button[data-ev="press"]');
    const draft = pane.surface.querySelector('div[data-entry-key] input');
    let focused = 0;
    draft.addEventListener('focus', () => focused++);
    add.click();
    add.click();
    const active = draft.matches(':focus');
    draft.blur();
    for (const prop of ['readOnly', 'disabled', 'hidden', 'inert']) {
      draft[prop] = true;
      add.click();
      draft[prop] = false;
    }
    add.disabled = true;
    add.click();
    add.disabled = false;
    const duplicate = draft.parentElement.cloneNode(true);
    pane.surface.append(duplicate);
    add.click();
    duplicate.remove();
    const ask = document.createElement('div');
    ask.className = 'w-modal-backdrop';
    pane.surface.append(ask);
    add.click();
    ask.remove();
    draft.dataset.record = 'different';
    add.click();
    delete draft.dataset.record;
    draft.dataset.k = 'replacement';
    add.click();
    draft.parentElement.remove();
    add.click();
    other.click();
    typed.click();
    return [active, focused, draft.value, window.presses];
  })()`), [true, 1, 'Call Jo', [['other', null], ['typed', '001']]]);
});

test('submitting through a list entry again keeps its receiver and recovers a refused title', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const root = 'tl:so.tilo.tasks:root-tasks';
    function draw(text, pressed = []) {
      const body = '<input class="entry" type="text" data-record="' + root
        + '" data-a="edit" data-k="entry" data-submit="1" data-entry-cancel value="' + text + '">';
      return JSON.stringify({ok:true, handle:1, body, pressed});
    }
    export function web_open_app() { return draw(''); }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') return draw(cmd.text);
      if (cmd.event === 'cancel') return draw('');
      if (cmd.event !== 'submit') return '{"ok":true}';
      return draw('', [{resource:root, action:'new_task', argument:{title:cmd.value}, opens:true}]);
    }
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.sent = [];
    window.pane = mountTilolangApp({
      container: document.body, appDir:'apps/tl/tasks', appId:'so.tilo.tasks',
      client: {
        onChanges() { return () => {}; },
        async invoke(app, action, args, {resource}) {
          sent.push([resource, args.title]);
          if (sent.length === 1) return {resources:['tl:so.tilo.tasks:root-tasks/first']};
          return new Promise((_, reject) => { window.refuse = () => reject(Error('Access denied')); });
        },
      },
      onToast() { window.refused = true; },
    });
  })()`);
  await tab.waitFor('!!document.querySelector("input.entry")');
  await tab.evaluate('document.querySelector("input.entry").focus()');
  const submit = async text => {
    await tab.send('Input.insertText', {text});
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter'});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter'});
  };
  await submit('Paper');
  await submit('Linen');
  await tab.waitFor('!!window.refuse');
  await tab.evaluate('refuse()');
  await tab.waitFor('!!window.refused');
  assert.equal(await tab.evaluate('document.activeElement.value'), 'Linen');
  await tab.evaluate('window.refuse = null; window.refused = false');
  await submit(' roll');
  await tab.waitFor('!!window.refuse');
  await tab.send('Input.insertText', {text:'New draft'});
  await tab.evaluate('refuse()');
  await tab.waitFor('!!window.refused');
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Escape', autoRepeat:true});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Escape'});
  assert.equal(await tab.evaluate('document.activeElement.value'), 'New draft');
  assert.deepEqual(await tab.evaluate('sent'), ['Paper', 'Linen', 'Linen roll']
    .map(title => ['tl:so.tilo.tasks:root-tasks', title]));
  await tab.evaluate('pane.dispose()');
});

test('a direct question follows its signed result without consuming later input', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let draft = '';
    function draw(pressed = []) {
      return JSON.stringify({ok:true, handle:1, pressed,
        body:'<div class="w-docked-foot"><textarea class="w-rich-input" data-submit="1" data-a="edit" data-k="ask"'
          + (window.thread ? ' data-record="tl:so.tilo.chat:root-chat/private" data-field="body">' : ' data-record="root-assistant">')
          + draft + '</textarea>'
          + '<button class="w-btn plain icon-only" data-icon="send" data-record="root-assistant" data-k="send" data-ev="press" aria-label="Send"><svg class="tilo-glyph"></svg></button></div>'});
    }
    export function web_open_app() { return draw(); }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') { draft = cmd.text; return draw(); }
      if (cmd.kind !== 'fire') return draw();
      const argument = {body:draft};
      // The window can't place a new private conversation for the agent.
      // For an existing one it can clear its local field optimistically.
      if (window.existing) draft = '';
      if (window.thread) return draw([{resource:'tl:so.tilo.assistant:root-assistant',
        action:'ask_in_thread', argument}]);
      return draw([{resource:'tl:so.tilo.chat:root-chat', argument,
        action:window.existing ? 'send_with_files' : 'write_to'}]);
    }
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.other = document.body.appendChild(document.createElement('input'));
    window.sent = [];
    window.notices = [];
    window.peer = {workspace:'studio', userPublicKey:'ada', resourceScope:{workspace:'studio'}};
    window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/assistant', appId:'so.tilo.assistant',
      client:{peer, workspace:peer.workspace, onChanges() { return () => {}; },
        invoke(app, action, args) {
          sent.push([app, action, args.body]);
          return new Promise((resolve, reject) => {
            window.settle = ok => ok ? resolve({resources:['tl:so.tilo.chat:root-chat/new']})
              : reject(Error('Access denied'));
          });
        },
      },
      onToast:message => notices.push(message),
    });
  })()`);
  await tab.waitFor('!!document.querySelector("textarea")');
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};true`);
  await tab.evaluate('window.field = document.querySelector("textarea"); field.focus()');
  const type = text => tab.send('Input.insertText', {text});
  const enter = async () => {
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter'});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter'});
  };
  await type('First');
  await enter();
  await tab.waitFor('sent.length === 1');
  assert.deepEqual(await tab.evaluate(`(async () => {
    const button = field.parentElement.querySelector('button[data-icon=send]');
    // CSS animation completion doesn't mutate the document. Wait only
    // for the finite delay, leaving the progress ring running.
    await Promise.all(button.getAnimations({subtree:true})
      .filter(a => Number.isFinite(a.effect.getComputedTiming().endTime)).map(a => a.finished));
    return [field.ariaBusy, getComputedStyle(button.firstElementChild).visibility,
      getComputedStyle(button, '::after').visibility];
  })()`), ['true', 'hidden', 'visible']);
  await enter();
  await tab.evaluate('other.focus()');
  await type('Elsewhere');
  await tab.evaluate('settle(true)');
  await tab.waitFor('field.value === "" && !field.ariaBusy');
  assert.deepEqual(await tab.evaluate('[sent, other.value, other === document.activeElement]'),
    [[['so.tilo.chat', 'write_to', 'First']], 'Elsewhere', true]);

  await tab.evaluate('field.focus()');
  await type('Next');
  await tab.evaluate('document.querySelector("button").click()');
  await tab.waitFor('sent.length === 2');
  await tab.evaluate('field.select()');
  await type('Next');
  assert.equal(await tab.evaluate('field.ariaBusy'), null);
  await tab.evaluate('settle(true); window.existing = true');
  await enter();
  await tab.waitFor('sent.length === 3 && !field.value');
  assert.deepEqual(await tab.evaluate('sent.slice(1)'), [
    ['so.tilo.chat', 'write_to', 'Next'], ['so.tilo.chat', 'send_with_files', 'Next'],
  ]);
  await tab.evaluate('settle(false)');
  await tab.waitFor('notices.length === 1');
  assert.deepEqual(await tab.evaluate('[field.value, field.ariaBusy]'), ['Next', null]);
  assert.equal(await tab.evaluate('notices[0].title'), 'Message not sent');
  await tab.evaluate('window.thread = true');
  await type(' chat');
  await tab.waitFor('!!document.querySelector("textarea[data-field]")');
  await tab.evaluate('window.field = document.querySelector("textarea"); field.focus()');
  await enter();
  await tab.waitFor('sent.length === 4 && field.ariaBusy === "true"');
  await enter();
  assert.deepEqual(await tab.evaluate('sent.slice(3)'), [['so.tilo.assistant','ask_in_thread','Next chat']]);
  await tab.evaluate('settle(false)');
  await tab.waitFor('notices.length === 2 && !field.ariaBusy');
  await tab.evaluate('peer.resourceScope = undefined');
  await enter();
  assert.deepEqual(await tab.evaluate('[field.value, sent.length, notices.length]'), ['Next chat', 4, 3]);
  await tab.evaluate('pane.dispose()');
});

for (const app of ['chat','assistant']) test(app + ' waits for its own offer and keeps the draft when a send fails', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const resource = 'tl:so.tilo.chat:root-chat/channel';
    let draft = '';
    function draw(pressed = []) {
      return JSON.stringify({ok:true, handle:1, pressed,
        body:'<div><textarea class="w-rich-input" data-submit="1" data-a="edit" data-k="write"'
          + ' data-record="tl:so.tilo.chat:root-chat/private" data-field="words">' + draft + '</textarea>'
          + '<button class="primary" ${app === 'assistant' ? 'data-send-to="tl:so.tilo.chat:root-chat/channel" data-record="root-assistant"' : 'data-record="root-chat/channel"'} data-k="post" data-ev="press">Send</button></div>'});
    }
    export function web_open_app() { return draw(); }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') { draft = cmd.text; return draw(); }
      const argument = {body:draft, draft:{app:'so.tilo.chat', kind:'tl.so.tilo.chat.Draft', id:'root-chat/private'}};
      draft = '';
      return draw([{action:'send', resource, argument}]);
    }
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.sent = [];
    window.notices = [];
    const client = {
      workspace:'studio',peer:{workspace:'studio',userPublicKey:'ada'},
      onChanges() { return () => {}; },
      async resolveTarget(provider, action, {resource}) {
        if (!window.allowed) return null;
        return {provider, address:{resource, action}};
      },
      async invoke(target, argument) {
        window.sent.push([target.address, argument]);
        throw new Error('Permission denied');
      },
    };
    window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/${app}', appId:'so.tilo.${app}', client,
      onToast:message => window.notices.push(message),
    });
  })()`);
  await tab.waitFor('!!document.querySelector("textarea")');
  await tab.evaluate('document.querySelector("textarea").focus()');
  await tab.send('Input.insertText', {text: 'Picnic'});
  await tab.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'Enter'});
  await tab.waitFor('window.notices.length === 1');
  assert.deepEqual(await tab.evaluate('[window.sent, document.activeElement.value]'), [[], 'Picnic']);
  await tab.evaluate('window.allowed = true; document.querySelector("button").click()');
  await tab.waitFor('window.notices.length === 2');
  assert.deepEqual(await tab.evaluate('[window.sent, document.querySelector("textarea").value]'), [
    [[{resource: 'tl:so.tilo.chat:root-chat/channel', action: 'send'}, {body: 'Picnic', draft: null}]], 'Picnic',
  ]);
  await tab.evaluate('window.pane.dispose()');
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
        + '<input type="checkbox" data-k="flag" data-record="' + activeChannel + '">'
        + '<input data-field="title" data-k="title" data-record="' + activeChannel + '">'
        + '<textarea data-a="edit" data-field="body" data-k="composer" data-record="' + activeChannel + '">' + draft + '</textarea>'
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
      let reading, releaseRead;
      const readStarted = new Promise(r => { reading = r; });
      const readBarrier = new Promise(r => { releaseRead = r; });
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
              reading();
              await readBarrier;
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
        provComposer.value = 'Draft';
        provComposer.dispatchEvent(new Event('input', {bubbles: true}));
        releaseCreate();
        await within(readStarted, 'waiting for the new record');
        provComposer.value += ' typed during create';
        provComposer.setSelectionRange(11, 11);
        provComposer.dispatchEvent(new Event('input', {bubbles: true}));
        releaseRead();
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
              const address = 'tl:so.tilo.chat:chan-daemon-42';
              const root = 'tl:so.tilo.chat:root-chat';
              return {
                resources: [root, address],
                value: {app:'so.tilo.chat', kind:'tl.so.tilo.chat.TextChannel', id:'chan-daemon-42',
                  made:[{id:'chan-daemon-42', address}, {id:'root-chat', address:root}]},
              };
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

  for (const [reason, resources, value = null] of [
    ['denied', null], ['empty', []], ['ambiguous', ['tl:so.tilo.chat:a', 'tl:so.tilo.chat:b']],
    ['another provider', ['tl:so.tilo.notes:other']],
    ['mismatched return', ['tl:so.tilo.chat:a', 'tl:so.tilo.chat:b'], {
      app:'so.tilo.chat', kind:'tl.so.tilo.chat.TextChannel', id:'a',
      made:[{id:'a', address:'tl:so.tilo.chat:b'}],
    }],
  ]) await t.test(`${reason} create suppresses provisional calls without blocking text params`, async sub => {
    const tabD = await fixture(sub, channelEngine);
    const resD = await tabD.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const within = (p, label) => Promise.race([
        p,
        new Promise((_, reject) => setTimeout(() => reject(new Error('timeout waiting for ' + label)), 3000)),
      ]);
      const invocations = [];
      let settleCreate;
      let createStarted;
      const createInFlight = new Promise(r => { createStarted = r; });
      const createBarrier = new Promise(resolve => { settleCreate = resolve; });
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
              const resources = await createBarrier;
              if (!resources) throw new Error('permission denied');
              return {value: ${JSON.stringify(value)}, resources};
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
        settleCreate(${JSON.stringify(resources)});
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

test('a Browser mirror shows the presenter in the shell and leaves the local app untouched', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    let list, shown, watches = 0, stops = 0;
    const host = 'ab'.repeat(32);
    const offer = {app: 'so.tilo.browser', host, tab: '13876876910581571587'};
    const peer = {
      workspace: 'workspace',
      live: {presenceMembers: () => [{publisher: host, label: 'Val'}]},
      windows: {
        onPages(callback) { list = callback; callback([]); return () => { list = null; }; },
        watch(spec) {
          ++watches;
          shown = spec;
          return () => { ++stops; spec.onEnd('left'); };
        },
      },
    };
    const shell = mountWebShell({peer});
    try {
      const local = document.querySelector('.w-split-stage');
      const button = document.querySelector('.w-live-pages button');
      const stage = document.querySelector('.w-live-page');
      const words = stage.querySelector('[role="document"]');
      const canvas = stage.querySelector('canvas');
      const idle = stage.hidden && !local.hidden;
      list([offer]);
      const offered = !watches && !local.hidden && button.textContent === 'Watch live';
      button.click();
      const watching = local.hidden && !stage.hidden && button.textContent === 'Leave live view'
        && document.querySelector('.w-live-pages').textContent.includes('Val');
      const rect = {x: 0, y: 0, w: 200, h: 130};
      const item = {kind: 'text', text: 'Chapter one', size: 16, family: 'serif',
        weight: 400, color: [0, 0, 0, 255], align: 'line'};
      const page = {viewport: {x: 200, y: 130}, background: [240, 255, 230, 255],
        items: [[{...rect, y: 15, h: 22}, rect, 1, item]]};
      shown.onPage(page);
      const pixel = Array.from(canvas.getContext('2d').getImageData(2, 2, 1, 1).data);
      const first = !canvas.hidden && words.textContent;
      item.text = 'Scrolled <b>chapter</b>';
      shown.onPage(page);
      const scrolled = words.textContent;
      const noHtml = !words.querySelector('b');
      const previous = shown;
      button.click();
      const left = !local.hidden && !words.textContent && !canvas.width;
      button.click();
      previous.onPage(page);
      const noOld = !words.textContent;
      shown.onPage(page);
      const rejoined = words.textContent;
      list([]);
      const revoked = stage.hidden && !local.hidden && !canvas.width && !words.textContent;
      list([offer]);
      const loose = !local.hidden && watches === 2;
      button.click();
      shown.onPage(page);
      document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape'}));
      const escaped = stage.hidden && !local.hidden && !words.textContent;
      return {idle, offered, watching, pixel, first, scrolled, noHtml, left, noOld,
        rejoined, revoked, loose, escaped, watches, stops};
    } finally { shell.dispose(); }
  })()`);
  assert.deepEqual(result, {
    idle: true, offered: true, watching: true, pixel: [240, 255, 230, 255],
    first: 'Chapter one', scrolled: 'Scrolled <b>chapter</b>', noHtml: true,
    left: true, noOld: true, rejoined: 'Scrolled <b>chapter</b>',
    revoked: true, loose: true, escaped: true, watches: 3, stops: 3,
  });
});

test('choosing a different presenter or workspace clears pixels, text and delayed images', async t => {
  const tab = await fixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {
    width: 360, height: 640, deviceScaleFactor: 2, mobile: false,
  });
  const result = await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const first = {host: 'aa'.repeat(32), tab: '608'};
    const second = {host: 'cc'.repeat(32), tab: '707'};
    let active = null, subscribed = false, closed = 0, decode;
    const peer = {
      workspace: 'old',
      live: {presenceMembers: () => [first, second].map((row, i) => ({
        publisher: row.host, label: 'Ada', device: i ? 'Tablet' : 'Laptop',
      }))},
      windows: {
        onPages(fn) { subscribed = true; fn([first, second]); return () => { subscribed = false; }; },
        watch(spec) { active = spec; return () => { active = null; }; },
      },
    };
    const shell = mountWebShell({peer, switchWorkspace: async () => ({workspace: 'new'})});
    const oldCreate = globalThis.createImageBitmap;
    try {
      const choice = document.querySelector('.w-live-pages select');
      const button = document.querySelector('.w-live-pages button');
      const stage = document.querySelector('.w-live-page');
      const words = stage.querySelector('[role="document"]');
      const canvas = stage.querySelector('canvas');
      const labels = [...choice.options].map(o => o.textContent);
      choice.selectedIndex = 1;
      button.click();
      const selected = active.host;
      const viewport = {x: 800, y: 480};
      const clip = {x: 0, y: 0, w: 800, h: 480};
      const whole = {viewport, background: [255, 255, 255, 255], items: [
        [clip, {...clip, w: 200}, 1, {kind: 'fill', color: [24, 55, 71, 255], radius: 0}],
        [{...clip, y: 80, h: 20}, clip, 1, {kind: 'text', text: 'Still here', family: 'serif',
          size: 14, italic: false, weight: 400, color: [0,0,0,255], align: 'line'}],
        [{x: 201, y: 200, w: 10, h: 10}, clip, 1, {kind: 'image', hash: 'image'}],
      ]};
      globalThis.createImageBitmap = () => new Promise(done => { decode = done; });
      active.onPage(whole, () => Uint8Array.of(1));
      const read = x => [...canvas.getContext('2d').getImageData(Math.round(x*canvas.width), 2, 1, 1).data];
      const pixels = [read(.1), read(.75)];
      active.onPage(null);
      const cleared = !words.textContent && !canvas.width && !stage.querySelector('[role="status"]').hidden;
      decode({close() { closed++; }});
      await Promise.resolve();
      const text = {...whole, items: [whole.items[1]]};
      active.onPage(text);
      const recovered = words.textContent;
      // On a narrow screen the shell flexes vertically. Constrain the width
      // itself and wait for the painted canvas to follow the new viewport.
      stage.style.width = '320px';
      const began = performance.now();
      while (canvas.clientWidth > 320 && performance.now() - began < 3000) {
        await new Promise(done => requestAnimationFrame(done));
      }
      const resized = canvas.clientWidth > 0 && canvas.clientWidth <= stage.clientWidth
        && Math.abs(canvas.clientWidth / canvas.clientHeight - 800 / 480) < .02;
      const zoom = document.querySelector('.w-live-size');
      const offeredSize = !zoom.hidden && zoom.textContent === '100%';
      const back = button.textContent === 'Back to app' && button.title === 'Leave live view';
      zoom.click();
      stage.scrollLeft = 115;
      active.onPage(text);
      const panned = canvas.clientWidth === 800 && stage.scrollLeft === 115
        && zoom.textContent === 'Fit';
      zoom.click();
      const refit = !stage.scrollLeft && canvas.clientWidth <= stage.clientWidth;
      const previous = active;
      await shell.switchWorkspace('new');
      previous.onPage(text);
      return {labels, selected, pixels, cleared, closed, recovered, resized,
        offeredSize, panned, refit, back,
        moved: !subscribed && !active && !canvas.width && !words.textContent && !stage.isConnected};
    } finally { globalThis.createImageBitmap = oldCreate; shell.dispose(); }
  })()`);
  assert.deepEqual(result, {
    labels: ['Browser from Ada · Laptop', 'Browser from Ada · Tablet'], selected: 'cc'.repeat(32),
    pixels: [[24, 55, 71, 255], [255, 255, 255, 255]], cleared: true,
    closed: 1, recovered: 'Still here', resized: true, moved: true,
    offeredSize: true, panned: true, refit: true, back: true,
  });
});

test('an unavailable page leaves the app usable, supports retry, and stops in a hidden tab', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const offer = {host: 'ee'.repeat(32), tab: '103', name: 'June'};
    let active, timeout, attempts = 0, stops = 0, inputs = 0;
    const shell = mountWebShell({peer: {
      workspace: 'here',
      windows: {
        onPages(fn) { fn([offer]); return () => {}; },
        watch(spec) {
          ++attempts;
          if (attempts === 1) throw new Error('No page here yet');
          active = spec;
          return () => { ++stops; };
        },
        sendInput() { ++inputs; },
      },
    }});
    const set = globalThis.setTimeout;
    try {
      const button = document.querySelector('.w-live-pages button');
      const stage = document.querySelector('.w-live-page');
      const retry = stage.querySelector('button');
      const words = stage.querySelector('[role="document"]');
      const local = document.querySelector('.w-split-stage');
      const canvas = stage.querySelector('canvas');
      const named = document.querySelector('.w-live-context').innerText.includes('Browser from June');
      button.click();
      const usable = !local.hidden && stage.hidden && !canvas.width;
      // Expire only the wait for a first page. The rest of the shell remains live.
      globalThis.setTimeout = (callback, delay, ...args) => {
        if (delay === 10000) { timeout = callback; return 0; }
        return set(callback, delay, ...args);
      };
      button.click();
      globalThis.setTimeout = set;
      const late = active;
      timeout();
      const retryOffered = !retry.hidden;
      retry.click();
      const rect = {x: 0, y: 0, w: 300, h: 180};
      const frame = {viewport: {x: 300, y: 180}, background: [255, 255, 255, 255], items: [
        [rect, rect, 1, {kind: 'image', hash: 'photo'}],
      ]};
      const photo = document.createElement('canvas');
      photo.width = photo.height = 4;
      const pixels = photo.getContext('2d');
      pixels.fillStyle = '#174b5a';
      pixels.fillRect(0, 0, 4, 4);
      const source = await new Promise(done => photo.toBlob(done));
      const bytes = new Uint8Array(await source.arrayBuffer());
      active.onPage(frame, () => bytes);
      const sample = () => canvas.getContext('2d').getImageData(2, 2, 1, 1).data[0];
      const began = performance.now();
      while (sample() !== 23 && performance.now() - began < 3000) {
        await new Promise(done => requestAnimationFrame(done));
      }
      late.onPage(null);
      const restored = sample() === 23 && !canvas.hidden && !stage.hidden;
      stage.dispatchEvent(new WheelEvent('wheel', {deltaY: 450, bubbles: true}));
      stage.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowDown', bubbles: true}));
      Object.defineProperty(document, 'hidden', {value: true, configurable: true});
      document.dispatchEvent(new Event('visibilitychange'));
      delete document.hidden;
      document.dispatchEvent(new Event('visibilitychange'));
      const hidden = stage.hidden && !canvas.width && !words.textContent && !local.hidden;
      return {named, usable, retryOffered, restored, hidden, attempts, stops, inputs};
    } finally { globalThis.setTimeout = set; shell.dispose(); }
  })()`);
  assert.deepEqual(result, {
    named: true, usable: true, retryOffered: true, restored: true, hidden: true, attempts: 3, stops: 2, inputs: 0,
  });
});

test('Assistant opens a published result in its live editor and keeps the conversation on return', async t => {
  const tab = await fixture(t, `
    let handle = 0, record;
    const notes = 'so.tilo.notes';
    export default function init() {}
    export function web_open_app(_, path) {
      const app = 'so.tilo.' + path.split('/').pop();
      const body = app === notes ? '<p>Default page</p>' : app === 'so.tilo.assistant'
        ? '<textarea></textarea><div role="log" style="overflow:auto;height:240px">' +
          '<div style="height:420px">Earlier replies</div><button data-ev="activate" data-k="slow">Timeline</button>' +
          '<button data-ev="activate" data-k="one">Plan</button>' +
          '<button data-ev="activate" data-k="missing">Old plan</button><div style="height:320px">More replies</div></div>' : '';
      return JSON.stringify({ok:true, handle:++handle, app:{app}, body});
    }
    export function web_hydrate() { return JSON.stringify({ok:true}); }
    export function web_active_document() {
      return JSON.stringify({ok:true, document:{app:notes, record, windowTitle:record === 'root-book/one' ? 'Release plan' : 'Other note'}});
    }
    export function web_act(_, raw) {
      const {key, open} = JSON.parse(raw);
      if (open) {
        record = open === 'root-book/missing' ? 'root-book/other' : open;
        return JSON.stringify({ok:true, body:'<article>' + record + '</article>'});
      }
      return JSON.stringify({ok:true, pressed:[{app:'so.tilo.session', resource:'so.tilo.session',
        action:'open', call_id:key, argument:{resource:'tl:so.tilo.notes:root-book/' + key}}]});
    }
    export function web_answer_call(_, id, value) {
      window.answers[id] = JSON.parse(value).ok;
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `, {'apps/tl/notes/app.tl':'app so.tilo.notes "Notes" ()',
    'apps/tl/assistant/app.tl':'app so.tilo.assistant "Assistant" ()'});
  for (const [width, motion] of [[1050, 'no-preference'], [390, 'reduce'], [390, 'no-preference']]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:motion}]});
    await tab.send('Emulation.setDeviceMetricsOverride', {width, height:760, deviceScaleFactor:1, mobile:false});
    const result = await tab.evaluate(`(async () => {
      const {mountWebShell} = await import('/shell/host.mjs');
      window.answers = {};
      let release, delayed = false;
      const ready = new Promise(resolve => release = resolve);
      const shell = mountWebShell({peer:{workspace:'ws', userPublicKey:'af'.repeat(32),
        getSnapshot:() => ({phase:'ready'}), actions:{
          catalogue:async () => ({rows:[]}),
          read:async provider => {
            if (provider === 'store:so.tilo.notes') {
              if (!delayed && document.querySelector('.w-split-body[aria-busy] p')) {
                delayed = true;
                await ready;
              }
              return {records:[{record:'book'}]};
            }
            if (provider === 'so.tilo.notes') return {records:[{record:'book',document:'aabb'}]};
            return {records:[]};
          },
        }}});
      try {
        const pane = document.querySelector('.w-split-pane');
        const chat = document.querySelector('.w-split-primary');
        async function until(condition) {
          for (let i = 0; i < 120; i++) {
            if (condition()) return;
            await new Promise(requestAnimationFrame);
          }
          throw Error(condition + ' ' + document.body.innerText.slice(0,200));
        }
        await until(() => chat.querySelector('textarea'));
        const draft = chat.querySelector('textarea');
        draft.value = 'Next question';
        const log = chat.querySelector('[role=log]');
        log.scrollTop = 328;
        const plan = chat.querySelector('[data-k=one]');
        const narrow = innerWidth === 390;
        const entering = () => [...pane.querySelectorAll('.w-split-body')].some(body =>
          body.getAnimations().some(a => a.animationName === 'tilo-view-enter'));
        const side = document.querySelector('.w-side-view');
        if (!narrow) {
          chat.querySelector('[data-k=slow]').click();
          await until(() => delayed && pane.querySelector('p'));
          if (pane.querySelector('p').checkVisibility({visibilityProperty:true})) throw Error('Default page visible');
        }
        plan.focus();
        plan.click();
        if (narrow) {
          await until(() => delayed);
          if (entering() || side.textContent === 'Release plan') throw Error('Revealed unverified document');
          const progress = getComputedStyle(pane, '::after');
          if (progress.content === 'none' || (progress.animationName !== 'none') !==
              matchMedia('(prefers-reduced-motion: no-preference)').matches) throw Error('Unexpected progress motion');
          release();
        }
        await until(() => pane.querySelector('article') && answers.one);
        if (entering() !== matchMedia('(prefers-reduced-motion: no-preference)').matches) {
          throw Error('Document reveal missed the ready state or ignored reduced motion');
        }
        release();
        if (!narrow) await until(() => answers.slow === false);
        if (side.textContent !== 'Release plan' || pane.getAttribute('aria-label') !== 'Release plan') {
          throw Error('Expected the verified title, got ' + side.textContent);
        }
        const shown = pane.innerText.trim();
        const button = document.querySelector('.w-view-return');
        const fits = chat.hidden === narrow && !pane.hidden && (button.offsetWidth >= 44) === narrow;
        if (narrow) {
          const back = new Promise(resolve => addEventListener('popstate',resolve,{once:true}));
          button.focus();
          button.click();
          await back;
        }
        const returned = !chat.hidden && document.activeElement === plan && log.scrollTop === 328 && draft.value === 'Next question';
        const article = pane.querySelector('article');
        chat.querySelector('[data-k=missing]').click();
        await until(() => answers.missing === false);
        const notice = document.querySelector(${JSON.stringify(refusedToast)});
        const refused = !!notice?.checkVisibility({visibilityProperty:true}) && side.textContent === 'Release plan'
          && pane.ariaLabel === 'Release plan' && pane.querySelector('article') === article
          && article.textContent === 'root-book/one' && !pane.querySelector('[aria-busy]')
          && document.activeElement === plan && draft.value === 'Next question' && log.scrollTop === 328;
        return {shown, fits, returned, refused};
      } finally { release(); shell.dispose(); }
    })()`);
    assert.deepEqual(result, {shown:'root-book/one', fits:true, returned:true, refused:true});
  }
});

test('workspace stage preserves edits through focus, resizing and refused document links', async t => {
  const tab = await fixture(t, `
    let handle = 0;
    export default function init() {}
    export function web_open_app(_, path) {
      return JSON.stringify({ok:true, handle:++handle, body:'<textarea placeholder="' + path + '"></textarea>'});
    }
    export function web_close_app() {}
  `, {'apps/tl/notes/app.tl': 'app so.tilo.notes "Notes" ()'});
  await tab.send('Emulation.setDeviceMetricsOverride', {
    width: 1280, height: 800, deviceScaleFactor: 1, mobile: false,
  });
  const result = await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const shell = mountWebShell({peer: {workspace: 'test'}});
    try {
      const bar = document.querySelector('.w-workbench-bar');
      const trigger = document.querySelector('.tilo-web-rail .w-view-toggle');
      if (!trigger || bar.offsetHeight) throw Error('The workspace reserves a toolbar');
      trigger.click();
      if (!bar.matches(':popover-open')) throw Error('Cannot open layout controls');
      const picker = bar.querySelector('select');
      const [first, second, both, end] = bar.querySelectorAll('button');
      const pane = document.querySelector('.w-split-pane');
      const primary = document.querySelector('.w-split-primary');
      const divider = document.querySelector('.w-split-resizer');
      async function until(ready) {
        for (let i = 0; i < 120; i++) {
          if (ready()) return;
          await new Promise(requestAnimationFrame);
        }
        throw new Error('Stage did not become ready: ' + document.body.innerText);
      }
      await until(() => picker.options.length > 1);
      picker.value = 'so.tilo.notes';
      picker.dispatchEvent(new Event('change'));
      await until(() => pane.querySelector('textarea'));
      if (bar.matches(':popover-open')) throw Error('Picker stayed open over the document');
      const draft = pane.querySelector('textarea');
      draft.value = 'Half a sentence';
      const width = primary.offsetWidth;
      divider.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowLeft'}));
      const resized = primary.offsetWidth < width;
      // Only the workspace changes size. A browser sidebar, system rail or
      // embedding host can leave less room than window.innerWidth suggests.
      const content = pane.parentElement;
      const fit = async pixels => {
        content.style.width = pixels + 'px';
        await new Promise(requestAnimationFrame);
        await new Promise(requestAnimationFrame);
      };
      draft.focus();
      draft.setSelectionRange(5, 6);
      await fit(780);
      divider.dispatchEvent(new KeyboardEvent('keydown', {key:'End'}));
      if (pane.offsetWidth < 360 || primary.offsetWidth < 360 || divider.hidden) throw Error('Cramped split');
      const preferred = primary.offsetWidth;
      await fit(390);
      if (!both.hidden || !primary.hidden || pane.offsetWidth !== 390) throw Error('Lost active view');
      await fit(780);
      if (both.hidden || divider.hidden || primary.offsetWidth !== preferred ||
          document.activeElement !== draft || draft.selectionStart !== 5) throw Error('Lost split or caret');
      second.click();
      await fit(390);
      await fit(1024);
      if (!primary.hidden || both.hidden) throw Error('Lost the explicit focus choice or split command');
      first.click();
      const hidden = pane.hidden;
      second.click();
      const focused = primary.hidden && !pane.hidden;
      both.click();
      const kept = draft.isConnected && draft.value === 'Half a sentence' && !primary.hidden;
      draft.focus();
      draft.setSelectionRange(5,6);
      const title = pane.ariaLabel;
      const opened = await shell.openSplitPane({app:'so.tilo.notes', record:'root-notes/denied'});
      const notice = document.querySelector(${JSON.stringify(refusedToast)});
      const refused = !opened && !!notice?.checkVisibility({visibilityProperty:true}) && pane.ariaLabel === title
        && pane.querySelector('textarea') === draft && draft.isConnected && draft.value === 'Half a sentence'
        && document.activeElement === draft && draft.selectionStart === 5 && draft.selectionEnd === 6;
      end.click();
      return {resized, hidden, focused, kept, refused, closed:pane.hidden && !primary.hidden};
    } finally { shell.dispose(); }
  })()`);
  assert.deepEqual(result, {resized:true, hidden:true, focused:true, kept:true, refused:true, closed:true});
});

test('a live split commits the release and rolls back Escape, touch cancellation and rotation', async t => {
  const tab = await fixture(t, `
    let handle = 0;
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:++handle, body:'<textarea></textarea>'});
    }
    export function web_close_app() {}
  `, {'apps/tl/notes/app.tl': 'app so.tilo.notes "Notes" ()'});
  await tab.send('Emulation.setDeviceMetricsOverride', {
    width:1280, height:800, deviceScaleFactor:1, mobile:false,
  });
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.shell = mountWebShell({peer:{workspace:'test'}});
    shell.openSplitPane('so.tilo.notes');
    window.divider = document.querySelector('.w-split-resizer');
    window.primary = document.querySelector('.w-split-primary');
    window.content = divider.parentElement;
    window.settle = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))));
  })()`);
  // The pane loads Notes asynchronously and can take more than two frames.
  await tab.waitFor("!!document.querySelector('.w-split-pane textarea')");
  await tab.evaluate(`
    window.draft = document.querySelector('.w-split-pane textarea');
    draft.value = 'Still editing';
    settle()
  `);
  const width = () => tab.evaluate('primary.offsetWidth');
  const center = () => tab.evaluate(`(() => {
    const box = divider.getBoundingClientRect();
    return {x:box.x + box.width/2, y:box.y + box.height/2};
  })()`);
  const mouse = (type, point) => tab.send('Input.dispatchMouseEvent', {
    type, ...point, button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1,
  });
  const start = await width();
  const point = await center();
  const left = {...point, x:point.x - 70};
  assert.equal(await tab.evaluate(`(() => {
    const box = divider.getBoundingClientRect();
    return document.elementFromPoint(box.left - 3, box.top + 80) !== divider &&
      document.elementFromPoint(box.left - 12, box.top + box.height / 2) === divider;
  })()`), true, 'only the touch grip extends into adjacent panes');
  await mouse('mousePressed', point);
  await mouse('mouseMoved', left);
  await tab.evaluate('settle()');
  assert.equal(await width(), start - 70);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Escape', code:'Escape'});
  await mouse('mouseReleased', left);
  assert.equal(await width(), start);

  const touch = (type, ...touchPoints) => tab.send('Input.dispatchTouchEvent', {type,touchPoints});
  await touch('touchStart', point);
  await touch('touchMove', left);
  await tab.evaluate('settle()');
  assert.equal(await width(), start - 70);
  await touch('touchCancel');
  // Chromium can acknowledge the injected touch before dispatching pointercancel.
  await tab.waitFor("!divider.dataset.dragging");
  assert.equal(await width(), start);

  await mouse('mousePressed', point);
  await mouse('mouseMoved', left);
  await tab.evaluate("content.style.width='390px'; settle()");
  await mouse('mouseReleased', left);
  await tab.evaluate("content.style.width=''; content.dir='rtl'; settle()");
  assert.equal(await width(), start);
  const rtl = await center();
  await mouse('mousePressed', rtl);
  await mouse('mouseMoved', {...rtl,x:rtl.x - 30});
  await mouse('mouseReleased', {...rtl,x:rtl.x - 60});
  await tab.evaluate('settle()');
  assert.equal(await width(), start + 60);
  assert.equal(await tab.evaluate("draft.isConnected && draft.value === 'Still editing' && !divider.dataset.dragging"), true);
  await tab.evaluate('shell.dispose()');
});

test('a phone gives each workspace view the full width and preserves the other draft', async t => {
  const tab = await fixture(t, `
    let handle = 0;
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:++handle, body:'<textarea></textarea>'});
    }
    export function web_close_app() {}
  `, {'apps/tl/notes/app.tl': 'app so.tilo.notes "Notes" ()'});
  await tab.send('Emulation.setDeviceMetricsOverride', {
    width: 390, height: 844, deviceScaleFactor: 1, mobile: false,
  });
  const result = await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const shell = mountWebShell({peer: {workspace: 'test'}});
    try {
      const bar = document.querySelector('.w-workbench-bar');
      const [first, second, both] = bar.querySelectorAll('button');
      const pane = document.querySelector('.w-split-pane');
      const primary = document.querySelector('.w-split-primary');
      const content = pane.parentElement;
      shell.openSplitPane('so.tilo.notes');
      for (let i = 0; i < 120 && !pane.querySelector('textarea'); i++) {
        await new Promise(requestAnimationFrame);
      }
      const draft = pane.querySelector('textarea');
      draft.value = 'Keep this';
      const opened = both.hidden && primary.hidden && pane.offsetWidth === content.offsetWidth;
      const trigger = document.querySelector('.w-view-toggle');
      trigger.click();
      const controls = [...bar.querySelectorAll('button:not([hidden]),select')];
      if (controls.some(el => el.offsetHeight < 44) || second.getAttribute('aria-pressed') !== 'true') {
        throw Error('Missing touch target or active view');
      }
      first.focus();
      first.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowDown', bubbles:true}));
      if (document.activeElement !== second) throw Error('Cannot reach the companion');
      second.dispatchEvent(new KeyboardEvent('keydown', {key:'ArrowDown', bubbles:true}));
      if (document.activeElement !== controls.at(-1)) throw Error('Hidden split interrupted keyboard navigation');
      bar.hidePopover();
      draft.focus();
      draft.setSelectionRange(1, 5);
      const travel = async navigate => {
        const changed = new Promise(resolve => window.addEventListener('popstate', resolve, {once:true}));
        navigate();
        await changed;
      };
      await travel(() => history.back());
      if (!pane.hidden || primary.hidden) throw Error('Back lost the thread');
      await travel(() => history.forward());
      if (pane.hidden || !primary.hidden || !draft.isConnected) throw Error('Forward lost the draft');
      if (document.activeElement !== draft || draft.selectionStart !== 1 || draft.selectionEnd !== 5) {
        throw Error('Forward lost the selection in the live editor');
      }
      trigger.click();
      await travel(() => first.click());
      const switched = pane.hidden && !primary.hidden && !bar.matches(':popover-open')
        && primary.offsetWidth === content.offsetWidth;
      await travel(() => history.forward());
      if (document.activeElement !== draft || draft.selectionStart !== 1 || draft.selectionEnd !== 5) {
        throw Error('Switching to the thread discarded the document selection');
      }
      await travel(() => history.back());
      second.click();
      return {opened, switched, kept: !pane.hidden && draft.isConnected && draft.value === 'Keep this'};
    } finally { shell.dispose(); }
  })()`);
  assert.deepEqual(result, {opened:true, switched:true, kept:true});
});

test('a formatting request acts once on the selected draft text', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const surface = document.createElement('div');
    document.body.append(surface);
    const render = command => {
      const next = document.createElement('div');
      const input = document.createElement('textarea');
      input.dataset.k = 'draft';
      input.dataset.richFormat = command;
      input.defaultValue = 'Café noir';
      next.append(input);
      morphChildren(surface, next, document.activeElement, true);
      return surface.firstChild;
    };
    const field = render('');
    const edits = [];
    field.oninput = () => edits.push(field.value);
    field.setSelectionRange(0, 4);
    render('bold:1');
    render('bold:1');
    await Promise.resolve();
    render('bold:2');
    await Promise.resolve();
    return edits;
  })()`);
  assert.deepEqual(result, ['**Café** noir', 'Café noir']);
});

test('a dock and its editor preview the move, scroll at the edge and drop once', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    let items = ['A','B','C','D','E','F'];
    export default function init() { window.ops = []; }
    function render() {
      const run = vertical => '<div class="w-drag-run" data-reorder data-k="' + (vertical?'list':'dock') + '"' +
        (vertical?' data-vertical':'') + '>' + items.map(key =>
          '<div class="w-part" data-run-item="' + key + '" data-title="' + key + '" data-k="' + key + '">' +
          (vertical ? '<span>' + key + '</span><button data-a="fire" data-ev="press" data-k="remove">×</button>' :
            '<div class="w-magnify"><button class="w-btn icon-only" data-a="fire" data-ev="press" data-k="launch" aria-label="' +
            key + '">' + key + '</button></div>') + '</div>').join('') + '</div>';
      return '<div class="w-col"><div class="w-scroll" style="flex:none;height:134px;width:230px">' +
        run(true) + '</div><div class="w-chrome-body">' + run(false) + '</div></div>';
    }
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,body:render(),css:${JSON.stringify(css)}});
    }
    export function web_act(handle,cmd) {
      const op = JSON.parse(cmd);
      window.ops.push(op);
      if (op.event === 'drop') {
        const to = items.indexOf(op.slot);
        items.splice(to,0,...items.splice(items.indexOf(op.source),1));
      }
      return JSON.stringify({ok:true,body:render()});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{};}},onReady}));
    await new Promise(requestAnimationFrame);
    window.point = node => {
      const box = node.getBoundingClientRect();
      return {x:box.left+box.width/2,y:box.top+box.height/2};
    };
    window.tile = key => document.querySelector('.w-magnify > [aria-label="'+key+'"]');
    window.order = () => Array.from(document.querySelectorAll('.w-magnify button'),b=>b.textContent).join('');
  })()`);
  const touch = (type,...touchPoints) => tab.send('Input.dispatchTouchEvent',{type,touchPoints});
  const start = await tab.evaluate("point(document.querySelector('.w-run-grip'))");
  const end = await tab.evaluate("document.querySelector('.w-scroll').getBoundingClientRect().bottom-4");
  await touch('touchStart',start);
  // One pixel into the edge zone gives less than half a pixel per
  // frame at 60 Hz. A stationary finger should still advance the list.
  await touch('touchMove',{x:start.x,y:end-25});
  const waitForScroll = async atEnd => tab.evaluate(`(async () => {
    const lane = document.querySelector('.w-scroll');
    const target = ${atEnd} ? lane.scrollHeight-lane.clientHeight-2 : 3;
    const deadline = performance.now()+3000;
    while (lane.scrollTop < target && performance.now() < deadline) {
      await new Promise(requestAnimationFrame);
    }
    return {offset:lane.scrollTop,target};
  })()`);
  const slow = await waitForScroll(false);
  assert.ok(slow.offset >= slow.target, JSON.stringify(slow));
  await touch('touchMove',{x:start.x,y:end});
  const fast = await waitForScroll(true);
  assert.ok(fast.offset >= fast.target, JSON.stringify(fast));
  assert.equal(await tab.evaluate('ops.length'),0);
  assert.ok(await tab.evaluate("parseFloat(tile('A').closest('[data-run-item]').style.translate) > 0"));
  await touch('touchEnd');
  assert.deepEqual(await tab.evaluate("[order(),ops.map(o=>[o.key,o.event,o.source,o.slot])]"),
    ['BCDEFA',[['list','drop','A','F']]]);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:false});
  const settled = () => tab.evaluate('Promise.all(document.getAnimations().filter(a=>a.id==="run-settle").map(a=>a.finished)).then(()=>true)');
  await settled();
  const mouse = (type,point) => tab.send('Input.dispatchMouseEvent',
    {type,...point,button:'left',buttons:type==='mouseReleased'?0:1,clickCount:1});
  const first = await tab.evaluate("point(tile('B'))");
  const last = await tab.evaluate("point(tile('A'))");
  await mouse('mousePressed',last);
  await mouse('mouseMoved',first);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased',first);
  assert.equal(await tab.evaluate('ops.length'),1);
  await settled();
  await mouse('mousePressed',last);
  await mouse('mouseMoved',first);
  await mouse('mouseReleased',first);
  assert.deepEqual(await tab.evaluate('[order(),ops.map(o=>o.event)]'),['ABCDEF',['drop','drop']]);
  await tab.evaluate("tile('B').focus()");
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'ArrowRight',code:'ArrowRight',modifiers:1});
  assert.deepEqual(await tab.evaluate('[order(),document.activeElement.textContent]'),['ACBDEF','B']);
  await tab.evaluate("document.querySelector('[data-k=remove]').click()");
  assert.equal(await tab.evaluate('ops.at(-1).key'),'remove');
  await tab.evaluate('pane.dispose()');
});

test('layer controls take clicks and their empty space reaches the desktop across hidden bindings', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t);
  const hits = await tab.evaluate(`(()=>{
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    document.body.innerHTML='<div class="w-layer" style="width:400px;height:300px">'+
      '<span hidden></span><div class="w-layer"><button id="canvas">Canvas</button></div>'+
      '<span hidden></span><div data-at="bottom" style="height:48px">'+
      '<button id="files" style="width:48px;height:48px">Files</button></div><span hidden></span></div>';
    const button = document.querySelector('#files');
    const {x,y} = button.getBoundingClientRect();
    const at = dx => document.elementFromPoint(x+dx,y+20)?.closest('button')?.id;
    const hits = [at(20),at(100)];
    button.parentElement.hidden=true;
    hits.push(at(20));
    button.parentElement.hidden=false;
    hits.push(at(20));
    return hits;
  })()`);
  assert.deepEqual(hits,['files','canvas','canvas','files']);
});

test('a short editor leaves room for the live dock as its size changes', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = '<div class="w-layer" style="width:390px;height:568px">' +
    '<div data-at="top"><div class="w-col"><div data-guide-for="[]"></div></div></div>' +
    '<div class="w-layer"><div class="w-col"><div class="w-row" id="dock" style="height:142px">' +
    '<div class="w-chrome-body" data-edge="top"></div></div></div></div>' +
    '<div class="w-col" data-at="center"><div class="w-col">' +
    '<div class="w-panel" data-sized style="height:360px"><div class="w-panel-head">Dock</div>' +
    '<div class="w-panel-body">Style<div class="w-card"><div class="w-chrome-body rounded" data-edge="bottom">' +
    'Dock preview</div></div></div></div></div></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(html)},css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:568,deviceScaleFactor:1,mobile:false});
  const positions = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',onReady}));
    const panel = document.querySelector('.w-panel');
    const dock = document.querySelector('#dock');
    const result = [];
    for (const height of [142, 80, 230]) {
      dock.style.height = height + 'px';
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const box = panel.getBoundingClientRect();
      result.push(box.top >= dock.getBoundingClientRect().bottom - 1 && box.bottom <= 569 && box.height >= 330);
    }
    pane.dispose();
    return result;
  })()`);
  assert.deepEqual(positions, [true,true,true]);
});

test('desktop editor keeps tabs and dock reachable while scrolling a long page', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = `<div class="w-layer" style="height:100%;width:100%">
    <div class="w-col" data-at="leading"><div class="w-col">
      <div data-guide-for='["dock"]' data-k="left"></div>
    </div></div>
    <div id="dock" style="position:absolute;inset:auto 0 0;height:96px">
      <div class="w-chrome-body" data-edge="bottom">Dock</div>
    </div>
    <div class="w-col" data-at="center"><div class="w-col">
      <div class="w-panel" data-sized style="--panel-width:264px">
        <div class="w-panel-head">Dock</div>
        <div class="w-panel-body"><div class="w-col">
          <div class="w-view-tabs"><button class="w-seg">Style</button></div>
          <div class="w-col" style="height:450px;flex-shrink:0">
            <div class="w-swapped" data-fill><div class="w-scroll">
              <div style="height:600px"></div><button id="last">Always</button>
            </div></div>
          </div>
        </div></div>
      </div>
    </div></div>
  </div>`;
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:680,height:480,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{};}},onReady}));
  })()`);
  await tab.waitFor("document.querySelector('.w-panel')?.style.getPropertyValue('--editor-room')");
  assert.deepEqual(await tab.evaluate(`(() => {
    const rect = s => document.querySelector(s).getBoundingClientRect();
    const tab = rect('.w-seg');
    document.querySelector('#last').scrollIntoView({block:'nearest',behavior:'instant'});
    const last = rect('#last');
    return [tab.height >= 44, rect('.w-seg').top === tab.top,
      last.top > tab.bottom && last.bottom <= rect('.w-panel').bottom,
      rect('.w-panel').bottom < rect('#dock').top];
  })()`), [true,true,true,true]);
});

test('a keypad press leaves its edge clickable and respects reduced motion', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const point = await tab.evaluate(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.append(style);
    document.body.style.cssText = '--tilo-raised:white;--tilo-secondary-hover:silver;--tilo-secondary-press:gray';
    document.body.innerHTML = '<button class="w-btn key large" style="width:120px"><span>7</span></button>';
    window.keypad = document.querySelector('button');
    window.presses = 0;
    keypad.onclick = () => presses++;
    const box = keypad.getBoundingClientRect();
    return {x:box.left + 1, y:box.top + box.height / 2};
  })()`);
  for (const value of ['no-preference', 'reduce']) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion', value}]});
    const mouse = type => tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1});
    await mouse('mousePressed');
    await tab.waitFor('getComputedStyle(keypad).backgroundColor === "rgb(128, 128, 128)"');
    const scale = await tab.evaluate(`(async () => {
      const legend = keypad.firstChild;
      await Promise.all(legend.getAnimations().map(a => a.finished));
      return getComputedStyle(legend).scale;
    })()`);
    if (value === 'reduce') assert.equal(scale, 'none');
    else assert.ok(Number(scale) < 1);
    await mouse('mouseReleased');
  }
  assert.equal(await tab.evaluate('presses'), 2);
});

test('a scrolling chart stays over its readings and a preview glyph fills its box', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = '<span class="w-icon file-preview" data-icon-size="preview"><svg class="tilo-glyph"></svg></span>' +
    '<div class="w-scroll across strip" style="width:215px"><div class="w-col">' +
    '<div class="w-row" style="gap:0"><div class="w-col" style="width:30px"></div>' +
    '<div class="w-col" style="width:420px;max-width:100%"><svg class="w-sparkline"></svg></div></div>' +
    '<div class="w-row" style="gap:0">' +
    '<div class="w-col" style="width:60px;max-width:100%">12:00</div>'.repeat(8) + '</div></div></div>';
  const result = await tab.evaluate(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.append(style);
    document.body.innerHTML = ${JSON.stringify(html)};
    const strip = document.querySelector('.w-scroll');
    const box = selector => document.querySelector(selector).getBoundingClientRect();
    const sample = (edge, child) => {
      const cell = box('.w-row:last-child > :' + child + '-child');
      return box('.w-sparkline')[edge] - (cell.left + cell.width / 2);
    };
    const first = sample('left', 'first');
    strip.scrollLeft = strip.scrollWidth;
    return [first, sample('right', 'last'), strip.scrollLeft, box('.tilo-glyph').width, box('.file-preview').width];
  })()`);
  const [first, last, scrolled, glyph, preview] = result;
  assert.ok(scrolled > 0);
  assert.ok(Math.abs(first) < 1 && Math.abs(last) < 1, JSON.stringify(result));
  assert.equal(glyph, preview);
});

test('desktop handles only offer matching edges and commit once on release', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tile = name => '<div class="w-magnify tiled"><button class="w-btn icon-only" data-k="' + name +
    '"><svg class="tile-mark" aria-hidden="true"><title>' + name + '</title></svg></button></div>';
  const html = '<div class="w-layer" style="height:100%;width:100%">' +
    ['leading','trailing'].map((edge,i) =>
      '<div class="w-col" data-at="' + edge + '"><div class="w-col">' +
      '<div class="w-drop-target" data-k="' + edge + '" data-guide-for="[&quot;' +
      (i ? 'dock' : 'other') + '&quot;]"><div style="width:76px;height:180px"></div></div></div></div>'
    ).join('') +
    '<div class="w-layer"><div class="w-chrome-body rounded" data-edge="bottom" aria-label="Dock">' +
    '<div class="w-drag-source" draggable="true" data-resource="dock" data-k="handle" data-title="Dock" ' +
    'data-a="fire" data-ev="activate" style="width:100px;height:48px;margin:90px auto"><span class="w-icon">' +
    '<svg class="tilo-glyph"></svg></span>Dock</div>' +
    '<div class="w-layer">' + tile('Notes') + '<div data-at="bottom"><div class="w-drawing" data-reading>' +
    '<svg viewBox="0 0 16 6" width="16" height="6"><circle cx="8" cy="3" r="2"/></svg></div></div></div>' +
    '<div class="w-drawing" data-drag-start style="width:14px;height:36px"></div>' + tile('Files') + '</div><div class="w-chrome-body rounded" data-edge="trailing">' +
    tile('Mail') + '</div></div></div>';
  const tab = await fixture(t, `
    export default function init() { window.events = []; }
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(html)},css:${JSON.stringify(css)}});
    }
    export function web_act(h,cmd) { window.events.push(JSON.parse(cmd)); return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:800,height:540,deviceScaleFactor:1,mobile:false});
  const [x,y] = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{};}},onReady}));
    await new Promise(requestAnimationFrame);
    const box = document.querySelector('[data-edge-handle]').getBoundingClientRect();
    return [box.x+20,box.y+20];
  })()`);
  const mouse = (type,x,y) => tab.send('Input.dispatchMouseEvent',
    {type,x,y,button:'left',buttons:type==='mouseReleased'?0:1,clickCount:1});
  await mouse('mousePressed',x,y);
  await mouse('mouseMoved',770,270);
  assert.deepEqual(await tab.evaluate(`new Promise(resolve=>requestAnimationFrame(() => resolve([
    document.querySelectorAll('[data-available]').length,
    document.querySelector('[data-over]')?.dataset.k,events.length
  ])))`),[1,'trailing',0]);
  const preview = () => tab.evaluate(`[...document.querySelectorAll('.w-edge-preview')].map(p =>
    [p.dataset.edge, p.textContent, p.inert, !!p.querySelector('button,[data-k]')])`);
  const swap = [['trailing','NotesFiles',true,false],['bottom','Mail',true,false]];
  assert.deepEqual(await preview(), swap);
  assert.ok(await tab.evaluate(`(() => {
    const side = document.querySelector('.w-edge-preview[data-edge=trailing]');
    const bottom = document.querySelector('.w-edge-preview[data-edge=bottom]');
    const mark = side.querySelector('.w-edge-mark svg').getBoundingClientRect();
    const rect = side.getBoundingClientRect();
    return side.querySelectorAll('.w-edge-mark').length === 1 && side.firstElementChild.matches('.w-edge-grip') &&
      side.lastElementChild.matches('.w-edge-resize') && mark.width === 6 && mark.height === 16 &&
      mark.right <= rect.right && rect.y + rect.height / 2 < bottom.getBoundingClientRect().top / 2;
  })()`));
  await mouse('mouseMoved',420,300);
  await tab.evaluate('new Promise(r => requestAnimationFrame(() => r(true)))');
  assert.deepEqual(await preview(), []);
  assert.deepEqual(await tab.evaluate(`[...document.querySelectorAll('.w-edge-ghost .w-icon')].map(icon =>
    [icon.textContent, !!icon.querySelector('button,[data-k]')])`), [['Notes',false],['Files',false]]);
  await mouse('mouseMoved',770,270);
  await tab.waitFor("!!document.querySelector('[data-previewing]')", {timeout:3000});
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased',770,270);
  assert.equal(await tab.evaluate("events.length + document.querySelectorAll('[data-available],.w-edge-ghost,.w-edge-preview,[data-placing]').length"),0);
  await mouse('mousePressed',x,y);
  await mouse('mouseReleased',x,y);
  assert.equal(await tab.evaluate('events.shift()?.event'),'activate');
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const touch = (type,...touchPoints) => tab.send('Input.dispatchTouchEvent',{type,touchPoints});
  // A CDP acknowledgement can precede dispatch on the page. Observe the
  // pointer event itself, then check cleanup without waiting for the DOM
  // to reach the expected state.
  const finishTouch = async type => {
    const event = type === 'touchCancel' ? 'pointercancel' : 'pointerup';
    await tab.evaluate(`(() => {
      window.edgeFinished = false;
      window.addEventListener('${event}', () => { window.edgeFinished = true; }, {capture:true, once:true});
    })()`);
    await touch(type);
    await tab.waitFor('window.edgeFinished', {timeout:3000});
  };
  // Compact layouts move the grip into the inspector to preserve the preview.
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:540,deviceScaleFactor:1,mobile:false});
  const grip = await tab.evaluate(`(() => {
    const source = document.querySelector('[data-edge-handle]');
    const panel = document.createElement('div');
    panel.className = 'w-panel';
    source.parentElement.before(panel);
    const head = panel.appendChild(document.createElement('div'));
    head.className = 'w-panel-head';
    const left = document.querySelector('[data-k=leading]');
    left.dataset.guideFor = JSON.stringify(['dock']);
    const top = left.parentElement.parentElement.cloneNode(true);
    top.dataset.at = 'top';
    top.querySelector('[data-k]').dataset.k = 'top';
    top.querySelector('[data-k]').firstElementChild.style.cssText = 'width:390px;height:76px';
    left.firstElementChild.style.height = '540px';
    left.parentElement.parentElement.before(top);
    head.appendChild(source);
    source.style.cssText = 'margin:90px auto';
    const r = source.getBoundingClientRect();
    return {x:r.x+2, y:r.y+2, width:r.width, height:r.height};
  })()`);
  assert.ok(grip.width >= 44 && grip.height >= 44);
  const start = {x:grip.x, y:grip.y};
  await touch('touchStart',start);
  await touch('touchMove',{x:360,y:270});
  await tab.waitFor("!!document.querySelector('[data-over]')");
  assert.deepEqual(await preview(), swap);
  // Move around the same corner without letting go. The top guide comes
  // first in the DOM but the side guide is closer on the first move.
  await touch('touchMove',{x:12,y:45});
  await tab.waitFor("document.querySelector('[data-over]')?.dataset.k === 'leading'");
  await touch('touchMove',{x:45,y:12});
  await tab.waitFor("document.querySelector('[data-over]')?.dataset.k === 'top'");
  assert.equal(await tab.evaluate("document.querySelectorAll('[data-over]').length"),1);
  await finishTouch('touchCancel');
  assert.equal(await tab.evaluate("events.length + document.querySelectorAll('[data-available],.w-edge-ghost,.w-edge-preview,[data-placing]').length"),0);
  // A dock that scrolls horizontally must still give a useful preview
  // when moved to a shorter edge. Only complete tiles should be visible.
  await tab.evaluate(`(() => {
    const dock = document.querySelector('.w-chrome-body[data-edge="bottom"]');
    const tile = dock.querySelector('.w-magnify');
    for (let i = 0; i < 24; i++) dock.append(tile.cloneNode(true));
    dock.setAttribute('data-glass','');
    dock.classList.add('rounded');
    dock.style.setProperty('max-height','100px');
    document.documentElement.style.setProperty('--tilo-shelf-stops','white, black');
    document.documentElement.style.setProperty('--tilo-glass','gray');
  })()`);
  await touch('touchStart',start);
  await touch('touchMove',{x:360,y:270});
  await tab.waitFor("!!document.querySelector('.w-edge-preview .w-edge-more')");
  assert.ok(await tab.evaluate(`(() => {
    const strip = document.querySelector('.w-edge-preview[data-edge="trailing"]');
    const icons = [...strip.querySelectorAll('.w-icon')];
    const total = icons.length + Number(strip.querySelector('.w-edge-more').textContent);
    const rect = strip.getBoundingClientRect();
    return total === 26 && icons.length > 1 && strip.scrollHeight <= strip.clientHeight &&
      icons.every(icon => {
        const r = icon.getBoundingClientRect();
        return r.height >= 24 && r.top >= rect.top && r.bottom <= rect.bottom;
      }) && getComputedStyle(strip).backgroundImage.includes('to right');
  })()`));
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-transparency',value:'reduce'}]});
  assert.equal(await tab.evaluate("getComputedStyle(document.querySelector('.w-edge-preview[data-edge=trailing]')).backgroundImage"),'none');
  await finishTouch('touchCancel');
  assert.deepEqual(await preview(), []);
  await touch('touchStart',start);
  await touch('touchMove',{x:360,y:270});
  await finishTouch('touchEnd');
  assert.deepEqual(await tab.evaluate('events.map(e=>[e.event,e.key,e.source,e.value])'),
    [['drop','trailing','handle',[46,90]]]);
  assert.deepEqual(await preview(), []);
  await tab.evaluate('pane.dispose()');
});

test('a channel title shares one draggable row with its menu and window controls', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = '<section class="w-window-frame" style="height:300px;flex:none">' +
    '<header class="w-window-bar" data-carries="channel"><span class="w-window-title">Design — Chat</span>' +
    '<div class="w-row"><button class="w-btn icon-only">−</button><button class="w-btn icon-only">×</button></div></header>' +
    '<div class="w-window-body"><div class="w-layer"><div class="w-nav-shell compact"><div class="w-nav-columns">' +
    '<main class="w-nav-main"><header class="w-nav-head"><div class="w-nav-head-lead">' +
    '<h1 class="w-nav-title">Design and engineering team announcements</h1></div>' +
    '<div class="w-nav-actions"><details class="w-overflow-menu"><summary class="w-btn icon-only">…</summary></details>' +
    '</div></header></main></div></div></div></div></section>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, css:${JSON.stringify(css)}, body:${JSON.stringify(body)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const failures = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',onReady}));
    const frame = pane.surface.querySelector('section');
    const failed = [];
    for (const leading of [true,false]) {
      frame.classList.toggle('controls-leading',leading);
      for (const width of [320,390,700]) {
        frame.style.width = width + 'px';
        const title = frame.querySelector('h1');
        const r = title.getBoundingClientRect();
        if (r.width < 60 || title.closest('[data-carries]')?.dataset.carries !== 'channel') failed.push('title');
        for (const el of frame.querySelectorAll('button,summary')) {
          const b = el.getBoundingClientRect();
          if (r.top >= b.bottom || r.bottom <= b.top || (r.right > b.left && r.left < b.right) ||
              !el.contains(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2))) failed.push([width,leading,el.textContent]);
        }
      }
    }
    pane.dispose();
    return failed;
  })()`);
  assert.deepEqual(failures,[]);
});

test('a short touch pane keeps the empty action and the focused entry in reach', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, '');
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const results = await tab.evaluate(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.append(style);
    document.body.innerHTML = '<div class="w-docked" style="width:320px;flex:none"><div class="w-docked-content">' +
      '<div class="w-col" style="flex:1"><div class="w-spacer"></div><div class="w-empty">' +
      '<div class="w-empty-icon"></div><div class="w-empty-title">No contacts yet</div>' +
      '<div class="w-empty-msg">Type a name below or import a vCard.</div>' +
      '<button class="w-btn primary">Import vCards…</button></div><div class="w-spacer"></div></div></div>' +
      '<div class="w-docked-foot"><input class="w-input entry" placeholder="Contact name"></div></div>';
    const pane = document.querySelector('.w-docked');
    const field = pane.querySelector('input');
    field.focus();
    return [510, 233, 510].map(height => {
      pane.style.height = height + 'px';
      const action = pane.querySelector('button').getBoundingClientRect();
      const area = pane.firstElementChild.getBoundingClientRect();
      const entry = field.getBoundingClientRect();
      return [pane.querySelector('.w-empty-icon').offsetHeight > 0,
        action.top >= area.top && action.bottom <= area.bottom && action.height >= 44,
        entry.height >= 44 && entry.bottom <= pane.getBoundingClientRect().bottom && document.activeElement === field];
    });
  })()`);
  assert.deepEqual(results, [[true,true,true],[false,true,true],[true,true,true]]);
});

test('a portrait stays through status changes and clears immediately on a failed replacement', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = '<span class="w-avatar" data-k="member" data-call data-status="online">' +
    '<img class="w-portrait" alt="" data-portrait="first">AL</span>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_media(handle, key) {
      if (handle !== 1 || key !== 'member') throw Error('wrong portrait');
      return Uint8Array.from(atob('R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=='), c => c.charCodeAt(0));
    }
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, css:${JSON.stringify(css)}, body:${JSON.stringify(body)}});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp, morphChildren} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/contacts',appId:'so.tilo.contacts',onReady}));
    window.face = pane.surface.querySelector('.w-avatar');
    window.photo = face.firstElementChild;
    window.paintFace = html => {
      const template = document.createElement('template');
      template.innerHTML = html;
      morphChildren(face.parentNode, template.content, null);
    };
  })()`);
  await tab.waitFor('photo.naturalWidth && photo.hasAttribute("data-ready")');
  assert.equal(await tab.evaluate(`(() => {
    for (const transition of photo.getAnimations()) transition.finish();
    return getComputedStyle(photo).opacity;
  })()`), '1');
  assert.equal(await tab.evaluate(`(() => {
    paintFace(${JSON.stringify(body.replace('online','away'))});
    return face.dataset.status === 'away' && face.firstElementChild === photo && photo.hasAttribute('data-ready');
  })()`), true);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.equal(await tab.evaluate("getComputedStyle(face,'::before').animationName"), 'none');
  await tab.evaluate(`paintFace(${JSON.stringify(body.replace('data-portrait="first"', 'src="data:image/png;base64,AA=="').replace('AL','EB'))})`);
  await tab.waitFor('face.firstElementChild.complete');
  assert.equal(await tab.evaluate(`!photo.isConnected && face.textContent === 'EB' &&
    getComputedStyle(face.firstElementChild).opacity === '0'`), true);
});

test('an overview shares its title row with window controls and leaves every action reachable', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const buttons = ['Close','Minimize','Maximize','Menu'].map(label =>
    '<button class="w-btn plain icon-only" aria-label="' + label + '"></button>').join('');
  const views = ['Home','Board','Threads'].map(label => '<button class="w-seg"><span>' + label + '</span></button>').join('');
  const body = '<section class="w-window-frame controls-leading" style="height:400px;width:320px;flex:none">' +
    '<header class="w-window-bar" data-carries="tasks"><div class="w-row" style="gap:6px">' + buttons +
    '</div><span class="w-window-title">Tasks</span></header><div class="w-window-body"><div class="w-layer">' +
    '<div class="w-nav-shell has-sidebar has-overview overview-only"><div class="w-nav-columns">' +
    '<div class="w-nav-sidebar"><div class="w-nav-pane-head">Tasks</div></div><div class="w-nav-overview">' +
    '<div class="w-nav-pane-head"><div class="w-nav-pane-title-wrap"><button class="w-btn icon-only w-sidebar-toggle"></button>' +
    '<span class="w-nav-pane-title">Today</span><span class="w-badge">11</span></div><div class="w-nav-pane-actions">' +
    '<button class="w-btn primary"><svg class="tilo-glyph"></svg><span>New task</span></button>' +
    '<div class="w-seg-group w-view-tabs">' + views + '</div><button class="w-btn icon-only">⌕</button>' +
    '<details class="w-overflow-menu"><summary class="w-btn icon-only">…</summary></details>' +
    '</div></div></div></div></div></div></div></section>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, css:${JSON.stringify(css)}, body:${JSON.stringify(body)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1024,height:720,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const failures = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',onReady}));
    const frame = pane.surface.querySelector('section');
    const label = frame.querySelector('.w-nav-pane-title');
    const bar = frame.querySelector('header');
    const controls = [...frame.querySelectorAll('button,summary')];
    const failed = [];
    for (const leading of [true,false]) {
      frame.classList.toggle('controls-leading',leading);
      for (const width of [320,390,528,700,920]) {
        frame.style.width = width + 'px';
        const r = label.getBoundingClientRect();
        const top = bar.getBoundingClientRect();
        if (r.top < top.top || r.bottom > top.bottom || label.scrollWidth > label.clientWidth ||
            label.closest('[data-carries]')?.dataset.carries !== 'tasks') failed.push([leading,width,'title']);
        for (const b of controls) {
          const box = b.getBoundingClientRect();
          if (!box.width || !b.contains(document.elementFromPoint(box.x+box.width/2,box.y+box.height/2))) {
            failed.push([leading,width,b.getAttribute('aria-label') || b.textContent]);
          }
        }
      }
    }
    return failed;
  })()`);
  assert.deepEqual(failures,[]);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:false});
  const desktop = await tab.evaluate(`(() => {
    const frame = pane.surface.querySelector('section');
    const header = frame.querySelector('.w-nav-overview .w-nav-pane-head');
    const tabs = header.querySelector('.w-view-tabs');
    const bar = frame.querySelector('header');
    const lights = [...bar.querySelectorAll('button')].slice(0,3);
    const label = header.querySelector('.w-nav-pane-title');
    // The lights need less room than regular window buttons. At compact
    // widths that extra space used to put the tabs on top of the title.
    return [[true,320],[true,379],[false,320],[false,379],[true,528],[false,580],
      [true,769],[true,900],[false,900]].map(([leading,width])=>{
      frame.classList.toggle('controls-leading',leading);
      lights.forEach((el,i)=>{
        el.classList.toggle('window-light',leading);
        el.classList.toggle(['close','minimize','zoom'][i],leading);
      });
      frame.style.width = width+'px';
      const visible = [...frame.querySelectorAll('button,summary')].every(el=>{
        const r = el.getBoundingClientRect();
        return r.width && el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
      });
      const title = label.getBoundingClientRect();
      const row = bar.getBoundingClientRect();
      const firstLine = title.top >= row.top && title.bottom <= row.bottom &&
        label.clientWidth > 0 && label.scrollWidth <= label.clientWidth;
      const rowsFit = width < 380 ? tabs.getBoundingClientRect().top >= row.bottom :
        header.offsetHeight === bar.offsetHeight;
      return [firstLine, rowsFit, tabs.clientWidth===tabs.scrollWidth,
        visible, header.scrollWidth===header.clientWidth];
    });
  })()`);
  assert.deepEqual(desktop,Array(9).fill([true,true,true,true,true]));
});

test('keyboard focus reveals only the active pane scrollbar without shifting its contents', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, 'export default function init() {}');
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-root" style="--tilo-text-dim:#456;--tilo-fade:1s">' +
      '<div class="w-row" style="margin:60px;height:150px">' +
      '<div class="w-nav-pane-body" style="height:100%"><button>Today</button><div style="flex:none;height:600px"></div></div>'.repeat(2) +
      '</div></div>';
    window.panes = [...document.querySelectorAll('.w-nav-pane-body')];
    window.ink = el => getComputedStyle(el).scrollbarColor;
    window.widths = () => panes.map(el => el.clientWidth);
    window.idle = ink(panes[0]);
    window.before = widths();
  })()`);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
  assert.ok(await tab.evaluate(`(async () => {
    const [first, other] = panes;
    ink(first);
    const fade = first.getAnimations().find(a => a.transitionProperty === 'scrollbar-color');
    if (!fade) return false;
    fade.finish();
    return first.contains(document.activeElement) && ink(first) !== idle && ink(other) === idle &&
      widths().every((w,i) => w === before[i] && w > 0);
  })()`));
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.ok(await tab.evaluate(`(() => {
    panes[1].querySelector('button').focus();
    return ink(panes[0]) === idle && ink(panes[1]) !== idle &&
      panes.every(p => !p.getAnimations().some(a => a.transitionProperty === 'scrollbar-color'));
  })()`));
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-contrast',value:'more'}]});
  assert.ok(await tab.evaluate("panes.every(p => ink(p) === 'auto' && getComputedStyle(p).scrollbarWidth === 'auto')"));
});

test('switching resource views keeps the header, replaces the editor and restores each scroll position', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    function show(active, record='flat') {
      const tabs = ['List','Board'].map((name,i) =>
        '<button class="w-seg'+(active===i?' active':'')+'" role="tab" data-a="fire" data-ev="change" '+
        'data-k="views" data-val="'+i+'">'+name+'</button>').join('');
      const content = active ? '<div class="w-scroll across fill"><div class="w-board">'+
        '<div style="flex:none;width:2200px"></div></div></div>' :
        '<div class="w-docked"><div class="w-docked-content"><textarea data-k="draft"></textarea>'+
        '<div style="flex:none;height:1600px"></div></div></div>';
      return '<div class="w-nav-shell has-overview"><div class="w-nav-columns">'+
        '<section class="w-nav-overview"><div class="w-nav-pane-head"><div class="w-nav-pane-title-wrap">'+
        '<span class="w-nav-pane-title">Project</span></div></div><div class="w-vlist" data-opens-item></div></section>'+
        '<main class="w-nav-main"><header class="w-nav-head"><div class="w-nav-head-lead">'+
        '<button class="w-list-back">Back</button><h1 class="w-nav-title">Project</h1></div></header>'+
        '<div class="w-nav-content" data-kind="document"><div class="w-nav-shell" data-k="source'+active+'" data-record="'+record+'">'+
        '<div class="w-nav-columns"><main class="w-nav-main"><header class="w-nav-head"><div class="w-nav-head-lead">'+
        '<button data-a="back">Back</button><h1 class="w-nav-title">Project</h1></div><div class="w-nav-actions">'+
        '<button class="w-btn primary">New task</button><div class="w-view-tabs w-seg-group" role="tablist" data-k="'+record+
        '~views" data-record="'+record+'">'+tabs+'</div>'+(active?'':'<button data-a="search">Search</button>')+
        '</div></header><div class="w-nav-content" data-kind="'+(active?'page':'list')+'">'+content+
        '</div></main></div></div></div></main></div></div>';
    }
    export function web_open_app() {
      window.show = show;
      return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},body:show(0)});
    }
    export function web_set_reading(_,key,body){return JSON.stringify({ok:true,body})}
    export function web_act(_,raw){return JSON.stringify({ok:true,body:show(Number(JSON.parse(raw).value))})}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1200,height:640,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,
      appDir:'apps/tl/tasks',appId:'so.tilo.tasks',onReady}));
    window.find = selector => app.surface.querySelector(selector);
    window.step = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
    window.tabs = [...app.surface.querySelectorAll('.w-seg')];
    tabs[0].focus();
  })()`);
  for (const reduced of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:reduced?'reduce':'no-preference'}]});
    const result = await tab.evaluate(`(()=>{
      const positions = () => [...tabs,find('.primary')].map(b=>b.getBoundingClientRect().x);
      const start = positions();
      const old = find('textarea');
      find('.w-docked-content').scrollTop=190;
      step('ArrowRight');
      const board = find('.w-board');
      const fixed = positions().every((x,i)=>Math.abs(x-start[i])<1);
      const focused = tabs[1]===document.activeElement && !old.isConnected;
      const motion = board.closest('.w-nav-content').getAnimations().length;
      board.scrollLeft=420;
      step('ArrowLeft');
      const returned = find('.w-docked-content').scrollTop===190 && tabs[0]===document.activeElement;
      step('ArrowRight');
      const restored = find('.w-board').scrollLeft===420;
      step('ArrowLeft');
      return {fixed,focused,motion,returned,restored};
    })()`);
    assert.deepEqual(result,{fixed:true,focused:true,motion:reduced?0:1,returned:true,restored:true});
  }
  assert.equal(await tab.evaluate(`(()=>{
    app.setReading('project',show(1,'other'));
    return !tabs[0].isConnected && find('.w-board').scrollLeft===0;
  })()`),true);
  await tab.evaluate('app.dispose()');
});

test('settings rows keep choices and actions in the pane as it narrows', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const page = document.body.appendChild(document.createElement('div'));
    page.className = 'w-nav-content';
    page.innerHTML = '<div class="w-page"><section class="w-section"><div class="w-section-body"></div></section></div>';
    const section = page.querySelector('.w-section-body');
    const row = (title, content, icon = '') => '<div class="w-list-row">' + icon +
      '<div class="w-row-main"><span class="w-row-title">' + title +
      '</span></div><div class="w-row-trail">' + content + '</div></div>';
    section.innerHTML = row('Compose key', '<div class="w-seg-group w-toggle-group">' +
      ['None','Right Alt','Menu','Caps Lock','Right Super','Left Super'].map(label =>
        '<button class="w-seg">' + label + '</button>').join('') + '</div>') +
      row('English', '<div class="w-row" style="flex-wrap:wrap;gap:6px">' +
        ['Type with it','Earlier','Later','Remove'].map(label =>
          '<button class="w-btn">' + label + '</button>').join('') + '</div>', '<span class="w-row-icon"></span>');
    const measure = width => {
      section.style.width = width + 'px';
      const box = el => el.getBoundingClientRect();
      const group = box(section.querySelector('.w-toggle-group'));
      const title = box(section.querySelector('.w-row-title'));
      const rows = new Map();
      for (const choice of section.querySelectorAll('.w-seg')) {
        const top = box(choice).top;
        rows.set(top, (rows.get(top) ?? 0) + 1);
      }
      return {
        visible: [...section.querySelectorAll('button,.w-row-title')].every(el =>
          box(el).left >= box(section).left && box(el).right <= box(section).right && el.scrollWidth <= el.clientWidth + 1),
        stacked: group.top >= title.bottom,
        choices: [...rows.values()],
      };
    };
    return [measure(840), measure(420), measure(254)];
  })()`);
  assert.deepEqual(result, [
    {visible: true, stacked: false, choices: [6]},
    {visible: true, stacked: true, choices: [3, 3]},
    {visible: true, stacked: true, choices: [2, 2, 2]},
  ]);
});

test('captioned settings keep focus and animate when another setting appears above', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const field = (name, active) => '<div class="w-seg-field fill"><span class="w-text role-caption secondary">' + name +
      '</span><div class="w-seg-group w-toggle-group fill" role="radiogroup" data-k="' + name + '">' +
      ['Floating','Full'].map((label,i) => '<button class="w-seg' + (i === active ? ' active' : '') +
        '" role="radio" data-k="' + name + '" data-val="' + i + '">' + label + '</button>').join('') + '</div></div>';
    const panel = document.body.appendChild(document.createElement('div'));
    panel.style.width = '232px';
    panel.innerHTML = field('Dock fit', 0);
    const full = panel.querySelector('button:last-child');
    full.focus();
    const next = document.createElement('div');
    next.innerHTML = field('Bar fit', 0) + field('Dock fit', 1);
    morphChildren(panel, next, full);
    const group = full.parentElement;
    const caption = group.closest('.w-seg-field').querySelector('.role-caption');
    return [document.activeElement === full, caption.textContent,
      caption.getBoundingClientRect().bottom < group.getBoundingClientRect().top,
      panel.scrollWidth === panel.clientWidth,
      full.getAnimations({subtree:true}).some(a => a.effect.pseudoElement === '::before')];
  })()`);
  assert.deepEqual(result, [true, 'Dock fit', true, true, true]);
});

test('view tabs keep focus and reverse the moving highlight without shifting the buttons', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    function page(active) {
      const options = ['Home','Board','Unavailable','Threads'].map((title, index) =>
        '<button role="tab" class="w-seg' + (active === index ? ' active' : '') +
        '" aria-selected="' + (active === index) + '" data-k="views" data-val="' + index +
        '" data-a="fire" data-ev="change"' + (index === 2 ? ' disabled' : '') + '>' + title + '</button>');
      return JSON.stringify({ok:true, handle:1, css:${JSON.stringify(css)},
        body:'<div role="tablist" class="w-seg-group w-view-tabs" data-k="views">' + options.join('') + '</div>'});
    }
    export function web_open_app() { window.sent = []; return page(0); }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      sent.push([cmd.key,cmd.event,cmd.value]);
      return page(Number(cmd.value));
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/tasks',appId:'so.tilo.tasks',onReady}));
    window.buttons = [...pane.surface.querySelectorAll('button')];
    window.press = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown',
      {key,bubbles:true,cancelable:true}));
    window.highlight = button => button.getAnimations({subtree:true}).find(a => a.effect.pseudoElement === '::before');
    buttons[0].focus();
  })()`);
  const moved = await tab.evaluate(`(() => {
    const positions = () => buttons.map(b => [b.offsetLeft,b.offsetWidth]);
    const pose = b => b.offsetLeft + new DOMMatrix(getComputedStyle(b,'::before').transform).m41;
    const initial = JSON.stringify(positions());
    press('ArrowRight');
    const first = highlight(buttons[1]);
    first.pause();
    first.currentTime = 40;
    const mid = pose(buttons[1]);
    press('ArrowLeft');
    const back = highlight(buttons[0]);
    back.pause();
    back.currentTime = 0;
    const continuous = Math.abs(mid - pose(buttons[0])) < .1;
    back.finish();
    return [continuous, first.playState, mid > buttons[0].offsetLeft && mid < buttons[1].offsetLeft,
      JSON.stringify(positions()) === initial, buttons[0] === document.activeElement];
  })()`);
  assert.deepEqual(moved,[true,'idle',true,true,true]);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.deepEqual(await tab.evaluate(`(() => {
    pane.surface.dir = 'rtl';
    press('ArrowRight');
    const still = !highlight(buttons[3]) && document.activeElement === buttons[3];
    press('ArrowRight');
    return [still, document.activeElement === buttons[1], buttons.filter(b => !b.disabled && !b.tabIndex).length, sent];
  })()`), [true,true,1,['1','0','3','1'].map(value => ['views','change',value])]);
});

test('window controls share a reveal within one window and remain legible on touch', async t => {
  const tab = await fixture(t, null, {}, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-reduced-motion', value: 'reduce'}]});
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const bar = '<header class="w-window-bar"><div class="w-row" style="gap:6px">' +
      ['close','minimize','zoom'].map(name => '<button class="w-btn plain icon-only window-light ' + name +
        '" aria-label="' + name + '"><svg class="tilo-glyph"></svg></button>').join('') +
      '<button>Menu</button></div></header>';
    document.body.style.cssText = '--tilo-ground:white;--tilo-text-dim:#666;' +
      '--tilo-window-close:red;--tilo-window-minimize:orange;--tilo-window-zoom:green;';
    const frame = state => '<div class="w-window-frame controls-leading ' + state + '">' + bar + '</div>';
    document.body.innerHTML = frame('') + frame('focused');
    window.lights = [...document.querySelectorAll('.window-light')];
    window.colors = () => lights.map(b => getComputedStyle(b.firstChild).backgroundColor);
    window.visible = () => lights.map(b => getComputedStyle(b.firstChild).color !== 'rgba(0, 0, 0, 0)');
    window.roundFaces = () => lights.every(b => {
      const r = b.firstChild.getBoundingClientRect();
      return r.width > 0 && r.width === r.height;
    });
  })()`);
  const group = [true, true, true, false, false, false];
  assert.deepEqual(await tab.evaluate('visible()'), group.map(() => false));
  const resting = await tab.evaluate('colors()');
  assert.equal(new Set(resting.slice(0, 3)).size, 1);
  assert.equal(new Set(resting.slice(3)).size, 3);
  const revealed = [...resting.slice(3), ...resting.slice(3)];
  const point = await tab.evaluate(`(() => {
    const r = lights[1].getBoundingClientRect();
    return {x: r.left + 1, y: r.top + r.height / 2};
  })()`);
  await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved', ...point});
  assert.deepEqual(await tab.evaluate('visible()'), group);
  assert.deepEqual(await tab.evaluate('colors()'), revealed);
  assert.ok(await tab.evaluate('roundFaces() && lights[0].getBoundingClientRect().right === lights[1].getBoundingClientRect().left'));
  assert.equal(await tab.evaluate('getComputedStyle(lights[1].firstChild).scale'), 'none');
  await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 1, y: 1});
  await tab.send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Tab', code: 'Tab', windowsVirtualKeyCode: 9});
  assert.deepEqual(await tab.evaluate('visible()'), group);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled: true});
  await tab.waitFor('matchMedia("(pointer: coarse)").matches');
  await tab.evaluate('document.activeElement.blur()');
  assert.deepEqual(await tab.evaluate('colors()'), revealed);
  assert.ok(await tab.evaluate(`roundFaces() && visible().every(Boolean) && lights.every(b => {
    const r = b.getBoundingClientRect();
    return r.width >= 44 && r.height >= 44;
  })`));
});

test('removing a board card leaves surviving rows attached and reconciles live checkboxes', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const body = document.body.appendChild(document.createElement('div'));
    function show(keys) {
      const next = document.createElement('div');
      next.innerHTML = keys.map(k=>'<div class="w-board-card" data-k="'+k+'">'+
        (k==='edit' ? '<input value="Title">' :
          '<input type="checkbox" class="w-row-check" '+(k==='done'?'checked':'')+'>')+'</div>').join('');
      morphChildren(body,next,document.activeElement,false);
    }
    show(['gone','edit','open','done']);
    const [,editor,open,done] = body.querySelectorAll('input');
    editor.focus();
    editor.value='New draft';
    editor.setSelectionRange(2,5);
    // The browser toggled both controls but the app refused those changes.
    open.checked=true;
    done.checked=false;
    const observer=new MutationObserver(()=>{});
    observer.observe(body,{childList:true});
    show(['edit','open','done']);
    const removed=observer.takeRecords().flatMap(change=>Array.from(change.removedNodes,n=>n.dataset.k));
    observer.disconnect();
    return {removed,focus:document.activeElement===editor,draft:editor.value,
      selection:[editor.selectionStart,editor.selectionEnd],checked:[open.checked,done.checked]};
  })()`);
  assert.deepEqual(result,{removed:['gone'],focus:true,draft:'New draft',selection:[2,5],checked:[false,true]});
});

test('boards reveal more columns and let people browse past empty lanes without moving cards', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const column = (name,count) => '<section class="w-board-col"><header class="w-board-col-head"><span>'+name+'</span></header>'+
    '<div class="w-board-col-body">'+Array.from({length:count},(_,i)=>
      '<div role="button" tabindex="0" class="w-board-card" style="flex:none;height:60px">'+name+i+'</div>').join('')+'</div></section>';
  const body = '<div class="w-scroll across" style="width:100%"><div class="w-board" style="height:300px">'+
    column('Plan',2)+column('Next',2)+column('Review',0)+column('Done',14)+'</div></div>';
  const tab = await fixture(t,`
    export default function init() {window.actions=[]}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)},css:${JSON.stringify(css)}})}
    export function web_act(_,raw){actions.push(raw);return '{"ok":true}'}
    export function web_close_app(){}
  `);
  const resize = width => tab.send('Emulation.setDeviceMetricsOverride',{width,height:480,deviceScaleFactor:1,mobile:false});
  await resize(320);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',appId:'so.tilo.tasks',onReady}));
    window.board=document.querySelector('.w-board');
    window.lanes=[...board.children];
    window.rect=el=>el.getBoundingClientRect();
    window.first=lanes[0].querySelector('.w-board-card');
    window.wheel=(target,deltaY,deltaX=0)=>!target.dispatchEvent(new WheelEvent('wheel',{bubbles:true,cancelable:true,deltaY,deltaX}));
  })()`);
  for (const [width,n] of [[320,1],[390,1],[600,2],[820,3]]) {
    await resize(width);
    assert.ok(await tab.evaluate(`rect(board).right-rect(lanes[${n}]).left>=32 &&
      rect(lanes[${n-1}]).right<rect(board).right`),'Preview at '+width);
  }
  await resize(390);
  // Compositor scrolling does not produce DOM mutations.
  const afterScroll = condition => tab.evaluate(`(async()=>{
    for (let frame=0; frame<120; ++frame) {
      await new Promise(requestAnimationFrame);
      if (${condition}) return true;
    }
    throw Error('Board stopped at '+board.scrollLeft);
  })()`);
  assert.deepEqual(await tab.evaluate(`[wheel(first,-100),wheel(first,100,60),wheel(first,100),wheel(first,100),wheel(first,-100)]`),
    [false,false,true,true,true]);
  await afterScroll('Math.abs(rect(lanes[1]).left-rect(board).left-16)<1');
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  for (const rtl of [false,true]) {
    const result = await tab.evaluate(`(()=>{
      board.dir=${rtl}?'rtl':'ltr';
      board.scrollLeft=0;
      first.focus({preventScroll:true});
      const right=${rtl}?'ArrowLeft':'ArrowRight';
      const step=key=>{
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
        const box=rect(document.activeElement);
        if(box.left<rect(board).left || box.right>rect(board).right)throw Error('Focus outside board');
        return document.activeElement.textContent;
      };
      const path=[step('ArrowDown'),step(right),step(right),step(right)];
      const long=lanes[3].querySelector('.w-board-col-body');
      return [path,wheel(long.firstElementChild,-100),step(${rtl}?'ArrowRight':'ArrowLeft'),actions];
    })()`);
    assert.deepEqual(result,[['Plan1','Next1','Review','Done0'],false,'Review',[]]);
  }
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate("board.dir='ltr';board.scrollLeft=0;true");
  const touch = (type,x) => tab.send('Input.dispatchTouchEvent',{type,touchPoints:x?[{x,y:80}]:[]});
  await touch('touchStart',300);
  for (const x of [260,190,120,50]) await touch('touchMove',x);
  await touch('touchEnd');
  await afterScroll('board.scrollLeft>120');
  assert.deepEqual(await tab.evaluate('actions'),[]);
  await tab.evaluate('app.dispose()');
});

test('board cards keep long titles, dates and priority clear of the touch grip', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, 'export default function init() {}');
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(()=>{
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)} +
      '*{box-sizing:border-box} body{--tilo-text:#111;--tilo-text-dim:#555;--tilo-danger:#b00}';
    document.body.innerHTML='<div class="w-board"><section data-board-drop><div class="w-board-card" data-board-move>' +
      '<div class="w-list-row"><label class="w-row-check-target"><input class="w-row-check" type="checkbox"></label>'+
      '<div class="w-row-main"><div class="w-row-title-line"><span class="w-row-title">' +
      'Plan the move and confirm the delivery address '.repeat(6)+'</span></div></div>'+
      '<span class="w-row-meta tone-danger">Überfällig seit 29. September 2025</span>'+
      '<span class="w-row-icon">⚑</span><span class="w-row-val">#124</span></div>'+
      '<span class="w-board-handle"></span></div></section></div>';
  })()`);
  for (const width of [216,310]) {
    const result = await tab.evaluate(`(()=>{
      const card=document.querySelector('.w-board-card');
      card.style.width='${width}px';
      card.querySelector('.w-row-val').textContent='#123456 · 4 of 18';
      const rect=cls=>card.querySelector('.w-'+cls).getBoundingClientRect();
      const title=rect('row-title'), date=rect('row-meta'), flag=rect('row-icon'),
        ref=rect('row-val'), grip=rect('board-handle'), check=rect('row-check-target');
      return [title.height===60, title.x===date.x, date.top>=title.bottom,
        date.right<=flag.left,flag.right<=ref.left,ref.right<=grip.left,
        grip.width>=44,check.width>=44,card.scrollWidth<=card.clientWidth];
    })()`);
    assert.deepEqual(result,Array(9).fill(true));
  }
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.equal(await tab.evaluate(`(()=>{
    document.querySelector('.w-row-check').click();
    const title=document.querySelector('.w-row-title'), style=getComputedStyle(title);
    return style.textDecorationLine==='line-through' && style.textDecorationColor===style.color &&
      title.getAnimations().length===0;
  })()`),true);
});

test('board moves keep the source in place until release and respect touch, Escape and keyboard control', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const card = key => '<div class="w-list-item w-board-card" data-board-move data-k="'+key+'" data-row="'+key+
    '" role="button" tabindex="0" data-a="fire" data-ev="activate" style="padding:16px">'+key+
    '<span class="w-board-handle" aria-hidden="true"></span></div>';
  const column = (name,items) => '<section class="w-board-col" data-board-drop data-k="'+name+'">' +
    '<header class="w-board-col-head"><span>'+name+'</span></header><div class="w-board-col-body">'+
    items.map(card).join('')+'</div></section>';
  const board = (next,active,done) => '<div class="w-board" data-k="project" style="height:360px">'+
    column('Next',next)+column('Active',active)+column('Done',done)+'</div>';
  const tab = await fixture(t,`
    export default function init(){}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(board(['Read','Write'],['Review'],[]))}})}
    const replies = ${JSON.stringify([
      board(['Write'],['Read','Review'],[]),
      board(['Write'],['Review','Read'],[]),
      board([],['Review','Read'],['Write']),
    ])};
    export function web_act(_,raw){
      window.calls.push(JSON.parse(raw));
      return JSON.stringify({ok:true,body:replies.shift()});
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:960,height:480,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    window.calls=[];
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{}}},onReady}));
    await new Promise(requestAnimationFrame);
    window.addEventListener('pointerup',()=>{
      for (const a of document.getAnimations()) if (a.id==='card-settle') {
        a.pause(); a.currentTime=20;
      }
    });
    window.point=(selector,y=.5)=>{
      const r=document.querySelector(selector).getBoundingClientRect();
      return {x:r.x+r.width/2,y:r.y+y*r.height};
    };
  })()`);
  const mouse = (type,p) => tab.send('Input.dispatchMouseEvent',{type,button:'left',
    buttons:type==='mouseReleased'?0:1,clickCount:1,...p});
  const from = await tab.evaluate("point('[data-k=Read]')");
  const to = await tab.evaluate("point('[data-k=Review]',.2)");
  for (const cancel of [true,false]) {
    await mouse('mouseMoved',from);
    await mouse('mousePressed',from);
    await mouse('mouseMoved',to);
    await tab.waitFor("!!document.querySelector('[data-k=Active][data-receiving]')");
    assert.equal(await tab.evaluate("document.querySelector('[data-ghost]').textContent"),'Read');
    assert.equal(await tab.evaluate("document.querySelector('[data-picked]').closest('section').dataset.k"),'Next');
    assert.equal(await tab.evaluate(`(()=>{
      const lane=document.querySelector('[data-receiving]'), held=document.querySelector('[data-ghost]');
      return Number(getComputedStyle(lane,'::before').zIndex)<Number(getComputedStyle(held).zIndex);
    })()`),true);
    if (cancel) {
      await tab.evaluate(`(()=>{
        const lane=document.querySelector('[data-k=Active]');
        window.markerChanges=new MutationObserver(records=>window.changes+=records.length);
        window.changes=0;
        markerChanges.observe(lane,{attributes:true});
      })()`);
      await mouse('mouseMoved',{x:to.x+4,y:to.y});
      await tab.evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
      assert.equal(await tab.evaluate('markerChanges.disconnect();changes'),0);
    }
    if (cancel) await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape'});
    await mouse('mouseReleased',to);
    assert.equal(await tab.evaluate("!!document.querySelector('[data-ghost],[data-picked],[data-receiving]')"),false);
    assert.deepEqual(await tab.evaluate('calls.splice(0)'),cancel ? [] :
      [{kind:'fire',event:'drop',board:'project',key:'Active',source:'Read',slot:'Review'}]);
  }
  // Stop at an early frame. The last source row still paints below its
  // shortened list, and the lifted row stays in front as the gap opens.
  assert.deepEqual(await tab.evaluate(`(()=>{
    const get = key=>document.querySelector('[data-k="'+key+'"]');
    const read = get('Read'), write = get('Write'), review = get('Review');
    const moves = el=>parseFloat(getComputedStyle(el).translate.split(' ')[1]);
    read.focus();
    return [moves(write)>0,moves(review)<0,getComputedStyle(write.parentElement).overflowY,
      Number(getComputedStyle(read).zIndex)>0];
  })()`),[true,true,'visible',true]);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'ArrowDown',modifiers:1});
  assert.deepEqual(await tab.evaluate('calls.splice(0)'),
    [{kind:'fire',event:'drop',board:'project',key:'Active',source:'Read',slot:''}]);
  assert.equal(await tab.evaluate('document.activeElement.dataset.k'),'Read');
  await tab.evaluate("document.getAnimations().filter(a=>a.id==='card-settle').forEach(a=>a.finish())");
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const touch = (type,p) => tab.send('Input.dispatchTouchEvent',{type,touchPoints:p?[p]:[]});
  const handle = await tab.evaluate("point('[data-k=Write] .w-board-handle')");
  const empty = await tab.evaluate("point('[data-k=Done]')");
  await touch('touchStart',handle);
  await touch('touchMove',empty);
  await tab.waitFor("!!document.querySelector('[data-k=Done][data-receiving]')");
  assert.equal(await tab.evaluate("document.querySelector('[data-ghost]').getAnimations().length"),0);
  await touch('touchEnd');
  assert.deepEqual(await tab.evaluate('calls.splice(0)'),
    [{kind:'fire',event:'drop',board:'project',key:'Done',source:'Write',slot:''}]);
  assert.equal(await tab.evaluate("document.querySelector('[data-k=Done] .w-board-card').dataset.k"),'Write');
  assert.equal(await tab.evaluate("document.getAnimations().some(a=>a.id==='card-settle')"),false);
  await tab.evaluate('app.dispose()');
});

async function dockFixture(t, grip = '<div class="w-drawing" data-drag-start style="flex:none;width:16px;height:16px"></div>', options = {}) {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const run = vertical => '<div class="w-chrome-body rounded" data-edge="' + (vertical ? 'leading' : 'bottom') + '">' +
    '<div class="w-scroll strip' + (vertical ? '' : ' across') + '"><div class="w-drag-run">' +
    Array.from({length: 5}, (_, i) => '<div class="w-layer"><div class="w-magnify tiled' + (vertical ? ' vertical' : '') +
      '" style="--grow:0.6;--tile-0:skyblue;--tile-1:blue;--tile-2:navy"><button class="w-btn plain tile icon-only" aria-label="App ' + i + '" title="Launch" data-ev="press" data-k="app' + i +
      '">' + i + '</button></div><div class="w-row" data-at="' + (vertical ? 'leading' : 'bottom') +
      '" style="align-items:center;justify-content:center"><div class="w-drawing" data-reading aria-hidden="true" ' +
      'style="--reading-time:160ms;flex:none;' + (vertical ? 'width:6px;height:16px' : 'width:16px;height:6px') + '">' +
      '<svg class="w-drawing-svg" width="100%" height="100%"><rect data-idx="0" width="4" height="4" ' +
      (vertical ? 'x="1" y="6"' : 'x="6" y="1"') + ' rx="2"/></svg></div></div></div>').join('') +
    grip + '</div></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok: true, handle: 1, body: ${JSON.stringify(run(false) + run(true))}});
    }
    export function web_set_reading(handle, key, detail) {
      const result = JSON.parse(web_open_app());
      if (detail) result.body = result.body.replaceAll('aria-label="App 2" title="Launch"',
        'aria-label="App 2" aria-description="' + detail + '" title="' + detail + '"');
      return JSON.stringify(result);
    }
    export function web_act(handle, raw) {
      const command = JSON.parse(raw);
      if (command.event === 'hover') {
        (window.dockHovers ??= []).push(command.value);
        return web_open_app();
      }
      if (command.key === 'size') {
        (window.gripEvents ??= []).push(command.event);
        const result = JSON.parse(web_open_app());
        if (command.event === 'drag_start' || command.event === 'drag') {
          result.body = result.body.replace('Resize dock', command.event === 'drag_start' ? '125%' : '175%');
        }
        return JSON.stringify(result);
      }
      (window.dockClicks ??= []).push(command.key);
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `, {}, options);
  // The vertical lane below the horizontal one needs room to grow at
  // both ends, including on a headless browser with a short default page.
  await tab.send('Emulation.setDeviceMetricsOverride', {width:800,height:640,deviceScaleFactor:1,mobile:false});
  await tab.evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))");
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const style = document.createElement('style');
    // Leave room above the bottom shelf for a fully lifted icon and its label.
    style.textContent = ${JSON.stringify(css)} + '.w-chrome-body {width:max-content;margin:36px}' +
      '.w-chrome-body[data-edge=bottom] {margin-top:96px}';
    document.head.appendChild(style);
    await new Promise(onReady => {
      window.pane = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/shell', appId: 'so.tilo.shell',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    window.sizes = vertical => [...document.querySelectorAll('.w-drag-run')[+vertical].querySelectorAll('.w-magnify')]
      .map(el => el.getBoundingClientRect()[vertical ? 'height' : 'width']);
  })()`);
  return tab;
}

const settledDock = (tab, vertical) => tab.evaluate(`(async () => {
  // The entire shelf moves together, independent of CSS transitions.
  let last, stable = 0;
  for (let i = 0; i < 90; i++) {
    await new Promise(requestAnimationFrame);
    const current = sizes(${vertical});
    stable = last && current.every((width, j) => width === last[j]) ? stable + 1 : 0;
    if (stable >= 3) return current;
    last = current;
  }
  throw Error('dock did not settle');
})()`);

test('a fixed taskbar keeps counters inside the band and touch targets clear of the running mark', async t => {
  const tab = await dockFixture(t);
  await tab.evaluate(`(() => {
    const body = document.querySelector('.w-chrome-body');
    body.classList.remove('rounded');
    body.setAttribute('data-reserve', '');
    const tray = document.createElement('button');
    tray.className = 'w-btn plain small';
    tray.textContent = '4:28 PM';
    const status = document.createElement('div');
    status.className = 'w-row';
    status.style.justifyContent = 'end';
    status.append(tray);
    body.append(status);
    body.style.width = '240px';
    body.style.display = 'flex';
    body.style.alignItems = 'center';
    for (const tile of body.querySelectorAll('.w-magnify')) {
      tile.setAttribute('data-fixed', '');
      tile.style.setProperty('--grow', 0);
      tile.querySelector('button').classList.add('large');
    }
    const face = body.querySelector('.w-magnify');
    const button = face.querySelector('button');
    const count = document.createElement('span');
    count.className = 'w-badge tone-accent';
    count.textContent = '12';
    button.append(count);
    const mark = face.parentElement.querySelector('[data-at]');
    const box = el => el.getBoundingClientRect();
    window.measureBand = edge => {
      body.dataset.edge = mark.dataset.at = edge;
      const dot = box(mark.querySelector('rect'));
      const lane = body.querySelector('.w-scroll');
      if (lane.scrollWidth <= lane.clientWidth || box(lane).right > box(tray).left) {
        throw Error('The tray covered an app instead of leaving a scrolling lane');
      }
      return {pitch:box(face).width, inside:box(count).top >= box(body).top + 3 &&
        box(count).bottom <= box(body).bottom - 3, clear:edge === 'top' ?
          dot.bottom <= box(button).top : dot.top >= box(button).bottom,
        touch:Math.min(box(button).width, box(button).height, box(tray).height)};
    };
  })()`);
  const pitch = await tab.evaluate("measureBand('bottom').pitch");
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.waitFor('matchMedia("(pointer: coarse)").matches');
  for (const edge of ['bottom', 'top']) {
    const band = await tab.evaluate(`measureBand('${edge}')`);
    assert.equal(band.pitch, pitch);
    assert.ok(band.inside && band.clear && band.touch >= 44, JSON.stringify(band));
  }
});

test('plain and compact dock badges never shift neighbouring shortcuts or collapse a dot', async t => {
  const tab = await dockFixture(t);
  const results = await tab.evaluate(`(async()=>{
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const docks = [...document.querySelectorAll('.w-drag-run')];
    const results = [];
    for (const run of docks) {
      const [slot, next] = run.querySelectorAll('.w-magnify');
      slot.classList.remove('tiled');
      const button = slot.querySelector('button');
      button.classList.remove('tile');
      button.classList.add('small');
      const pos = () => [button, next].flatMap(el=>{
        const b=el.getBoundingClientRect();
        return [b.x,b.y,b.width,b.height];
      }).join();
      const rest=pos();
      const patch=(value,attention=false)=>{
        const copy=slot.cloneNode(true);
        const face=copy.querySelector('button');
        face.dataset.unread=value;
        face.toggleAttribute('data-attention',attention);
        face.innerHTML='M<span class="'+(value==='dot'?'w-dot':'w-badge')+'">'+(value==='dot'?'':'99+')+'</span>';
        morphChildren(slot,copy,document.activeElement,false);
        return button.lastElementChild;
      };
      const dot=patch('dot');
      const r=dot.getBoundingClientRect();
      const round=pos()===rest && r.width===r.height && r.width>=8;
      const count=patch('120');
      await Promise.all(count.getAnimations().map(a=>a.finished));
      const alert=patch('120',true);
      const motion=alert.getAnimations().filter(a=>a.constructor===Animation);
      results.push([round,pos()===rest,alert===count,motion.length]);
    }
    return results;
  })()`);
  assert.deepEqual(results,[[true,true,true,1],[true,true,true,1]]);
});

test('new dock mail pulses once on the held shortcut without moving its hit target', async t => {
  const tab = await dockFixture(t);
  const point = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const tile = document.querySelector('.w-magnify');
    tile.setAttribute('data-fixed','');
    window.mail = tile.querySelector('button');
    window.unread = count => {
      const next = tile.cloneNode(true);
      const face = next.querySelector('button');
      face.dataset.unread = count;
      face.setAttribute('aria-label', 'Mail, ' + count + ' new');
      face.innerHTML = '<span class="w-badge tone-accent">' + (count > 99 ? '99+' : count) + '</span>';
      morphChildren(tile, next, document.activeElement, false);
      return mail.querySelector('.w-badge');
    };
    window.pulses = badge => badge.getAnimations().filter(a => a.constructor === Animation);
    const first = unread(100);
    await Promise.all(first.getAnimations().map(a => a.finished));
    const r = mail.getBoundingClientRect();
    return {x:r.x+r.width/2, y:r.y+r.height/2};
  })()`);
  await tab.send('Input.dispatchMouseEvent',{type:'mousePressed',button:'left',buttons:1,clickCount:1,...point});
  const feedback = await tab.evaluate(`(async () => {
    const before = mail.getBoundingClientRect();
    const rest = mail.querySelector('.w-badge').getBoundingClientRect().width;
    const badge = unread(101);
    const pulse = pulses(badge)[0];
    pulse.pause();
    pulse.currentTime = pulse.effect.getTiming().duration / 2;
    const lifted = badge.getBoundingClientRect().width;
    const burst = unread(104) === badge && pulses(badge).length === 1;
    const still = mail.matches(':active') && mail.getBoundingClientRect().x === before.x &&
      mail.getBoundingClientRect().width === before.width;
    const read = unread(99);
    return [burst,still,read.textContent,lifted > rest,pulses(read).length];
  })()`);
  assert.deepEqual(feedback,[true,true,'99',true,0]);
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.waitFor("matchMedia('(prefers-reduced-motion: reduce)').matches && !pulses(mail.querySelector('.w-badge')).length", {timeout:3000});
  assert.equal(await tab.evaluate("pulses(unread(105)).length"),0);
  await tab.send('Input.dispatchMouseEvent',{type:'mouseReleased',button:'left',buttons:0,clickCount:1,...point});
});

test('dock marks stay outside the buttons and animate a change of focus in place', async t => {
  const tab = await dockFixture(t);
  const clearance = await tab.evaluate(`(() => {
    const gaps = [];
    for (const edge of ['bottom','top','leading','trailing']) {
      const side = edge === 'leading' || edge === 'trailing';
      const body = document.querySelectorAll('.w-chrome-body')[+side];
      body.dataset.edge = edge;
      const tile = body.querySelector('.w-magnify');
      const mark = tile.parentElement.querySelector('[data-at]');
      mark.dataset.at = edge;
      for (const tiled of [true, false]) {
        tile.classList.toggle('tiled', tiled);
        const icon = tile.querySelector('button').getBoundingClientRect();
        const dot = mark.querySelector('rect').getBoundingClientRect();
        gaps.push({bottom:dot.top-icon.bottom, top:icon.top-dot.bottom,
          leading:icon.left-dot.right, trailing:dot.left-icon.right}[edge]);
      }
    }
    return gaps;
  })()`);
  assert.ok(clearance.every(gap => gap >= 0), JSON.stringify(clearance));
  for (const reduce of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion', value:reduce ? 'reduce' : 'no-preference'},
    ]});
    const result = await tab.evaluate(`(async () => {
      const {morphChildren} = await import('/shell/tilolang-view.mjs');
      const drawing = document.querySelector('.w-drawing[data-reading]');
      const mark = drawing.querySelector('rect');
      const next = drawing.cloneNode(true);
      const shape = next.querySelector('rect');
      const before = mark.getBoundingClientRect().width;
      shape.setAttribute('x', ${reduce} ? 6 : 3);
      shape.setAttribute('width', ${reduce} ? 4 : 10);
      morphChildren(drawing, next);
      const motions = mark.getAnimations();
      for (const motion of motions) {
        motion.pause();
        motion.currentTime = motion.effect.getTiming().duration / 2;
      }
      const middle = mark.getBoundingClientRect().width;
      for (const motion of motions) motion.finish();
      return {before, middle, after:mark.getBoundingClientRect().width,
        retained:mark === drawing.querySelector('rect'), count:motions.length};
    })()`);
    assert.ok(result.retained);
    assert.equal(result.after, reduce ? 4 : 10);
    if (reduce) assert.equal(result.count, 0);
    else assert.ok(result.before < result.middle && result.middle < result.after, JSON.stringify(result));
  }
});

test('a pinned app opens and closes around the same point without moving its neighbours', async t => {
  const tab = await dockFixture(t);
  const samples = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const strip = document.querySelector('.w-drag-run');
    const drawing = strip.querySelector('.w-drawing[data-reading]');
    const mark = drawing.querySelector('rect');
    const positions = () => [...strip.querySelectorAll('button')].map(b => b.getBoundingClientRect().x);
    const before = positions();
    const centre = mark.getBoundingClientRect().x + 2;
    const samples = [];
    for (const open of [false, true, false]) {
      const next = drawing.cloneNode(true);
      const shape = next.querySelector('rect');
      for (const [key, value] of Object.entries(open
        ? {x:3,y:1.5,width:10,height:3,rx:1.5,fill:'royalblue'}
        : {x:8,y:3,width:0,height:0,rx:0,fill:'gray'})) shape.setAttribute(key, value);
      morphChildren(drawing, next);
      const motions = mark.getAnimations();
      for (const motion of motions) {
        motion.pause();
        motion.currentTime = motion.effect.getTiming().duration / 2;
      }
      const box = mark.getBoundingClientRect();
      const animated = motions.map(motion => motion.transitionProperty);
      for (const motion of motions) motion.finish();
      samples.push({before, after:positions(), open, animated, width:box.width,
        shift:box.x + box.width / 2 - centre, end:mark.getBoundingClientRect().width});
    }
    return samples;
  })()`);
  for (const sample of samples) {
    assert.deepEqual(sample.after, sample.before);
    assert.ok(sample.animated.includes('fill') && sample.animated.includes('width'));
    assert.ok(sample.width > 0 && sample.width < 10 && Math.abs(sample.shift) < 0.1, JSON.stringify(sample));
    assert.equal(sample.end, sample.open ? 10 : 0);
  }
});

test('dock lift and return ease into motion equally at 60 and 120 Hz', async t => {
  const tab = await dockFixture(t);
  const samples = await tab.evaluate(`(() => {
    const lane = document.querySelector('.w-drag-run');
    lane.style.setProperty('--tilo-fade','130ms');
    const tile = lane.children[2], button = tile.querySelector('button');
    const box = tile.getBoundingClientRect();
    const point = {bubbles:true, pointerType:'mouse', clientX:box.x+box.width/2, clientY:box.y+box.height/2};
    const request = window.requestAnimationFrame, cancel = window.cancelAnimationFrame;
    const frames = new Map();
    let id = 0, now = performance.now();
    window.requestAnimationFrame = fn => { frames.set(++id,fn); return id; };
    window.cancelAnimationFrame = key => frames.delete(key);
    performance.now = () => now;
    const sample = (type, hz) => {
      button.dispatchEvent(new PointerEvent(type,point));
      const widths = [sizes(false)[2]];
      for (let i = 1; i <= hz/4; i++) {
        now += 1000/hz;
        const batch = [...frames.values()];
        frames.clear();
        for (const frame of batch) frame(now);
        if (i % (hz/60) === 0) widths.push(sizes(false)[2]);
      }
      return widths;
    };
    try {
      return [60,120].map(hz=>[sample('pointerover',hz),sample('pointerout',hz)]);
    } finally {
      delete performance.now;
      window.requestAnimationFrame = request;
      window.cancelAnimationFrame = cancel;
      pane.dispose();
    }
  })()`);
  for (const [index, widths] of samples[0].entries()) {
    const travel = widths.at(-1) - widths[0];
    assert.ok(index ? travel < -1 : travel > 1);
    const progress = widths.map(w => (w - widths[0]) / travel);
    assert.ok(progress[1] > .1 && progress[1] < .35, 'no initial snap');
    assert.ok(progress[3] > .7 && progress[8] > .98, 'settles promptly');
    for (let i = 1; i < widths.length; i++) {
      assert.ok(progress[i] >= progress[i-1], 'no overshoot');
      assert.ok(Math.abs(widths[i] - samples[1][index][i]) < .1, 'same position at equal time');
    }
  }
});

test('a fast crossing between docks lets both shelves move and reverse from the painted sizes', async t => {
  const tab = await dockFixture(t);
  const samples = await tab.evaluate(`(() => {
    const lanes = [...document.querySelectorAll('.w-drag-run')];
    const faces = lanes.map(lane => lane.children[2].querySelector('button'));
    const request = window.requestAnimationFrame, cancel = window.cancelAnimationFrame;
    const frames = new Map();
    let id = 0, now = performance.now();
    window.requestAnimationFrame = fn => { frames.set(++id,fn); return id; };
    window.cancelAnimationFrame = key => frames.delete(key);
    performance.now = () => now;
    const read = () => [sizes(false)[2], sizes(true)[2]];
    const tick = ms => {
      now += ms;
      const batch = [...frames.values()];
      frames.clear();
      for (const frame of batch) frame(now);
      return read();
    };
    const cross = (from, to) => {
      const box = to.parentElement.parentElement.getBoundingClientRect();
      const point = {bubbles:true, pointerType:'mouse', clientX:box.x+box.width/2, clientY:box.y+box.height/2};
      from?.dispatchEvent(new PointerEvent('pointerout',{...point,relatedTarget:to}));
      to.dispatchEvent(new PointerEvent('pointerover',{...point,relatedTarget:from}));
      return read();
    };
    try {
      const [bottom, side] = faces;
      const rest = cross(null, bottom);
      const full = tick(250);
      const entering = cross(bottom, side);
      const midway = tick(22);
      const reversing = cross(side, bottom);
      let slotReads = 0;
      for (const layer of lanes[0].querySelectorAll('.w-layer')) {
        const rect = layer.getBoundingClientRect;
        layer.getBoundingClientRect = function() { slotReads++; return rect.call(this); };
      }
      const returning = tick(16);
      const settled = tick(250);
      cross(bottom, side);
      tick(18);
      window.dispatchEvent(new Event('blur'));
      return {rest, full, entering, midway, reversing, returning, settled, slotReads, blurred:read(), pending:frames.size};
    } finally {
      delete performance.now;
      window.requestAnimationFrame = request;
      window.cancelAnimationFrame = cancel;
      pane.dispose();
    }
  })()`);
  const {rest, full, entering, midway, reversing, returning, settled, blurred, pending} = samples;
  assert.deepEqual(entering, full);
  assert.ok(full[0] > midway[0] && midway[0] > rest[0] && midway[1] > rest[1]);
  assert.deepEqual(reversing, midway);
  assert.ok(returning[0] > midway[0] && returning[1] < midway[1]);
  assert.deepEqual(settled, full);
  assert.equal(samples.slotReads, 0);
  assert.deepEqual(blurred, rest);
  assert.equal(pending, 0);
});

test('small dock sweeps and reversals track the pointer on the first frame', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const samples = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const tile = lane.children[2], button = tile.querySelector('button');
      const r = tile.getBoundingClientRect(), next = lane.children[3].getBoundingClientRect();
      const frames = new Map();
      let id = 0, now = performance.now();
      const request = window.requestAnimationFrame, cancel = window.cancelAnimationFrame;
      window.requestAnimationFrame = fn => { frames.set(++id, fn); return id; };
      window.cancelAnimationFrame = key => frames.delete(key);
      performance.now = () => now;
      const tick = ms => {
        now += ms;
        const batch = [...frames.values()];
        frames.clear();
        for (const frame of batch) frame(now);
        return sizes(${vertical})[3];
      };
      const move = (fraction, type = 'pointermove') => button.dispatchEvent(new PointerEvent(type, {
        bubbles:true, pointerType:'mouse',
        clientX:r.x + r.width/2 + (next.x - r.x) * fraction,
        clientY:r.y + r.height/2 + (next.y - r.y) * fraction,
      }));
      try {
        move(0, 'pointerover');
        const start = tick(300);
        // A sample arriving just before paint should not need another
        // display interval to move the neighbour into place.
        move(.15);
        const first = tick(1), end = tick(300);
        move(0);
        return {start, first, end, reverse:tick(1)};
      } finally {
        delete performance.now;
        window.requestAnimationFrame = request;
        window.cancelAnimationFrame = cancel;
      }
    })()`);
    assert.ok(samples.end > samples.start + 1, JSON.stringify(samples));
    assert.ok(Math.abs(samples.first - samples.end) < 1, JSON.stringify(samples));
    assert.ok(Math.abs(samples.reverse - samples.start) < 1, JSON.stringify(samples));
  }
});

test('a jump across the dock transfers lift directly and reverses without a flash in the middle', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const r = lane.children[0].getBoundingClientRect();
      return {x:r.x+r.width/2, y:r.y+r.height/2};
    })()`);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
    const start = await settledDock(tab, vertical);
    const samples = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const request = window.requestAnimationFrame, cancel = window.cancelAnimationFrame;
      const frames = new Map();
      let id = 0, now = performance.now();
      window.requestAnimationFrame = fn => { frames.set(++id,fn); return id; };
      window.cancelAnimationFrame = key => frames.delete(key);
      const move = (index, delta = 0) => {
        const layer = lane.children[index], box = layer.getBoundingClientRect();
        layer.querySelector('button').dispatchEvent(new PointerEvent('pointermove', {
          bubbles:true, pointerType:'mouse', clientX:box.x+box.width/2+(${vertical}?delta:0),
          clientY:box.y+box.height/2+(${vertical}?0:delta),
        }));
      };
      const tick = ms => {
        now += ms;
        const batch = [...frames.values()];
        frames.clear();
        for (const frame of batch) frame(now);
        return sizes(${vertical});
      };
      try {
        const light = i => lane.children[i].style.getPropertyValue('--dock-light');
        const startLight = light(0);
        move(4);
        const jump = tick(10);
        const jumpLight = light(0);
        // A scroll invalidates the cached geometry without changing the tiles.
        lane.parentElement.dispatchEvent(new Event('scroll'));
        const next = tick(8);
        const lights = [startLight, jumpLight, light(0)];
        const endLight = light(4);
        move(0);
        const reverse = tick(8);
        const returnLight = light(4);
        const rest = tick(1000);
        move(0,2);
        return {jump, next, reverse, rest, pending:frames.size, lights, endLight, returnLight};
      } finally {
        window.requestAnimationFrame = request;
        window.cancelAnimationFrame = cancel;
      }
    })()`);
    const {jump, next, reverse, rest, pending, lights, endLight, returnLight} = samples;
    assert.ok(lights[0] && endLight);
    assert.equal(new Set(lights).size, 1, 'outgoing light stays put through remeasurement');
    assert.equal(endLight, returnLight, 'reversing leaves the other light in place');
    assert.ok(jump[4] > start[4] && next[4] > jump[4] && next[4] < start[0], JSON.stringify(samples));
    assert.ok(reverse[0] > next[0] && reverse[4] < next[4]);
    for (const widths of [jump, next, reverse]) {
      assert.ok(Math.abs(widths[2] - start[2]) < .1, 'an unvisited icon stays at rest');
    }
    assert.deepEqual(rest, start);
    assert.equal(pending, 0, 'motion perpendicular to a settled dock needs no frame');
  }
  await tab.evaluate('pane.dispose()');
});

test('dock captions ease onto adjacent faces and stay anchored with reduced motion', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const move = async index => {
      const point = await tab.evaluate(`(() => {
        window.row = document.querySelectorAll('.w-drag-run')[+${vertical}];
        const r = row.children[${index}].getBoundingClientRect();
        return {x:r.x+r.width/2, y:r.y+r.height/2};
      })()`);
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
      await tab.waitFor(`document.querySelector('.w-dock-label')?.textContent === 'App ${index}'`, {timeout:3000});
    };
    await move(1);
    await settledDock(tab, vertical);
    await tab.evaluate(`(() => {
      const hint = document.querySelector('.w-dock-label');
      window.offsets = [];
      window.observe = new MutationObserver(() => {
        const face = row.children[2].querySelector('.w-magnify').getBoundingClientRect();
        const label = hint.firstElementChild.getBoundingClientRect();
        const center = box => ${vertical} ? box.top + box.height/2 : box.left + box.width/2;
        offsets.push([center(label) - center(hint.getBoundingClientRect()), face.${vertical ? 'height' : 'width'}]);
      });
      observe.observe(hint, {childList:true, subtree:true});
    })()`);
    await move(2);
    const [start, size] = await tab.evaluate('offsets[0]');
    assert.ok(start < -1 && start > -size/2, 'caption starts over the incoming face on the side of the previous app');
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
    await move(1);
    await tab.evaluate('offsets.length = 0');
    await move(2);
    assert.ok(Math.abs(await tab.evaluate('offsets[0][0]')) < 1);
    await tab.evaluate('observe.disconnect()');
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:2, y:2});
    await tab.send('Emulation.setEmulatedMedia', {features:[]});
  }
});

test('a dock label follows motion across a raised face during a layout change', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const center = await tab.evaluate(`(() => {
      window.lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const r = lane.children[2].getBoundingClientRect();
      return {x:r.x+r.width/2, y:r.y+r.height/2};
    })()`);
    const move = point => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
    await move(center);
    await settledDock(tab, vertical);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    await move(vertical ? {...center,x:center.x+14} : {...center,y:center.y-14});
    // A window covers the old point only. Rechecking the hit after a
    // layout change must leave the name over the still-hovered part of the app.
    await tab.evaluate(`(() => {
      window.cover = document.body.appendChild(document.createElement('div'));
      cover.style.cssText = 'position:fixed;z-index:9999;width:10px;height:10px;left:${center.x-5}px;top:${center.y-5}px';
      lane.style.paddingBottom = "1px";
    })()`);
    await settledDock(tab, vertical);
    assert.equal(await tab.evaluate("document.querySelector('.w-dock-label')?.textContent"), 'App 2');
    await tab.evaluate('cover.remove()');
    await move({x:2,y:2});
    await settledDock(tab, vertical);
  }
  await tab.evaluate('pane.dispose()');
});

test('crossing the gap above the shelf keeps the next raised app reachable', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      window.row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const box = row.children[1].getBoundingClientRect();
      return {x:box.x + box.width/2, y:box.y + box.height/2};
    })()`);
    const move = async at => {
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...at});
      return settledDock(tab, vertical);
    };
    const other = await tab.evaluate(`(() => {
      const box = row.children[3].getBoundingClientRect();
      return {x:box.x+box.width/2, y:box.y+box.height/2};
    })()`);
    await move(other);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 3'");
    // The previous wave pushes a different face into the destination.
    // Leave the pointer still until the correct app comes to rest there.
    await move(point);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 1'");
    const gap = await tab.evaluate(`(() => {
      const face = i => row.children[i].querySelector('.w-magnify').getBoundingClientRect();
      const a = face(1), b = face(2), rest = row.children[1].getBoundingClientRect();
      return ${vertical}
        ? {x:(rest.right + Math.min(a.right,b.right))/2, y:(a.bottom+b.top)/2}
        : {x:(a.right+b.left)/2, y:(rest.top + Math.max(a.top,b.top))/2};
    })()`);
    assert.equal(await tab.evaluate(`document.elementFromPoint(${gap.x},${gap.y}).closest('button') === null`),
      true, 'the gutter must not launch an app');
    const across = await move(gap);
    assert.ok(across[2] > across[4], 'the shelf collapsed on the way to the next app');
    const next = await tab.evaluate(`(() => {
      const box = row.children[2].getBoundingClientRect();
      return ${vertical} ? {x:${gap.x}, y:box.y+box.height/2} : {x:box.x+box.width/2, y:${gap.y}};
    })()`);
    await move(next);
    assert.equal(await tab.evaluate(`document.elementFromPoint(${next.x},${next.y}).closest('button')?.ariaLabel`), 'App 2');
    const rest = await move({x:2,y:2});
    assert.equal(new Set(rest).size, 1, 'leaving the raised row releases every icon');
  }
  await tab.evaluate('pane.dispose()');
});

test('fixed taskbar lights and lifts one face on focus and hover without moving the button', async t => {
  const tab = await dockFixture(t, undefined, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const point = await tab.evaluate(`(() => {
    const tile = document.querySelector('.w-magnify');
    tile.dataset.fixed = '';
    tile.style.setProperty('--grow', 0);
    const button = tile.querySelector('button');
    button.innerHTML = '<span class="tile-mark">M</span><span class="w-badge">3</span>';
    const box = button.getBoundingClientRect();
    const parts = [button, ...button.children];
    const rest = parts.map(el => el.getBoundingClientRect().top);
    window.lift = async () => {
      await Promise.all(tile.getAnimations({subtree:true}).map(a => a.finished));
      return parts.map((el,i) => el.getBoundingClientRect().top - rest[i]);
    };
    button.focus();
    return {x:box.x+box.width/2,y:box.y+box.height/2};
  })()`);
  assert.deepEqual(await tab.evaluate('lift()'), [0,-2,-2]);
  await tab.evaluate('document.activeElement.blur(); lift()');
  await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
  assert.deepEqual(await tab.evaluate('lift()'), [0,-2,-2]);
  assert.equal(await tab.evaluate("getComputedStyle(document.querySelector('.w-magnify button')).backgroundColor"), 'rgba(0, 0, 0, 0)');
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.deepEqual(await tab.evaluate('lift()'), [0,0,0]);
});

test('fixed dock hands one lift between keyboard and mouse without moving focus', async t => {
  const tab = await dockFixture(t, undefined, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const point = await tab.evaluate(`(() => {
    window.faces = [...document.querySelectorAll('.w-magnify')];
    for (const tile of faces) {
      tile.dataset.fixed = '';
      tile.style.setProperty('--grow', 0);
    }
    window.raisedFaces = async () => {
      await new Promise(requestAnimationFrame);
      await Promise.all(faces.flatMap(tile => tile.getAnimations({subtree:true})).map(a => a.finished));
      return faces.flatMap((tile,i) => {
        const shift = getComputedStyle(tile,'::before').translate;
        return shift === 'none' || shift === '0px' || shift === '0px 0px' ? [] : [i];
      });
    };
    const r = faces[0].getBoundingClientRect();
    return {x:r.x+r.width/2, y:r.y+r.height/2};
  })()`);
  const move = x => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x, y:point.y});
  await move(point.x);
  await tab.evaluate("faces[0].querySelector('button').focus()");
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'End', code:'End', windowsVirtualKeyCode:35});
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 4'");
  assert.deepEqual(await tab.evaluate('raisedFaces()'), [4]);
  await move(point.x+1);
  assert.deepEqual(await tab.evaluate('raisedFaces()'), [0]);
  await move(1);
  assert.deepEqual(await tab.evaluate('raisedFaces()'), []);
  assert.ok(await tab.evaluate('faces[4].contains(document.activeElement)'));
});

test('fixed dock light follows a sweep without remeasuring the shortcut or moving its target', async t => {
  const tab = await dockFixture(t, undefined, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  await tab.evaluate(`for (const tile of document.querySelectorAll('.w-magnify')) {
    tile.dataset.fixed = '';
    tile.style.setProperty('--grow', 0);
  }`);
  for (const vertical of [false, true]) {
    const center = await tab.evaluate(`(() => {
      const tile = document.querySelectorAll('.w-drag-run')[+${vertical}].querySelectorAll('.w-magnify')[2];
      const button = tile.querySelector('button');
      const rect = tile.getBoundingClientRect.bind(tile);
      const box = button.getBoundingClientRect();
      window.reads = 0;
      tile.getBoundingClientRect = () => { reads++; return rect(); };
      window.sample = async () => {
        await new Promise(requestAnimationFrame);
        const art = getComputedStyle(tile, '::before').backgroundImage;
        const position = art.split(' at ')[1]?.split(',')[0].split(' ')[+${vertical}];
        const hit = button.getBoundingClientRect();
        return [position ? parseFloat(position) : null, reads,
          hit.x === box.x && hit.y === box.y && hit.width === box.width && hit.height === box.height];
      };
      return {x:box.x+box.width/2,y:box.y+box.height/2};
    })()`);
    const sweep = async delta => {
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved',
        x:center.x + (vertical ? 0 : delta), y:center.y + (vertical ? delta : 0)});
      return tab.evaluate('sample()');
    };
    await sweep(-12);
    const [start, reads, still] = await sweep(-9);
    const [end, after, stable] = await sweep(9);
    assert.ok(end > start + 10 && still && stable, JSON.stringify({start,end,still,stable}));
    assert.equal(after, reads);
  }
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.equal((await tab.evaluate('sample()'))[0], null);
});

test('dock activation lifts only the artwork toward the workspace on each edge', async t => {
  const tab = await dockFixture(t);
  for (const edge of ['bottom', 'top', 'leading', 'trailing']) {
    const result = await tab.evaluate(`(async () => {
      const side = ${edge === 'leading' || edge === 'trailing'};
      const body = document.querySelectorAll('.w-chrome-body')[+side];
      body.dataset.edge = '${edge}';
      const button = body.querySelector('button');
      button.innerHTML = '<span class="tile-mark">M</span><span class="w-badge">3</span>';
      const mark = body.querySelector('[data-at]');
      const position = el => el.getBoundingClientRect()[side ? 'x' : 'y'];
      const parts = [button, mark, ...button.children];
      const rest = parts.map(position);
      button.click();
      const motions = button.parentElement.getAnimations({subtree:true})
        .filter(a => !(a instanceof CSSTransition));
      for (const motion of motions) {
        motion.pause();
        motion.currentTime = motion.effect.getTiming().duration / 3;
      }
      const travel = parts.map((part, i) => position(part) - rest[i]);
      for (const motion of motions) motion.finish();
      await new Promise(requestAnimationFrame);
      return [travel, parts.every((part, i) => position(part) === rest[i])];
    })()`);
    const [[hit, mark, ink, count], back] = result;
    assert.equal(hit, 0, edge);
    assert.equal(mark, 0, edge);
    assert.ok(edge === 'top' || edge === 'leading' ? ink > 1 : ink < -1, edge);
    assert.ok(Math.abs(count - ink) < .1 && back, edge);
  }
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  assert.equal(await tab.evaluate(`(() => {
    const button = document.querySelector('.w-magnify button');
    button.click();
    return button.parentElement.getAnimations({subtree:true}).some(a => !(a instanceof CSSTransition));
  })()`), false);
});

test('the compact shelf fits pins and a running app at both ends without losing touch targets', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tile = i => '<div class="w-layer"><div class="w-magnify tiled" style="zoom:1;--grow:.65">' +
    '<button class="w-btn tile large icon-only" aria-label="App ' + i + '">' + i + '</button></div></div>';
  const body = '<div class="w-chrome-body rounded" data-edge="bottom" style="margin:10px;max-width:calc(100% - 20px)">' +
    '<div class="w-scroll strip across"><div class="w-row" style="gap:0"><div class="w-drag-run" data-reorder data-gapless>' +
    Array.from({length:5}, (_,i) => '<div class="w-part" data-run-item>' + tile(i) + '</div>').join('') +
    '</div>' + tile(5) + '</div></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(body)}}); }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:640,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
      appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
  })()`);
  await tab.waitFor('document.querySelector(".w-scroll").hasAttribute("data-touch-sort")');
  for (const edge of ['bottom', 'top']) {
    assert.equal(await tab.evaluate(`(() => {
      const lane = document.querySelector('.w-scroll');
      lane.parentElement.dataset.edge = '${edge}';
      const buttons = [...lane.querySelectorAll('button')];
      return buttons.length === 6 && lane.scrollWidth <= lane.clientWidth && buttons.every(el => {
        const r = el.getBoundingClientRect();
        return r.width >= 44 && r.height >= 44 &&
          [r.left+2, r.right-2].every(x => el.contains(document.elementFromPoint(x, r.top+r.height/2)));
      });
    })()`), true, edge);
  }
});

async function floatingDock(t, count, scales) {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const grip = '<div class="w-drawing" data-drag-start style="flex:none;width:12px;height:48px"></div>';
  // The editor leaves handles beside the strip even when the run overflows.
  const body = editing => scales.map(scale => '<div class="w-chrome-body rounded" data-edge="bottom" style="margin:10px;max-width:calc(100% - 20px)">' +
    '<div class="w-row" style="gap:0">' + (editing ? grip : '') +
    '<div class="w-scroll strip across"><div class="w-row" style="gap:0;flex:1 1 0%;width:100%">' + (editing ? '' : grip) +
    '<div class="w-drag-run" data-reorder>' +
    Array.from({length:count}, (_,i) => '<div class="w-part" data-run-item><div class="w-layer">' +
      '<div class="w-magnify tiled" data-fixed style="zoom:' + scale + ';--grow:0">' +
      '<button class="w-btn tile large icon-only" aria-label="App ' + i + '">' + i + '<span class="w-badge">3</span></button></div></div></div>').join('') +
    '</div>' + (editing ? '' : grip) + '</div></div>' + (editing ? grip : '') + '</div></div>').join('');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(body(false))}}); }
    export function web_set_reading() { return JSON.stringify({ok:true, body:${JSON.stringify(body(true))}}); }
    export function web_resize() { return '{}'; }
    export function web_close_app() {}
  `);
  const resize = width => tab.send('Emulation.setDeviceMetricsOverride',{width,height:800,deviceScaleFactor:1,mobile:false});
  await resize(1280);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
      appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
    window.lane = document.querySelector('.w-scroll');
    window.face = () => lane.querySelector('button').getBoundingClientRect().width;
  })()`);
  return {tab, resize};
}

test('resizing the floating dock grows the artwork and keeps unread counts clear of the next app', async t => {
  const {tab} = await floatingDock(t, 6, [1, 1.15, 1.25, 1.45, 1.75]);
  const sizes = await tab.evaluate(`Array.from(document.querySelectorAll('.w-scroll'), shelf => {
    const [first, next] = shelf.querySelectorAll('button');
    const badge = first.querySelector('.w-badge').getBoundingClientRect();
    return [first.getBoundingClientRect().width, badge.height, next.getBoundingClientRect().left - badge.right,
      first.parentElement.getBoundingClientRect().width];
  })`);
  assert.equal(sizes.length, 5);
  for (const [i, [art, count, gap]] of sizes.entries()) {
    if (i) assert.ok(art > sizes[i-1][0]);
    assert.ok(count >= 15 && count <= 18.1 && gap > 0);
  }
  // At 145%, match the native 40px control with its 46px painted face.
  const [art,,,slot] = sizes[3];
  assert.ok(Math.abs(art - 46) < 1 && Math.abs(slot - 58) < 1);
});

test('a packed dock keeps its dimensions in the editor and never shrinks as the grip grows', async t => {
  const scales = [1.1, 1.2, 1.3, 1.45, 1.6];
  const {tab} = await floatingDock(t, 20, scales);
  const measure = () => tab.evaluate(`Array.from(document.querySelectorAll('.w-scroll'), strip => {
    const app = strip.querySelector('button');
    return [app.getBoundingClientRect().width, app.parentElement.getBoundingClientRect().width,
      app.querySelector('.w-badge').getBoundingClientRect().width, strip.scrollWidth > strip.clientWidth];
  })`);
  const sizes = await measure();
  assert.equal(sizes.length, scales.length);
  assert.equal(sizes[0][3], false);
  assert.equal(sizes.at(-1)[3], true);
  for (let i = 1; i < sizes.length; i++) {
    assert.ok(sizes[i][0] > sizes[i-1][0], 'the artwork grows through the fit boundary');
    assert.ok(sizes[i][1] >= sizes[i-1][1], 'the space per shortcut never contracts');
  }
  await tab.evaluate("app.setReading('layout', 'edit')");
  await tab.waitFor("!document.querySelector('.w-scroll [data-drag-start]')", {timeout:3000});
  assert.deepEqual(await measure(), sizes, 'editing keeps the same art, slot, badge and overflow');
});

test('a busy floating dock fits the last app and recovers its preferred size on a wider display', async t => {
  const {tab, resize} = await floatingDock(t, 31, [.884]);
  await tab.waitFor('face() < 34 && lane.scrollWidth <= lane.clientWidth');
  assert.ok(await tab.evaluate(`[...lane.querySelectorAll('button, [data-drag-start]')].every(el => {
    const r = el.getBoundingClientRect();
    return r.width >= 12 && el.contains(document.elementFromPoint(r.x + r.width/2, r.y + r.height/2));
  })`));
  await resize(1800);
  await tab.waitFor('face() > 37 && lane.scrollWidth <= lane.clientWidth');
});

test('a full shelf scrolls past a filling row to the last shortcut by wheel, key and touch', async t => {
  const {tab, resize} = await floatingDock(t, 31, [1]);
  await resize(390);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  assert.equal(await tab.evaluate(`(() => {
    window.first = lane.querySelector('button');
    window.last = [...lane.querySelectorAll('button')].at(-1);
    first.focus();
    first.dispatchEvent(new WheelEvent('wheel', {bubbles:true,cancelable:true,deltaY:80}));
    return lane.scrollLeft;
  })()`), 80);
  const key = (key, code) => tab.send('Input.dispatchKeyEvent', {type:'keyDown', key, code:key, windowsVirtualKeyCode:code});
  await key('End', 35);
  assert.equal(await tab.evaluate(`(() => {
    const r = last.getBoundingClientRect();
    return document.activeElement === last && last.contains(document.elementFromPoint(r.right - 4, r.y + r.height / 2));
  })()`), true);
  await key('Home', 36);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const point = await tab.evaluate(`(() => {
    lane.scrollLeft = 0;
    const r = lane.querySelectorAll('button')[4].getBoundingClientRect();
    return {x:r.x+r.width/2,y:r.y+r.height/2};
  })()`);
  const touch = (type, dx) => tab.send('Input.dispatchTouchEvent',
    {type,touchPoints:dx == null ? [] : [{x:point.x-dx,y:point.y}]});
  await touch('touchStart', 0);
  for (const dx of [30,70,110,150]) await touch('touchMove', dx);
  await touch('touchEnd');
  assert.ok(await tab.evaluate('lane.scrollLeft > 40 && !lane.hasAttribute("data-touch-sort")'));
});

test('the glass side dock stays within its band under a menu bar', async t => {
  const tab = await dockFixture(t);
  const point = await tab.evaluate(`(() => {
    const dock = document.querySelector('.w-chrome-body[data-edge=leading]');
    dock.setAttribute('data-glass','');
    dock.style.margin = '0';
    const layer = document.createElement('div');
    layer.className = 'w-layer';
    layer.style.cssText = 'position:absolute;top:60px;left:0;width:100px;height:290px;overflow:visible';
    const band = document.createElement('div');
    band.className = 'w-col';
    band.dataset.at = 'center';
    dock.before(layer);
    layer.append(band);
    band.append(dock);
    const rect = dock.getBoundingClientRect();
    const first = dock.querySelector('button').getBoundingClientRect();
    return {centre:rect.top+rect.height/2, x:first.x+first.width/2,y:first.y+first.height/2};
  })()`);
  assert.ok(Math.abs(point.centre - 205) < 1, JSON.stringify(point));
  await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved', x:point.x,y:point.y});
  const sizes = await settledDock(tab,true);
  assert.ok(sizes[0] > sizes.at(-1));
  const shelf = await tab.evaluate(`(() => {
    const dock = document.querySelector('.w-chrome-body[data-edge=leading]');
    const rim = getComputedStyle(dock,'::before');
    const glass = getComputedStyle(dock,'::after');
    const m = new DOMMatrix(rim.transform);
    const r = dock.getBoundingClientRect();
    return {top:r.top + m.f - (m.d - 1)*r.height/2,
      bottom:r.bottom + m.f + (m.d - 1)*r.height/2, mask:glass.clipPath};
  })()`);
  assert.ok(shelf.top >= 60 && shelf.bottom <= 350,JSON.stringify(shelf));
  assert.match(shelf.mask,/^inset/);
});

test('editing marks just the moving shelf and leaves its controls in place', async t => {
  const tab = await dockFixture(t);
  const positions = await tab.evaluate(`(() => {
    window.shelves = [...document.querySelectorAll('.w-chrome-body')];
    window.buttons = () => shelves.flatMap(shelf => [...shelf.querySelectorAll('button')]
      .map(button => button.getBoundingClientRect().toJSON()));
    window.rims = () => shelves.map(shelf => getComputedStyle(shelf, '::before').outlineColor);
    const before = buttons();
    for (const shelf of shelves) shelf.style.setProperty('--tilo-accent', 'rgb(40, 90, 240)');
    shelves[0].setAttribute('data-selected', '');
    return before;
  })()`);
  const accent = 'rgb(40, 90, 240)';
  const clear = 'rgba(0, 0, 0, 0)';
  const settledRims = () => tab.evaluate(`(async () => {
    await Promise.all(document.getAnimations()
      .filter(animation => animation.transitionProperty === 'outline-color')
      .map(animation => animation.finished));
    return rims();
  })()`);
  assert.deepEqual(await settledRims(), [accent, clear]);
  await tab.evaluate("shelves[0].removeAttribute('data-selected'); shelves[1].setAttribute('data-selected', '')");
  assert.deepEqual(await settledRims(), [clear, accent]);
  assert.deepEqual(await tab.evaluate('buttons()'), positions);
});

test('a dock handle keeps its hit area and label while hover updates the shell', async t => {
  const tab = await dockFixture(t, '<div class="w-drawing" data-k="resize" data-drag-start data-hover ' +
    'aria-label="Resize dock" style="flex:none;width:16px;height:16px">' +
    '<svg class="w-drawing-svg" width="16" height="16"><rect data-idx="0" width="16" height="16" ' +
    'fill="none" stroke="none"/></svg></div>');
  const move = (x, y) => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x, y});
  const [x,y] = await tab.evaluate(`(() => {
    window.centre = node => {
      const r = node.getBoundingClientRect();
      return [r.left + r.width / 2, r.top + r.height / 2];
    };
    return centre(document.querySelectorAll('.w-magnify button')[4]);
  })()`);
  await move(x,y);
  const lifted = await settledDock(tab,false);
  const [gx,gy] = await tab.evaluate("centre(document.querySelector('[data-drag-start]'))");
  // Passing the divider on the way to another icon does not repaint the shell.
  await tab.evaluate(`(async () => {
    const shape = document.querySelector('[data-hover] rect');
    shape.dispatchEvent(new PointerEvent('pointermove', {bubbles:true, pointerType:'mouse'}));
    // Cross into the gap on the shelf. Leaving for document.body starts
    // the exit animation before the next real mouse event can arrive.
    shape.dispatchEvent(new PointerEvent('pointerout', {bubbles:true, relatedTarget:shape.closest('.w-drag-run')}));
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  })()`);
  await move(gx,gy);
  await move(gx+2,gy);
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'Resize dock'");
  assert.deepEqual(await tab.evaluate("centre(document.querySelector('[data-drag-start]'))"), [gx,gy]);
  assert.deepEqual(await settledDock(tab,false),lifted);
  assert.ok(await tab.evaluate(`document.querySelector('.w-dock-label').getBoundingClientRect().bottom <
    document.querySelectorAll('.w-magnify button')[4].getBoundingClientRect().top`));
  assert.deepEqual(await tab.evaluate('window.dockHovers'),[0]);
  // Leave the handle slowly enough for its name to disappear in the
  // gutter. The next shortcut should have its name on the first frame.
  const name = await tab.evaluate(`(async () => {
    const grip = document.querySelector('[data-hover]');
    const lane = grip.parentElement;
    const tile = lane.querySelectorAll('button')[4];
    const label = document.querySelector('.w-dock-label');
    grip.dispatchEvent(new PointerEvent('pointerout',{bubbles:true,relatedTarget:lane}));
    await new Promise(resolve => setTimeout(resolve,120));
    if (label.isConnected) return label.textContent;
    const [clientX,clientY] = centre(tile);
    tile.dispatchEvent(new PointerEvent('pointerover',{bubbles:true,relatedTarget:lane,clientX,clientY}));
    await new Promise(requestAnimationFrame);
    return document.querySelector('.w-dock-label')?.textContent;
  })()`);
  assert.equal(name,'App 4');
  await move(2,2);
  await settledDock(tab,false);
  assert.deepEqual(await tab.evaluate('window.dockHovers'),[0,null]);
});

test('returning to the dock divider during its delay replaces the previous app caption', async t => {
  const tab = await dockFixture(t, '<div class="w-drawing" data-drag-start data-hover ' +
    'aria-label="Resize dock" style="flex:none;width:16px;height:16px"></div>');
  for (const vertical of [false, true]) {
    const at = await tab.evaluate(`(() => {
      window.row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      window.icon = row.querySelectorAll('button')[4];
      const r = icon.getBoundingClientRect();
      return {x:r.left+r.width/2, y:r.top+r.height/2};
    })()`);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...at});
    await settledDock(tab, vertical);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 4'");
    const result = await tab.evaluate(`(async () => {
      const grip = row.querySelector('[data-drag-start]');
      const hint = document.querySelector('.w-dock-label');
      for (const motion of hint.getAnimations()) motion.finish();
      const pass = (from, to) => {
        const r = to.getBoundingClientRect();
        const point = {bubbles:true, pointerType:'mouse', clientX:r.x+r.width/2, clientY:r.y+r.height/2};
        from.dispatchEvent(new PointerEvent('pointerout',{...point,relatedTarget:to}));
        to.dispatchEvent(new PointerEvent('pointerover',{...point,relatedTarget:from}));
      };
      pass(icon, grip);
      pass(grip, row);
      const fade = hint.getAnimations().find(a => a.transitionProperty === 'opacity');
      if (!fade) return 'caption disappeared without fading';
      const {delay, duration} = fade.effect.getComputedTiming();
      fade.currentTime = delay + duration / 2;
      const opacity = () => Number(getComputedStyle(hint).opacity);
      const halfway = opacity();
      pass(row, grip);
      if (!(halfway > 0 && halfway < 1 && Math.abs(halfway - opacity()) < .01)) return 'jump';
      await new Promise(resolve => setTimeout(resolve, 240));
      return [hint.isConnected, hint.textContent, icon.title];
    })()`);
    assert.deepEqual(result, [true, 'Resize dock', 'Launch']);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:2, y:2});
    await tab.waitFor("!document.querySelector('.w-dock-label')");
  }
});

test('both dock resize handles stay outside the magnified icons and can still be grabbed', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      lane.prepend(lane.querySelector('[data-drag-start]').cloneNode());
      const rect = lane.querySelectorAll('button')[2].getBoundingClientRect();
      return {x:rect.x + rect.width / 2, y:rect.y + rect.height / 2};
    })()`);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
    const sizes = await settledDock(tab, vertical);
    assert.ok(sizes[2] > sizes[0]);
    assert.deepEqual(await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const faces = lane.querySelectorAll('.w-magnify');
      const [start, end] = ${vertical} ? ['top','bottom'] : ['left','right'];
      return [...lane.querySelectorAll('[data-drag-start]')].map((grip,i) => {
        const r = grip.getBoundingClientRect();
        const hit = document.elementFromPoint(r.x + r.width/2, r.y + r.height/2);
        const face = faces[i ? faces.length-1 : 0].getBoundingClientRect();
        return grip.contains(hit) && (i ? r[start] >= face[end] : r[end] <= face[start]);
      });
    })()`), [true, true]);
  }
});

test('equal dock icons reach the same size at the ends and in the middle', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const points = await tab.evaluate(`(() => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      row.setAttribute('data-reorder', '');
      return [...row.querySelectorAll('button')].map(button => {
        button.innerHTML = '<span class="tile-mark"></span>';
        const r = button.getBoundingClientRect();
        return {x:r.x + r.width / 2, y:r.y + r.height / 2};
      });
    })()`);
    const rest = await settledDock(tab, vertical);
    const peaks = [], painted = [];
    for (const i of [0, 2, 4]) {
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...points[i]});
      const sizes = await settledDock(tab, vertical);
      assert.ok(sizes[i] > rest[i] + 4, 'the pointed icon rises');
      peaks.push(sizes[i]);
      const art = await tab.evaluate(`(() => {
        const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
        const button = row.querySelectorAll('button')[${i}];
        const ink = button.firstElementChild.getBoundingClientRect();
        const hit = button.getBoundingClientRect();
        return {size:ink.width, target:hit.width, rise:${vertical}
          ? ink.left + ink.width/2 - hit.left - hit.width/2
          : hit.top + hit.height/2 - ink.top - ink.height/2};
      })()`);
      assert.ok(art.rise > .5 && art.size < art.target * .75, JSON.stringify(art));
      painted.push(art.size);
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:1, y:1});
      assert.deepEqual(await settledDock(tab, vertical), rest);
    }
    assert.ok(Math.max(...painted) - Math.min(...painted) < .5, `painted sizes: ${painted}`);
    assert.ok(Math.max(...peaks) - Math.min(...peaks) < 1, `peak sizes: ${peaks}`);
  }
});

test('turning up magnification on a packed dock keeps lifting the pointed app', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      row.setAttribute('data-reorder', '');
      const r = row.querySelectorAll('button')[2].getBoundingClientRect();
      return {x:r.x + r.width / 2, y:r.y + r.height / 2};
    })()`);
    let peak = 0;
    for (const amount of [.4, .65, 1, 1.5]) {
      await tab.evaluate(`document.querySelectorAll('.w-magnify').forEach(tile =>
        tile.style.setProperty('--grow', ${amount}))`);
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
      const sizes = await settledDock(tab, vertical);
      assert.ok(sizes[2] > peak + 1, `at ${amount} from ${peak}: ${sizes}`);
      if (amount === .65) {
        assert.ok(sizes[1] > sizes[0] + 2 && sizes[3] > sizes[4] + 2, 'both neighbours rise');
      }
      peak = sizes[2];
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:1, y:1});
      await settledDock(tab, vertical);
    }
  }
});

test('jumping to the outside of a moving dock icon keeps the click on that app', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    for (const i of [2,3,2,1]) {
      const point = await tab.evaluate(`(() => {
        const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
        const r = row.querySelectorAll('button')[${i}].getBoundingClientRect();
        const x = r.x+r.width/2, y = r.y+r.height/2;
        const edge = ${i}-2;
        return ${vertical} ? {x,y:y+edge*(r.height/2-3)} : {x:x+edge*(r.width/2-3),y};
      })()`);
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
      await settledDock(tab, vertical);
      for (const type of ['mousePressed','mouseReleased']) {
        await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left',
          buttons:type === 'mousePressed' ? 1 : 0, clickCount:1});
      }
      assert.deepEqual(await tab.evaluate('window.dockClicks?.splice(0)'), ['app' + i]);
    }
  }
});

test('a jump to the painted centre of a dock shortcut keeps that app under the pointer', async t => {
  const tab = await dockFixture(t);
  for (const compact of [true, false]) {
    const vertical = !compact;
    await tab.evaluate(`(() => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      row.setAttribute('data-reorder','');
      row.toggleAttribute('data-gapless', ${compact});
      const grip = row.querySelector('[data-drag-start]');
      if (${compact}) grip.remove();
      else row.children[4].before(grip);
      for (const tile of row.querySelectorAll('.w-layer')) {
        const slot = document.createElement('div');
        slot.className = 'w-part';
        slot.dataset.runItem = tile.querySelector('button').dataset.k;
        tile.before(slot);
        slot.append(tile);
        tile.querySelector('.w-magnify').style.setProperty('--grow', '.65');
        tile.querySelector('button').classList.add('large');
      }
      row.closest('.w-chrome-body').style.marginInline = 'auto';
      window.apps = [...row.querySelectorAll('button')];
      window.center = el => {
        const r = el.getBoundingClientRect();
        return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)};
      };
    })()`);
    for (const i of [1,3,2,0,4]) {
      const point = await tab.evaluate('center(apps[' + i + '])');
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
      await settledDock(tab, vertical);
      assert.deepEqual(await tab.evaluate(`apps.map(b => {
        const {x,y} = center(b);
        return b.contains(document.elementFromPoint(x,y));
      })`), [true,true,true,true,true]);
      for (const type of ['mousePressed','mouseReleased']) {
        await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left',
          buttons:type === 'mousePressed' ? 1 : 0, clickCount:1});
      }
      assert.deepEqual(await tab.evaluate('window.dockClicks?.splice(0)'), ['app' + i]);
    }
  }
});

test('a dock divider stays clear of the first running app when jumping from a pinned app', async t => {
  const tab = await dockFixture(t);
  const [pinned, running] = await tab.evaluate(`(() => {
    const lane = document.querySelector('.w-drag-run');
    const grip = lane.querySelector('[data-drag-start]');
    lane.children[4].before(grip);
    lane.closest('.w-chrome-body').style.marginInline = 'auto';
    return [1, 4].map(i => {
      const rect = lane.querySelectorAll('button')[i].getBoundingClientRect();
      return {x:rect.x + rect.width / 2, y:rect.y + rect.height / 2};
    });
  })()`);
  for (const point of [pinned, running]) {
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
    await settledDock(tab, false);
    // Before and after the jump the original centre must activate the app.
    assert.equal(await tab.evaluate(`document.elementFromPoint(${running.x},${running.y}).closest('button')?.getAttribute('aria-label')`), 'App 4');
  }
});

test('a minimized window restores from its app badge on every dock edge', async t => {
  const tab = await dockFixture(t);
  for (const edge of ['bottom','leading','top','trailing']) {
    const vertical = edge === 'leading' || edge === 'trailing';
    const start = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      lane.closest('.w-chrome-body').dataset.edge = '${edge}';
      const tile = lane.children[2].querySelector('.w-magnify');
      tile.dataset.landing = 'notes';
      if (!tile.querySelector('.w-dock-miniature')) {
        tile.insertAdjacentHTML('beforeend', '<span class="w-dock-miniature" aria-hidden="true"></span>');
      }
      const button = tile.querySelector('button');
      button.setAttribute('aria-label', 'Restore Q3 plan');
      button.setAttribute('aria-description', 'Q3 plan');
      button.innerHTML = '<svg class="tile-mark" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>';
      const box = tile.getBoundingClientRect();
      return {x:box.x + box.width / 2, y:box.y + box.height / 2};
    })()`);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...start});
    await settledDock(tab, vertical);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'Q3 plan'");
    const point = await tab.evaluate(`(() => {
      const tile = document.querySelectorAll('.w-drag-run')[+${vertical}].querySelector('[data-landing]');
      const outer = tile.getBoundingClientRect(), mark = tile.querySelector('svg').getBoundingClientRect();
      const badge = getComputedStyle(tile, '::before');
      const dx = outer.width / tile.offsetWidth, dy = outer.height / tile.offsetHeight;
      const x = outer.x + parseFloat(badge.left) * dx;
      const y = outer.y + parseFloat(badge.top) * dy;
      const w = parseFloat(badge.width) * dx, h = parseFloat(badge.height) * dy;
      if (Math.abs(x + w/2 - mark.x - mark.width/2) > .5 ||
          Math.abs(y + h/2 - mark.y - mark.height/2) > .5) throw Error('Off-centre badge at ${edge}');
      return {x:x + w/2, y:y + h * .91};
    })()`);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1,
        buttons:type === 'mousePressed' ? 1 : 0});
    }
    assert.deepEqual(await tab.evaluate('(window.dockClicks ?? []).splice(0)'), ['app2'], edge);
    assert.ok(await tab.evaluate(`(() => {
      const tile = document.querySelectorAll('.w-drag-run')[+${vertical}].querySelector('[data-landing]');
      const mark = tile.querySelector('svg');
      const picture = tile.querySelector('.w-dock-miniature');
      const pulse = tile.getAnimations({subtree:true}).filter(motion =>
        motion instanceof Animation && motion.effect.getKeyframes().some(frame => Number(frame.scale) > 1));
      const width = picture.getBoundingClientRect().width;
      for (const motion of pulse) { motion.pause(); motion.currentTime = 76; }
      const enlarged = getComputedStyle(mark).scale === getComputedStyle(tile, '::before').scale;
      const stable = picture.getBoundingClientRect().width === width;
      for (const motion of pulse) motion.finish();
      return pulse.length === 2 && enlarged && stable && tile.querySelector('button').ariaLabel === 'Restore Q3 plan';
    })()`), edge);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:2, y:2});
    await settledDock(tab, vertical);
  }
});

test('reserved docks keep the shortcut through the last pixel without taking the next band', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const edges = {bottom:'bottom',top:'top',leading:'left',trailing:'right'};
  const shelves = Object.entries(edges).map(([edge,side]) => {
    const vertical = edge !== side;
    const strip = vertical ? ' vertical' : '';
    const tiles = [0,1,2,3].map(i =>
      '<div class="w-layer"><div class="w-magnify tiled' + strip + '" style="--grow:.55;zoom:1.45">' +
      '<button class="w-btn plain tile icon-only" data-k="' + edge + i + '" aria-label="App ' + i +
      '" data-ev="press">' + i + '</button></div></div>').join('');
    const shelf = '<div data-reserve class="w-chrome-body rounded" data-edge="' + edge + '">' +
      '<div class="w-scroll strip' + (vertical ? '' : ' across') + '"><div class="w-drag-run">' +
      tiles + '</div></div></div>';
    const band = vertical ? '<div class="w-layer"><div data-at="center" class="w-col">' +
      shelf + '</div></div>' : shelf;
    return '<div class="w-row" style="position:absolute;' + side + ':12px;padding:10px;' +
      (vertical ? 'top:120px;height:360px' : 'left:200px;width:400px;justify-content:center') +
      '">' + band + '</div>';
  }).join('');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},body:${JSON.stringify(shelves)}});
    }
    export function web_act(_,raw) { window.pressed = JSON.parse(raw).key; return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:800,height:600,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{};}},onReady}));
    window.sizes = () => [...shelf.querySelectorAll('.w-magnify')].map(el=>el.getBoundingClientRect().width);
  })()`);
  for (const [edge,side] of Object.entries(edges)) {
    const point = await tab.evaluate(`(()=>{
      window.shelf=document.querySelector('[data-edge="${edge}"]');
      const band=shelf.closest('.w-row').getBoundingClientRect();
      const b=shelf.querySelectorAll('button')[1].getBoundingClientRect();
      const sign=${side === 'left' || side === 'top' ? 1 : -1};
      window.at=offset=>{
        const pixel=band['${side}']+sign*offset;
        return ${side === edge} ? {x:b.x+b.width/2,y:pixel} : {x:pixel,y:b.y+b.height/2};
      };
      window.hit=offset=>{const {x,y}=at(offset);return document.elementFromPoint(x,y)?.closest('button')?.dataset.k};
      window.rest=sizes()[1];
      return at(1);
    })()`);
    assert.equal(await tab.evaluate('hit(1)'), edge+'1', edge);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
    await settledDock(tab, false);
    assert.equal(await tab.evaluate('sizes()[1] > rest * 1.2'), true, edge);
    assert.equal(await tab.evaluate('hit(-2) ?? null'), null, edge);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent',{type,...point,button:'left',clickCount:1});
    }
    assert.equal(await tab.evaluate('window.pressed'), edge+'1');
    if (edge === 'bottom') {
      await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:5,y:5});
      await settledDock(tab, false);
      const gap = await tab.evaluate(`(() => {
        const [,first,second] = [...shelf.querySelectorAll('.w-layer')].map(el=>el.getBoundingClientRect());
        return {...at(1), x:(first.right + second.left)/2};
      })()`);
      await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
      await settledDock(tab, false);
      await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...gap});
      const widths = await settledDock(tab, false);
      assert.equal(await tab.evaluate(`!!document.elementFromPoint(${gap.x},${gap.y}).closest('button')`), false);
      const rest = await tab.evaluate('rest');
      assert.ok(widths[1] > rest && widths[2] > rest);
    }
  }
});

test('a dock shortcut takes presses in its lifted padding but leaves the gutter clear', async t => {
  const tab = await dockFixture(t);
  const mouse = (type, point) => tab.send('Input.dispatchMouseEvent', {
    type, ...point, ...(type === 'mouseMoved' ? {} : {button:'left', clickCount:1, buttons:+(type === 'mousePressed')}),
  });
  for (const vertical of [false, true]) {
    const centre = await tab.evaluate(`(() => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      window.chosen = row.children[2].querySelector('button');
      const r = chosen.getBoundingClientRect();
      return {x:r.x + r.width/2, y:r.y + r.height/2};
    })()`);
    await mouse('mouseMoved', centre);
    await settledDock(tab, vertical);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    const pad = await tab.evaluate(`(() => {
      const tile = chosen.parentElement.getBoundingClientRect();
      const button = chosen.getBoundingClientRect();
      return ${vertical} ? {x:button.x + button.width/2, y:(button.bottom + tile.bottom)/2}
        : {x:(button.right + tile.right)/2, y:button.y + button.height/2};
    })()`);
    await mouse('mousePressed', pad);
    await mouse('mouseReleased', pad);
    assert.deepEqual(await tab.evaluate('window.dockClicks?.splice(0)'), ['app2']);

    // The centre of the gap at rest remains between two equally raised tiles.
    await mouse('mouseMoved', {x:1,y:1});
    await settledDock(tab, vertical);
    const gap = await tab.evaluate(`(() => {
      const here = chosen.parentElement.parentElement;
      const a = here.getBoundingClientRect(), b = here.parentElement.children[3].getBoundingClientRect();
      return ${vertical} ? {x:a.x + a.width/2, y:(a.bottom + b.top)/2}
        : {x:(a.right + b.left)/2, y:a.y + a.height/2};
    })()`);
    await mouse('mouseMoved', centre);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    await mouse('mouseMoved', gap);
    await settledDock(tab, vertical);
    await tab.waitFor("!document.querySelector('.w-dock-label')");
    await mouse('mousePressed', gap);
    await mouse('mouseReleased', gap);
    assert.deepEqual(await tab.evaluate('window.dockClicks'), []);
  }
});

test('tapping a magnified shortcut keeps the touched app until click and returns smoothly on cancel', async t => {
  const tab = await dockFixture(t, '', {
    args:['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=6'],
  });
  await tab.evaluate("document.querySelectorAll('.w-magnify').forEach(el=>el.style.setProperty('--grow','1.25'))");
  const touch = (type, point) => tab.send('Input.dispatchTouchEvent', {type, touchPoints:point ? [point] : []});
  for (const vertical of [false, true]) {
    const rest = await settledDock(tab, vertical);
    const centre = await tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      window.face = lane.children[2].querySelector('button');
      const r = face.getBoundingClientRect();
      window.neighbour = lane.children[3].querySelector('button').getBoundingClientRect().toJSON();
      return {x:r.x+r.width/2, y:r.y+r.height/2};
    })()`);
    for (const cancel of [false,true]) {
      await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:centre.x + Number(cancel),y:centre.y});
      const lifted = await settledDock(tab, vertical);
      assert.ok(lifted[2] > rest[2]);
      // At rest this pixel belongs to the next app. A touch pointerover
      // must not shrink the shelf before the browser resolves the click.
      const point = await tab.evaluate(`(() => {
        const r = face.getBoundingClientRect();
        const left = Math.max(neighbour.left,r.left), right = Math.min(neighbour.right,r.right);
        const top = Math.max(neighbour.top,r.top), bottom = Math.min(neighbour.bottom,r.bottom);
        const x = (left+right)/2, y = (top+bottom)/2;
        return right>left && bottom>top && document.elementFromPoint(x,y) === face ? {x,y} : null;
      })()`);
      assert.ok(point, 'a raised face reaches the next resting button');
      await touch('touchStart',point);
      assert.deepEqual(await settledDock(tab, vertical), lifted);
      await touch(cancel ? 'touchCancel' : 'touchEnd');
      assert.deepEqual(await settledDock(tab, vertical), rest);
      assert.deepEqual(await tab.evaluate('window.dockClicks?.splice(0) ?? []'), cancel ? [] : ['app2']);
    }
  }
});

test('only the pointer holding a dock can cancel its lift and the return starts at the pressed size', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const rest = await settledDock(tab, vertical);
    await tab.evaluate(`(() => {
      const face = document.querySelectorAll('.w-drag-run')[+${vertical}].children[2].querySelector('button');
      const r = face.getBoundingClientRect();
      window.pointAtDock = (type, id) => face.dispatchEvent(new PointerEvent(type, {
        bubbles:true, pointerId:id, pointerType:id === 8 ? 'pen' : 'mouse', isPrimary:true,
        clientX:r.x+r.width/2, clientY:r.y+r.height/2, button:type === 'pointerdown' ? 0 : -1,
      }));
      pointAtDock('pointerover', 8);
    })()`);
    const lifted = await settledDock(tab, vertical);
    assert.ok(lifted[2] > rest[2]);
    await tab.evaluate(`pointAtDock('pointerdown', 8);
      pointAtDock('pointercancel', 1);
      pointAtDock('pointerout', 1)`);
    assert.deepEqual(await settledDock(tab, vertical), lifted);
    assert.deepEqual(await tab.evaluate(`pointAtDock('pointercancel', 8); sizes(${vertical})`), lifted);
    assert.deepEqual(await settledDock(tab, vertical), rest);
    assert.deepEqual(await tab.evaluate('window.dockClicks ?? []'), []);
  }
});

test('a press during a dock sweep keeps the same target until release', async t => {
  const tab = await dockFixture(t);
  const mouse = (type, point, buttons) => tab.send('Input.dispatchMouseEvent',
    {type, ...point, buttons, ...(type === 'mouseMoved' ? {} : {button:'left', clickCount:1})});
  for (const vertical of [false, true]) {
    const face = index => tab.evaluate(`(() => {
      const lane = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const r = lane.children[${index}].querySelector('button').getBoundingClientRect();
      const along = ${index} === 0 ? .5 : .83;
      return {x:r.x + r.width * (${vertical} ? .5 : along), y:r.y + r.height * (${vertical} ? along : .5)};
    })()`);
    const widths = () => tab.evaluate(`(async () => {
      await new Promise(resolve => setTimeout(resolve, 320));
      return sizes(${vertical});
    })()`);
    await mouse('mouseMoved', await face(0), 0);
    const lifted = await settledDock(tab, vertical);
    assert.ok(lifted[0] > lifted[2]);
    const hit = await face(2);
    // Compare with the frame actually pressed. Chrome may paint between input calls.
    await tab.evaluate(`document.addEventListener('pointerdown', () => {
      window.atPress = sizes(${vertical});
    }, {capture:true, once:true})`);
    await mouse('mousePressed', hit, 1);
    const atPress = await tab.evaluate('window.atPress');
    await mouse('mouseMoved', {...hit, x:hit.x+1}, 1);
    assert.deepEqual(await widths(), atPress);
    await mouse('mouseReleased', hit, 0);
    assert.notDeepEqual(await settledDock(tab, vertical), atPress);
    assert.deepEqual(await tab.evaluate('window.dockClicks.splice(0)'), ['app2']);
    // A real drag off the shelf must still cancel the click.
    await mouse('mousePressed', await face(2), 1);
    await mouse('mouseMoved', {x:2,y:2}, 1);
    await mouse('mouseReleased', {x:2,y:2}, 0);
    assert.equal(new Set(await settledDock(tab, vertical)).size, 1);
    assert.deepEqual(await tab.evaluate('window.dockClicks'), []);
  }
});

test('dock captions track the next window while focus stays on its app', async t => {
  const tab = await dockFixture(t);
  for (const side of [false,true]) {
    const point = await tab.evaluate(`(()=>{
      window.face = document.querySelectorAll('.w-drag-run')[+${side}].children[2].querySelector('button');
      const r = face.getBoundingClientRect();
      return {x:r.x+r.width/2,y:r.y+r.height/2};
    })()`);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    await tab.evaluate("pane.setReading('windows','Switch to Release planning')");
    await tab.waitFor("document.querySelector('.w-dock-label span + span')?.textContent === 'Switch to Release planning'");
    await settledDock(tab,side);
    const fit = await tab.evaluate(`(async()=>{
      const detail = 'Switch to ' + '非常に長いタイトル'.repeat(22);
      pane.setReading('windows',detail);
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      const caption = document.querySelector('.w-dock-label');
      const r = caption.getBoundingClientRect(), icon = face.getBoundingClientRect();
      return caption.firstElementChild.textContent==='App 2' && caption.lastElementChild.textContent===detail &&
        face.getAttribute('aria-description')===detail && !face.title &&
        r.left>=0 && r.top>=0 && r.right<=innerWidth && r.bottom<=innerHeight &&
        (${side}? r.left>icon.right : r.bottom<icon.top);
    })()`);
    assert.ok(fit,side ? 'left dock' : 'bottom dock');
    await tab.evaluate("pane.setReading('windows','')");
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:2,y:2});
    await tab.waitFor("!document.querySelector('.w-dock-label')");
  }
});

test('a first sweep discovers the dock once and never names an app left behind', async t => {
  const tab = await dockFixture(t);
  const labels = await tab.evaluate(`(() => {
    const lane = document.querySelector('.w-drag-run');
    const buttons = lane.querySelectorAll('button');
    const timers = new Map();
    let now = performance.now(), id = 0, from = document.body;
    performance.now = () => now;
    window.setTimeout = (fn, ms) => { timers.set(++id, {fn, due:now + ms}); return id; };
    window.clearTimeout = key => timers.delete(key);
    const sample = ms => {
      now += ms;
      for (const [key, timer] of timers) {
        if (timer.due > now) continue;
        timers.delete(key);
        timer.fn();
      }
      return document.querySelector('.w-dock-label')?.textContent ?? null;
    };
    function move(to) {
      const event = relatedTarget => ({bubbles:true, pointerType:'mouse', relatedTarget});
      from.dispatchEvent(new PointerEvent('pointerout', event(to)));
      to.dispatchEvent(new PointerEvent('pointerover', event(from)));
      from = to;
    }
    move(buttons[0]);
    sample(100);
    move(document.body);
    const departed = sample(120);
    move(buttons[0]);
    sample(80);
    move(lane);
    sample(20);
    move(buttons[1]);
    const early = sample(50);
    move(buttons[2]);
    return [departed, early, sample(70), sample(250), buttons[1].title];
  })()`);
  assert.deepEqual(labels, [null, null, 'App 2', 'App 2', 'Launch']);
});

test('a brief departure reverses the dock caption in place and a full exit releases it', async t => {
  const tab = await dockFixture(t);
  const point = await tab.evaluate(`(() => {
    window.face = document.querySelector('.w-drag-run').children[2].querySelector('button');
    face.addEventListener('pointerover', e => window.mouseId = e.pointerId, {once:true});
    const box = face.getBoundingClientRect();
    return {x:box.x+box.width/2, y:box.y+box.height/2};
  })()`);
  const move = (x,y) => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved',x,y});
  await move(point.x,point.y);
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
  await settledDock(tab, false);
  const reversed = await tab.evaluate(`(() => {
    const label = document.querySelector('.w-dock-label');
    for (const motion of label.getAnimations()) motion.finish();
    const opacity = () => Number(getComputedStyle(label).opacity);
    const dispatch = type => face.dispatchEvent(new PointerEvent(type, {
      bubbles:true, pointerType:'mouse', pointerId:window.mouseId, relatedTarget:document.body,
      clientX:${point.x}, clientY:${point.y}
    }));
    dispatch('pointerout');
    const fade = label.getAnimations().find(a=>a.transitionProperty === 'opacity');
    if (!fade) return false;
    fade.currentTime = fade.effect.getComputedTiming().duration / 2;
    const halfway = opacity();
    dispatch('pointerover');
    const resumed = opacity();
    for (const motion of label.getAnimations()) motion.finish();
    return halfway > 0 && halfway < 1 && Math.abs(resumed-halfway)<.01 &&
      opacity() === 1 && label.isConnected;
  })()`);
  assert.ok(reversed);
  await move(2,2);
  await tab.waitFor("!document.querySelector('.w-dock-label') && face.title === 'Launch'");
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await move(point.x,point.y);
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
  await move(2,2);
  assert.equal(await tab.evaluate("!!document.querySelector('.w-dock-label')"),false);
});

test('a wider name crossing from the far end keeps its dock caption attached', async t => {
  const tab = await dockFixture(t, '');
  const points = await tab.evaluate(`(async () => {
    const [bottom, side] = document.querySelectorAll('.w-chrome-body');
    side.style.display = 'none';
    bottom.style.cssText = 'position:absolute;bottom:12px;right:12px;margin:0';
    const host = bottom.closest('.ts-tl-host');
    host.style.cssText += 'width:400px;height:320px;flex:none';
    for (const tile of bottom.querySelectorAll('.w-magnify')) tile.style.setProperty('--grow','.3');
    const buttons = [...bottom.querySelectorAll('button')];
    buttons[0].setAttribute('aria-label','Workspace settings');
    buttons.at(-1).setAttribute('aria-label','Mail');
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    return [buttons.at(-1), buttons[0]].map(button => {
      const box = button.getBoundingClientRect();
      return {x:box.left+box.width/2, y:box.top+box.height/2};
    });
  })()`);
  for (const [i, name] of ['Mail','Workspace settings'].entries()) {
    if (i) await tab.evaluate(`(() => {
      const face = document.querySelector('.w-magnify button');
      const label = document.querySelector('.w-dock-label');
      window.gaps = [];
      function sample() {
        if (label.textContent === 'Workspace settings') {
          gaps.push(face.getBoundingClientRect().top - label.getBoundingClientRect().bottom);
        }
        window.sampling = requestAnimationFrame(sample);
      }
      sample();
    })()`);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved', ...points[i]});
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === " + JSON.stringify(name), {timeout:3000});
    await settledDock(tab, false);
  }
  const gaps = await tab.evaluate('cancelAnimationFrame(sampling); gaps');
  assert.ok(gaps.length && gaps.every(gap => Math.abs(gap - 12) < 1), JSON.stringify(gaps));
});

test('a wide dock caption clears the outgoing face without dipping on a fast reversal', async t => {
  const tab = await dockFixture(t);
  const point = await tab.evaluate(`(() => {
    const lane = document.querySelector('.w-drag-run');
    lane.closest('.w-chrome-body').style.marginTop = '180px';
    lane.setAttribute('data-reorder','');
    for (const tile of lane.querySelectorAll('.w-magnify')) {
      tile.style.setProperty('--grow','1.5');
      tile.querySelector('button').setAttribute('aria-description','Switch to Conversation about shared files');
    }
    const box = lane.children[2].getBoundingClientRect();
    return {x:box.x + box.width/2, y:box.y + box.height/2};
  })()`);
  await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
  await settledDock(tab, false);
  await tab.waitFor("document.querySelector('.w-dock-label span')?.textContent === 'App 2'");
  const samples = await tab.evaluate(`(async () => {
    const label = document.querySelector('.w-dock-label');
    await Promise.all(label.getAnimations().map(a => a.finished));
    const lane = document.querySelector('.w-drag-run');
    const buttons = lane.querySelectorAll('button');
    const frames = new Map();
    let id = 0, now = performance.now();
    const request = window.requestAnimationFrame, cancel = window.cancelAnimationFrame;
    window.requestAnimationFrame = fn => { frames.set(++id, fn); return id; };
    window.cancelAnimationFrame = key => frames.delete(key);
    performance.now = () => now;
    const samples = [];
    try {
      for (const index of [3,2]) {
        const box = lane.children[index].getBoundingClientRect();
        buttons[index].dispatchEvent(new PointerEvent('pointerover', {bubbles:true, pointerType:'mouse',
          clientX:box.x + box.width/2, clientY:box.y + box.height/2}));
        for (const elapsed of [1,8,8,16,300]) {
          now += elapsed;
          const batch = [...frames.values()];
          frames.clear();
          for (const frame of batch) frame(now);
          const a = label.getBoundingClientRect();
          const b = buttons[2].getBoundingClientRect(), c = buttons[3].getBoundingClientRect();
          samples.push({name:label.firstChild.textContent, index, y:a.bottom,
            spans:a.left < b.right && a.right > c.left, gap:Math.min(b.top,c.top) - a.bottom});
        }
      }
      return samples;
    } finally {
      delete performance.now;
      window.requestAnimationFrame = request;
      window.cancelAnimationFrame = cancel;
    }
  })()`);
  for (const sample of samples) {
    assert.equal(sample.name, 'App ' + sample.index, JSON.stringify(samples));
    assert.ok(sample.spans && sample.gap >= 11, JSON.stringify(sample));
    assert.ok(Math.abs(sample.y - samples.at(-1).y) <= 1, JSON.stringify(samples));
  }
});

test('a dock face moving under the pointer carries its caption on the same frame', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const box = row.children[2].getBoundingClientRect();
      return {x:box.x + box.width/2, y:box.y + box.height/2};
    })()`);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', ...point});
    await settledDock(tab, vertical);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'");
    const drift = await tab.evaluate(`(async () => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const box = row.children[0].getBoundingClientRect();
      // A fast sweep through padding reaches the lane before a boundary
      // event for the growing button. Check the very next painted frame.
      row.dispatchEvent(new PointerEvent('pointermove', {bubbles:true, pointerType:'mouse',
        clientX:box.x + box.width/2, clientY:box.y + box.height/2}));
      await new Promise(requestAnimationFrame);
      const label = document.querySelector('.w-dock-label');
      const a = label.getBoundingClientRect();
      const b = [...row.querySelectorAll('button')].find(el=>el.ariaLabel === label.textContent).getBoundingClientRect();
      return Math.abs(${vertical} ? a.y + a.height/2 - b.y - b.height/2 : a.x + a.width/2 - b.x - b.width/2);
    })()`);
    assert.ok(drift < 1, 'dock caption drift in pixels: ' + drift);
  }
});

test('dock hover follows distance on both axes without moving its layout or swallowing the press', async t => {
  const tab = await dockFixture(t);
  for (const vertical of [false, true]) {
    const point = await tab.evaluate(`(() => {
      const el = document.querySelectorAll('.w-drag-run')[+${vertical}].children[2];
      const badge = document.createElement('span');
      badge.className = 'w-badge tone-accent';
      el.querySelector('button').appendChild(badge);
      const r = el.getBoundingClientRect();
      return {x: r.x + r.width / 2, y: r.y + r.height / 2, size: sizes(${vertical})[2],
        badge:badge.getBoundingClientRect().height};
    })()`);
    const move = async delta => {
      await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved',
        x: point.x + (vertical ? 0 : delta), y: point.y + (vertical ? delta : 0)});
      return settledDock(tab, vertical);
    };
    const middle = await move(0);
    assert.equal(await tab.evaluate(`(async () => {
      await new Promise(resolve=>setTimeout(resolve,220));
      return document.querySelector('.w-dock-label')?.textContent;
    })()`), 'App 2');
    assert.deepEqual(await tab.evaluate(`(async () => {
      const lanes = document.querySelectorAll('.w-drag-run');
      const tile = lanes[+${vertical}].children[2];
      const rect = tile.getBoundingClientRect;
      let reads = 0;
      tile.getBoundingClientRect = function() { reads++; return rect.call(this); };
      try {
        lanes[+!${vertical}].parentElement.dispatchEvent(new Event('scroll'));
        await new Promise(requestAnimationFrame);
        return [document.querySelector('.w-dock-label')?.textContent, reads];
      } finally { delete tile.getBoundingClientRect; }
    })()`), ['App 2', 0], 'scrolling another pane leaves the dock at rest');
    // A warm tooltip should cross a gutter without another dwell or entrance.
    const sweep = await tab.evaluate(`(async () => {
      const row = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const from = row.children[2].querySelector('button');
      const to = row.children[3].querySelector('button');
      const label = document.querySelector('.w-dock-label');
      const over = (a,b) => {
        const r = b.getBoundingClientRect();
        const init = {bubbles:true,pointerType:'mouse',clientX:r.x+r.width/2,clientY:r.y+r.height/2};
        a.dispatchEvent(new PointerEvent('pointerout',{...init,relatedTarget:b}));
        b.dispatchEvent(new PointerEvent('pointerover',{...init,relatedTarget:a}));
      };
      over(from,row);
      // The destination may still be moving. Its outer padding can
      // receive the first hit before the actual button reaches it.
      over(row,to.parentElement);
      await new Promise(requestAnimationFrame);
      // Read the moving faces, including the first frame with the new name.
      // A label easing from the old tile can point to the wrong app for several frames.
      let drift = 0;
      for (let frame = 0; frame < 5; ++frame) {
        const a = label.getBoundingClientRect(), b = to.getBoundingClientRect();
        const along = ${vertical} ? a.y + a.height/2 - b.y - b.height/2 : a.x + a.width/2 - b.x - b.width/2;
        const gap = ${vertical} ? a.left - b.right : b.top - a.bottom;
        drift = Math.max(drift, Math.abs(along), Math.abs(gap - 12));
        await new Promise(requestAnimationFrame);
      }
      const result = [label?.isConnected, label?.textContent, from.title, to.title, drift];
      over(to,from);
      return result;
    })()`);
    assert.ok(sweep[4] < 1, 'dock label drift in pixels: ' + sweep[4]);
    assert.deepEqual(sweep.slice(0, 4), [true,'App 3','Launch','']);
    await move(0);
    assert.ok(middle[2] > middle[1] && middle[1] > point.size, JSON.stringify(middle));
    assert.ok(Math.abs(middle[1] - middle[3]) < 0.1);
    assert.equal(await tab.evaluate(`document.elementFromPoint(${point.x},${point.y}).closest('button')?.textContent`), '2');
    assert.ok(await tab.evaluate(`(() => {
      const run = document.querySelectorAll('.w-drag-run')[+${vertical}];
      return [run.children[0], run.children[4]].every(item => {
        const button = item.querySelector('button');
        const r = button.getBoundingClientRect();
        return document.elementFromPoint(r.left + r.width/2, r.top + r.height/2)?.closest('button') === button;
      });
    })()`), 'the wave keeps end icons visible');
    const light = () => tab.evaluate(`(() => {
      const tile = document.querySelectorAll('.w-drag-run')[+${vertical}].children[2].querySelector('.w-magnify');
      return getComputedStyle(tile, '::before').backgroundImage;
    })()`);
    const centreLight = await light();
    assert.match(centreLight, /radial-gradient/);
    const between = await move(12);
    assert.notEqual(await light(), centreLight);
    assert.ok(between[2] < middle[2] && between[3] > middle[3]);
    const back = await move(0);
    assert.deepEqual(back, middle);
    const tracking = await tab.evaluate(`(async () => {
      const run = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const item = run.children[2];
      const button = item.querySelector('button');
      const rect = item.getBoundingClientRect;
      let reads = 0;
      item.getBoundingClientRect = function() { reads++; return rect.call(this); };
      // Use real browser frames, but sample the wave at a known interval.
      // Starting a fresh wave samples performance.now() between frames.
      // Keep both clocks together even if a worker stalls during the sweep.
      const request = window.requestAnimationFrame;
      let now = performance.now();
      Object.defineProperty(performance, 'now', {configurable:true, value:() => now});
      window.requestAnimationFrame = callback => request.call(window, () => callback(now));
      const tick = (step = 1000 / 60) => {
        now += step;
        return new Promise(requestAnimationFrame);
      };
      const move = (name, delta) => button.dispatchEvent(new PointerEvent(name, {
        bubbles:true, pointerType:'mouse',
        clientX:${point.x} + (${vertical} ? 0 : delta), clientY:${point.y} + (${vertical} ? delta : 0)
      }));
      try {
        for (const delta of [4,8,12,8,4,0]) { move('pointermove', delta); await tick(); }
        const sweepReads = reads;
        move('pointerout', 0);
        await tick();
        const returning = sizes(${vertical})[2];
        move('pointerover', 0);
        await tick();
        const resumed = sizes(${vertical})[2];
        await tick(1000);
        const peak = sizes(${vertical})[2];
        const badge = button.querySelector('.w-badge').getBoundingClientRect().height;
        // Leave with the far tile still on its way up. No face should
        // get larger after the pointer has cleared the shelf.
        move('pointermove', ${(point.size + 4) * 2});
        await tick(1000/144);
        const exit = sizes(${vertical});
        move('pointerout', 0);
        await tick(1000/144);
        const next = sizes(${vertical});
        await tick(1000);
        const rested = sizes(${vertical})[2];
        return {sweepReads, returning, resumed, peak, rested, badge, exit, next};
      } finally {
        delete performance.now;
        window.requestAnimationFrame = request;
        delete item.getBoundingClientRect;
        move('pointerover', 0);
      }
    })()`);
    assert.ok(Math.abs(tracking.badge - point.badge) < .1, 'the badge follows its corner at resting size');
    assert.ok(tracking.next.every((size,i) => size <= tracking.exit[i] + .01), JSON.stringify(tracking));
    assert.equal(tracking.peak, middle[2], 're-entry completes the lift');
    assert.equal(tracking.rested, point.size, 'a long frame completes the return');
    assert.equal(tracking.sweepReads, 0, 'moving across a stable shelf reuses resting geometry');
    assert.ok(tracking.returning > point.size && tracking.resumed > tracking.returning &&
      tracking.resumed < middle[2], 'reversing a return keeps the partial lift');
    assert.deepEqual(await settledDock(tab, vertical), middle);
    for (const direction of [-1, 1]) {
      const delta = direction * (point.size + 4) * 2;
      const edge = await move(delta);
      const index = direction < 0 ? 0 : 4;
      assert.ok(edge[index] > point.size);
      const hits = await tab.evaluate(`(() => {
        const tile = document.querySelectorAll('.w-drag-run')[+${vertical}].children[${index}].querySelector('button');
        const r = tile.getBoundingClientRect();
        return [0.15, 0.85].every(f => document.elementFromPoint(
          r.left + r.width * f, r.top + r.height * f)?.closest('button') === tile);
      })()`);
      assert.ok(hits, 'the enlarged end button stays reachable');
    }
    // A grip reached from the last magnified item must stay under
    // the pointer until pressed. The status marker follows the same tile.
    const grip = await tab.evaluate(`(() => {
      const run = document.querySelectorAll('.w-drag-run')[+${vertical}];
      const tile = run.children[4];
      const face = tile.querySelector('button').getBoundingClientRect();
      const mark = tile.querySelector('rect').getBoundingClientRect();
      const rect = run.querySelector('.w-drawing[data-drag-start]').getBoundingClientRect();
      return {x:rect.x+rect.width/2, y:rect.y+rect.height/2,
        outside: ${vertical} ? mark.right <= face.left : mark.top >= face.bottom};
    })()`);
    assert.ok(grip.outside, 'the running mark clears the face');
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:grip.x, y:grip.y});
    await settledDock(tab, vertical);
    assert.ok(await tab.evaluate(`document.elementFromPoint(${grip.x},${grip.y})?.matches('.w-drawing')`),
      'the resize grip stays under the pointer');
    await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 2, y: 2});
    assert.deepEqual(await settledDock(tab, vertical), Array(5).fill(point.size));
    assert.equal(await tab.evaluate("document.querySelector('.w-dock-label') === null"), true);
    assert.equal(await tab.evaluate("document.querySelectorAll('.w-magnify button[title=Launch]').length"), 10);
    if (!vertical) {
      // Zoom the icons and shrink the available width under a stationary
      // pointer. Buttons at both ends must remain visible and clickable.
      const narrow = await tab.evaluate(`(() => {
        const body = document.querySelector('.w-chrome-body');
        body.style.marginInline = '0';
        for (const tile of body.querySelectorAll('.w-magnify')) tile.style.zoom = '1.25';
        const centre = body.querySelectorAll('.w-layer')[2].getBoundingClientRect();
        return {width:body.offsetWidth, x:centre.left + centre.width / 2, y:centre.top + centre.height / 2};
      })()`);
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:narrow.x, y:narrow.y});
      const wide = await settledDock(tab, vertical);
      await tab.evaluate(`pane.surface.style.maxWidth = '${narrow.width}px'`);
      const tight = await settledDock(tab, vertical);
      assert.ok(tight[2] < wide[2] && tight[2] > point.size * 1.25, JSON.stringify({wide,tight}));
      assert.ok(await tab.evaluate(`(() => {
        const host = pane.surface.getBoundingClientRect();
        const buttons = document.querySelector('.w-chrome-body').querySelectorAll('.w-magnify button');
        let end = host.left;
        return [...buttons].every(button => {
          const r = button.getBoundingClientRect();
          const clear = r.left >= end && r.right <= host.right;
          end = r.right;
          return clear && [.1,.9].every(f => document.elementFromPoint(
            r.x + r.width * f, r.y + r.height / 2)?.closest('button') === button);
        });
      })()`), 'a narrow shelf keeps every app on screen at the chosen icon size');
      await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:2, y:2});
      await settledDock(tab, vertical);
      await tab.evaluate(`(() => {
        pane.surface.style.maxWidth = '';
        const body = document.querySelector('.w-chrome-body');
        body.style.marginInline = '';
        for (const tile of body.querySelectorAll('.w-magnify')) tile.style.zoom = '';
      })()`);
    }
    await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-reduced-motion', value: 'reduce'}]});
    assert.deepEqual(await move(0), Array(5).fill(point.size));
    await tab.send('Emulation.setEmulatedMedia', {features: []});
    await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 2, y: 2});
    await tab.evaluate(`document.querySelectorAll('.w-drag-run')[+${vertical}].querySelectorAll('.w-magnify')
      .forEach(tile => { tile.setAttribute('data-fixed', ''); tile.style.setProperty('--grow', 0); })`);
    assert.deepEqual(await move(0), Array(5).fill(point.size));
    assert.ok(await tab.evaluate(`[...document.querySelectorAll('.w-drag-run')[+${vertical}].children]
      .every(layer => !layer.style.getPropertyValue('--dock-shift'))`), 'a fixed bar skips wave geometry');
    await tab.send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: 2, y: 2});
  }
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
  assert.equal(await tab.evaluate(`(async () => {
    // Keyboard labels are laid out on the next frame, which may be more
    // than 40 ms away on a busy worker. They must be present on that frame.
    await new Promise(requestAnimationFrame);
    return document.querySelector('.w-dock-label')?.textContent;
  })()`), 'App 0');
  const navigate = async (key, code) => {
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key,code:key,windowsVirtualKeyCode:code});
    return tab.evaluate(`(async () => {
      await new Promise(requestAnimationFrame);
      return [document.activeElement.textContent, document.querySelector('.w-dock-label')?.textContent];
    })()`);
  };
  await tab.evaluate("document.querySelectorAll('.w-drag-run')[0].children[1].querySelector('button').disabled=true");
  assert.deepEqual(await navigate('ArrowRight',39), ['2','App 2']);
  assert.deepEqual(await navigate('End',35), ['4','App 4']);
  assert.deepEqual(await navigate('Home',36), ['0','App 0']);
  await tab.evaluate("document.querySelectorAll('.w-drag-run')[1].querySelector('button').focus()");
  assert.deepEqual(await navigate('ArrowDown',40), ['1','App 1']);
  assert.deepEqual(await navigate('ArrowUp',38), ['0','App 0']);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  assert.equal(await tab.evaluate("document.querySelector('.w-dock-label') === null"), true);
  assert.deepEqual(await tab.evaluate(`(() => {
    const lane = document.querySelector('.w-scroll.strip.across');
    lane.style.width = '96px';
    lane.removeAttribute('data-wave-room');
    const wheel = options => lane.querySelector('button').dispatchEvent(
      new WheelEvent('wheel', {bubbles:true, cancelable:true, deltaY:40, ...options}));
    const zoom = wheel({ctrlKey:true});
    const start = lane.scrollLeft;
    const moved = wheel({});
    const at = lane.scrollLeft;
    lane.scrollLeft = lane.scrollWidth;
    return [zoom, start, moved, at, wheel({})];
  })()`), [true, 0, false, 40, true], 'only consume a wheel that moves the dock');
  await tab.evaluate('pane.dispose()');
});

test('long dock titles wrap clear of a magnified app on either side of a narrow screen', async t => {
  const tab = await dockFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:640,deviceScaleFactor:1,mobile:false});
  const move = (x,y) => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x,y});
  for (const edge of ['leading','trailing']) {
    await move(160,10);
    const point = await tab.evaluate(`(async () => {
      const [bar, dock] = document.querySelectorAll('.w-chrome-body');
      bar.hidden = true;
      dock.dataset.edge = '${edge}';
      dock.style.cssText = 'position:absolute;top:90px;margin:0;' + ('${edge}' === 'leading' ? 'left' : 'right') + ':0';
      window.appButton = dock.querySelectorAll('button')[2];
      appButton.setAttribute('aria-label','Planning — Product design for desktop and mobile.pdf');
      await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      const box = appButton.closest('.w-layer').getBoundingClientRect();
      return [box.x + box.width/2, box.y + box.height/2];
    })()`);
    await move(...point);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === appButton.getAttribute('aria-label')", {timeout:5000});
    const result = await tab.evaluate(`(async () => {
      const label = document.querySelector('.w-dock-label');
      await Promise.all(label.getAnimations().map(a => a.finished));
      const face = appButton.getBoundingClientRect();
      const box = label.getBoundingClientRect();
      const text = label.firstElementChild;
      return {clear:'${edge}' === 'leading' ? box.left >= face.right + 10 : box.right <= face.left - 10,
        fits:box.left >= 3 && box.right <= innerWidth - 3 && text.scrollHeight <= text.clientHeight + 1,
        wrapped:box.height > 40, lifted:face.width > appButton.offsetWidth * 1.4};
    })()`);
    assert.deepEqual(result, {clear:true, fits:true, wrapped:true, lifted:true}, edge);
  }
  await tab.evaluate('pane.dispose()');
});

test('dock hover resumes inside the same icon after switching tabs or motion preferences', async t => {
  const tab = await dockFixture(t);
  const [x, y] = await tab.evaluate(`(() => {
    const icon = document.querySelectorAll('.w-magnify button')[2];
    const r = icon.getBoundingClientRect();
    window.lifted = () => icon.getBoundingClientRect().width > r.width * 1.5 &&
      document.querySelector('.w-dock-label')?.textContent === icon.getAttribute('aria-label');
    window.flat = () => Math.abs(icon.getBoundingClientRect().width - r.width) < .1;
    return [r.x + r.width / 2, r.y + r.height / 2];
  })()`);
  const move = dx => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x:x+dx, y});
  const motion = value => tab.send('Emulation.setEmulatedMedia', {
    features:[{name:'prefers-reduced-motion', value}],
  });
  await move(0);
  await tab.waitFor('lifted()');
  const {result:{targetId}} = await tab.send('Target.createTarget', {url:'about:blank'});
  try {
    await tab.waitFor('!document.hasFocus() && flat() && !document.querySelector(".w-dock-label")');
    await tab.send('Page.bringToFront');
    await tab.waitFor('document.hasFocus()');
    await move(1);
    await tab.waitFor('lifted()');
  } finally {
    await tab.send('Target.closeTarget', {targetId});
  }
  await motion('reduce');
  await tab.waitFor('flat()');
  await move(2);
  await tab.waitFor('flat() && document.querySelector(".w-dock-label")');
  await motion('no-preference');
  await tab.waitFor('!matchMedia("(prefers-reduced-motion: reduce)").matches');
  await move(0);
  await tab.waitFor('lifted()');
  await tab.evaluate('pane.dispose()');
});

test('a zoomed desktop keeps dock labels and resize handles with the lifted tiles on every edge', async t => {
  const tab = await dockFixture(t);
  const move = (x,y) => tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x,y});
  for (const edge of ['bottom','top','leading','trailing']) {
    const vertical = edge === 'leading' || edge === 'trailing';
    let restingGap;
    for (const scale of [1,.72,1.25]) {
      const [x,y] = await tab.evaluate(`(async () => {
        document.body.style.cssText = 'transform-origin:top left;transform:scale(${scale})';
        const docks = document.querySelectorAll('.w-chrome-body');
        window.shelf = docks[+${vertical}];
        docks[+!${vertical}].style.display = 'none';
        shelf.dataset.edge = '${edge}';
        shelf.style.cssText = 'position:absolute;margin:0;left:180px;top:130px';
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        window.face = shelf.querySelectorAll('button')[2];
        const box = face.getBoundingClientRect();
        return [box.left + box.width/2, box.top + box.height/2];
      })()`);
      await move(x,y);
      await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 2'", {timeout:3000});
      await settledDock(tab,vertical);
      const result = await tab.evaluate(`(async () => {
        const label = document.querySelector('.w-dock-label');
        await Promise.all(label.getAnimations().map(a => a.finished));
        const icon = face.getBoundingClientRect(), text = label.getBoundingClientRect();
        const last = [...shelf.querySelectorAll('.w-magnify')].at(-1).getBoundingClientRect();
        const grip = shelf.querySelector('[data-drag-start]').getBoundingClientRect();
        const mid = r => ${vertical} ? r.top + r.height/2 : r.left + r.width/2;
        return {
          error:Math.abs(mid(icon)-mid(text)),
          clearance:({bottom:icon.top-text.bottom, top:text.top-icon.bottom,
            leading:text.left-icon.right, trailing:icon.left-text.right})[shelf.dataset.edge],
          gap:(${vertical} ? grip.top-last.bottom : grip.left-last.right)/${scale},
        };
      })()`);
      restingGap ??= result.gap;
      const details = JSON.stringify({edge,scale,restingGap,...result});
      assert.ok(result.error < 1 && Math.abs(result.clearance-12*scale)<1, details);
      assert.ok(Math.abs(result.gap-restingGap)<.5, details);
      await move(5,5);
      await settledDock(tab,vertical);
    }
  }
});

test('a focused dock caption stays attached across resize and live motion changes', async t => {
  const tab = await dockFixture(t);
  const resize = width => tab.send('Emulation.setDeviceMetricsOverride', {width,height:640,deviceScaleFactor:1,mobile:false});
  const motion = value => tab.send('Emulation.setEmulatedMedia', {
    features:[{name:'prefers-reduced-motion',value}],
  });
  const key = (key, code) => tab.send('Input.dispatchKeyEvent', {type:'keyDown',key,code:key,windowsVirtualKeyCode:code});
  await tab.evaluate(`(() => {
    const dock = document.querySelector('.w-chrome-body');
    // Include the app root's reduced-motion rules, as in a mounted shell.
    dock.parentElement.classList.add('w-root');
    dock.style.marginInline = 'auto';
    const buttons = dock.querySelectorAll('button');
    const face = buttons[2];
    const rest = face.getBoundingClientRect().width;
    window.anchored = raised => {
      const label = document.querySelector('.w-dock-label');
      if (!label || label.textContent !== 'App 2' || document.activeElement !== face) return false;
      const icon = face.getBoundingClientRect(), text = label.getBoundingClientRect();
      return (raised ? icon.width > rest * 1.5 : Math.abs(icon.width-rest) < .1) &&
        Math.abs(text.left + text.width/2 - icon.left - icon.width/2) < 1 &&
        Math.abs(icon.top - text.bottom - 12) < 1;
    };
    buttons[1].focus();
  })()`);
  await key('ArrowRight',39);
  await tab.waitFor('anchored(true)', {timeout:3000});
  await tab.evaluate('window.originalLabel = document.querySelector(".w-dock-label"); true');
  await resize(620);
  await tab.waitFor('innerWidth === 620 && anchored(true)', {timeout:3000});
  await motion('reduce');
  await tab.waitFor('anchored(false)', {timeout:3000});
  await resize(760);
  await tab.waitFor('innerWidth === 760 && anchored(false)', {timeout:3000});
  await motion('no-preference');
  await tab.waitFor('anchored(true)', {timeout:3000});
  assert.equal(await tab.evaluate('document.querySelector(".w-dock-label") === originalLabel'), true);
  await key('Escape',27);
  await motion('reduce');
  await resize(640);
  await settledDock(tab, false);
  assert.equal(await tab.evaluate('!!document.querySelector(".w-dock-label")'), false);
  await tab.evaluate('pane.dispose()');
});

test('dock focus lifts the chosen icon under a stationary pointer and hands back on motion', async t => {
  const tab = await dockFixture(t);
  const key = (key, code) => tab.send('Input.dispatchKeyEvent', {type:'keyDown', key, code:key, windowsVirtualKeyCode:code});
  const move = (x, y) => tab.send('Input.dispatchMouseEvent', {type:'mouseMoved', x, y});
  const [x,y,rest] = await tab.evaluate(`(() => {
    window.buttons = [...document.querySelectorAll('.w-magnify button')];
    const r = buttons[0].getBoundingClientRect();
    window.raised = i => buttons[i].getBoundingClientRect().width > r.width * 1.5 &&
      document.querySelector('.w-dock-label')?.textContent === buttons[i].getAttribute('aria-label');
    return [r.x+r.width/2, r.y+r.height/2, r.width];
  })()`);
  await move(x,y);
  await tab.waitFor('raised(0)');
  await tab.evaluate('buttons[0].focus()');
  await key('ArrowRight',39);
  await tab.waitFor('raised(1)');
  await key('End',35);
  await tab.waitFor('raised(4)');
  await move(x+1,y);
  await tab.waitFor('raised(0)');
  assert.equal(await tab.evaluate('document.activeElement === buttons[4]'), true);
  // At the other edge of the gap, Chromium can deliver the motion to
  // the shelf before the first tile slides back under the cursor.
  await key('Home',36);
  await tab.waitFor('raised(0)');
  await key('End',35);
  await tab.waitFor('raised(4)');
  await move(x,y);
  await tab.waitFor('raised(0)');
  assert.equal(await tab.evaluate('document.activeElement === buttons[4]'), true);
  await key('Tab',9);
  await tab.waitFor('raised(5)');
  await key('ArrowDown',40);
  await tab.waitFor('raised(6)');
  await tab.evaluate('document.activeElement.blur()');
  await tab.waitFor("!document.querySelector('.w-layer[style*=dock-lift],.w-dock-label')");
  // Focus left the shelf while the mouse was still inside the first tile.
  await move(x+1,y);
  await tab.waitFor('raised(0)');
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate('buttons[0].focus()');
  await key('ArrowRight',39);
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 1'");
  assert.equal(await tab.evaluate('document.activeElement.getBoundingClientRect().width'), rest);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
  await tab.waitFor("window.dockClicks?.includes('app1')", {timeout:3000});
  assert.ok(await tab.evaluate("!document.querySelector('.w-dock-label') && buttons[1].title === 'Launch'"));
  await tab.evaluate('pane.dispose()');
});

test('crowded docks keep both ends reachable when magnified on every edge', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:'<div class="w-magnify"></div>'});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
  })()`);
  for (const edge of ['bottom','top','leading','trailing']) {
    const side = ['leading','trailing'].includes(edge);
    const start = await tab.evaluate(`(() => {
      const side = ${side};
      const buttons = Array.from({length:20}, (_,i) =>
        '<div class="w-layer"><div class="w-magnify tiled' + (side?' vertical':'') + '" style="--grow:.6">' +
        '<button class="w-btn tile icon-only" aria-label="App '+i+'">'+i+'</button></div></div>').join('');
      const dock = '<div class="w-chrome-body rounded" data-edge="${edge}">' +
        '<div class="w-scroll strip'+(side?'':' across')+'"><div class="'+(side?'w-col':'w-row')+'">' +
        '<div class="w-drag-run">'+buttons+'</div></div></div></div>';
      pane.surface.innerHTML = '<div class="w-row" style="width:300px;height:300px;margin:70px">' +
        (side ? '<div class="w-row" style="align-items:stretch"><div class="w-layer"><div class="w-col">'+
          dock+'</div></div></div>' : dock) + '</div>';
      window.strip = pane.surface.querySelector('.w-scroll');
      const r = strip.getBoundingClientRect();
      window.range = () => side ? strip.scrollHeight-strip.clientHeight : strip.scrollWidth-strip.clientWidth;
      window.at = () => side ? strip.scrollTop : strip.scrollLeft;
      window.hit = index => {
        const el = strip.querySelectorAll('button')[index];
        const box = el.getBoundingClientRect();
        return document.elementFromPoint(box.x+box.width/2,box.y+box.height/2)?.closest('button') === el;
      };
      return {x:r.x+r.width/2, y:r.y+r.height/2, range:range(), first:hit(0)};
    })()`);
    assert.ok(start.first && start.range > 400, edge);
    await tab.send('Input.dispatchMouseEvent', {type:'mouseMoved',x:start.x,y:start.y});
    await tab.waitFor("strip.querySelector('.w-magnify') && [...strip.querySelectorAll('button')].some(b=>b.getBoundingClientRect().width>46)");
    assert.equal(await tab.evaluate('range()'), start.range, edge);
    // Focus an app, then spin the wheel without moving the pointer. The
    // label must leave that app even though it keeps keyboard focus.
    await tab.evaluate("strip.querySelector('button').focus()");
    const key = side ? 'ArrowDown' : 'ArrowRight';
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key,windowsVirtualKeyCode:side?40:39});
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 1'");
    await tab.evaluate(`window.offsets = []; strip.addEventListener('scroll', () => offsets.push(at()));
      window.slotReads = 0;
      for (const slot of strip.querySelectorAll('.w-layer')) {
        const rect = slot.getBoundingClientRect;
        slot.getBoundingClientRect = function() { slotReads++; return rect.call(this); };
      }`);
    const wheel = () => tab.send('Input.dispatchMouseEvent', {type:'mouseWheel',x:start.x,y:start.y,deltaX:0,deltaY:100});
    await wheel();
    await wheel();
    await tab.waitFor('offsets.includes(200)');
    assert.ok(await tab.evaluate('offsets.some(x=>x>0 && x<200)'), edge);
    assert.deepEqual(await tab.evaluate(`[document.activeElement.textContent,
      document.querySelector('.w-dock-label')?.textContent === 'App 1']`), ['1',false], edge);
    // After the fling the name and largest face must follow the pointer,
    // even though the keyboard target is still at the start of the strip.
    await tab.waitFor(`(() => {
      const hit = document.elementFromPoint(${start.x}, ${start.y})?.closest('button');
      if (!hit || document.querySelector('.w-dock-label')?.textContent !== hit.getAttribute('aria-label')) return false;
      const size = hit.getBoundingClientRect().width;
      return size > 46 && [...strip.querySelectorAll('button')].every(b => b.getBoundingClientRect().width <= size);
    })()`);
    assert.ok(await tab.evaluate('slotReads <= strip.querySelectorAll(".w-layer").length + offsets.length * 2'), edge + ': remeasured the whole dock while scrolling');
    // Queue several detents in the same frame, then reverse before
    // any of that travel becomes visible. The first step back must win.
    await tab.evaluate(`(() => {
      for (const deltaY of [100,100,100,-100]) {
        strip.dispatchEvent(new WheelEvent('wheel',{bubbles:true,cancelable:true,
          clientX:${start.x},clientY:${start.y},deltaY}));
      }
    })()`);
    await tab.waitFor('offsets.at(-1) === 100', {timeout:4000});
    await wheel();
    await tab.waitFor('offsets.at(-1) === 200', {timeout:4000});
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
    await tab.evaluate('offsets.length = 0');
    await wheel();
    await tab.waitFor('offsets.includes(300)');
    assert.deepEqual(await tab.evaluate('offsets'), [300], edge);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseWheel',x:start.x,y:start.y,deltaX:-1,deltaY:60});
    await tab.waitFor('at() === 360');
    await tab.send('Input.dispatchMouseEvent',{type:'mouseWheel',x:start.x,y:start.y,deltaX:2,deltaY:-60});
    await tab.waitFor('at() === 300');
    const page = (key, code) => tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key,windowsVirtualKeyCode:code});
    await page('PageDown',34);
    const focused = await tab.evaluate('Number(document.activeElement.textContent)');
    assert.ok(focused > 1 && focused < 19 && await tab.evaluate('hit('+focused+')'), edge);
    await page('PageUp',33);
    assert.deepEqual(await tab.evaluate('[document.activeElement.textContent,hit(1)]'), ['1',true], edge);
    // Page navigation scrolled a different face under the stationary
    // mouse. With no wave, the caption still belongs to keyboard focus.
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 1'");
    await tab.evaluate('new Promise(resolve=>setTimeout(resolve,260))');
    assert.equal(await tab.evaluate("document.querySelector('.w-dock-label')?.textContent"), 'App 1', edge);
    const face = await tab.evaluate(`(() => {
      const r = strip.querySelectorAll('button')[3].getBoundingClientRect();
      return {x:r.x+r.width/2,y:r.y+r.height/2};
    })()`);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...face});
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 3'");
    assert.equal(await tab.evaluate('document.activeElement.textContent'), '1', edge);
    await page('Home',36);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 0'");
    await tab.evaluate('strip.scrollTo({left:range(),top:range(),behavior:"instant"})');
    await tab.waitFor("!document.querySelector('.w-dock-label')");
    assert.equal(await tab.evaluate('document.activeElement.textContent'), '0', edge);
    await tab.send('Emulation.setEmulatedMedia', {features:[]});
    await tab.evaluate("strip.querySelector('button').focus()");
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'End',code:'End',windowsVirtualKeyCode:35});
    await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:2,y:2});
    await tab.waitFor("!strip.querySelector('.w-layer[style*=dock-lift]')");
    assert.deepEqual(await tab.evaluate('[document.activeElement.textContent,hit(19),range()]'), ['19',true,start.range], edge);
    // Reclaim the already focused endpoint after scrolling it out of sight.
    // Run the top strip in reverse to exercise negative scrollLeft too.
    const rtl = edge === 'top';
    await tab.evaluate(`strip.dir = '${rtl ? 'rtl' : 'ltr'}'; strip.scrollTo({left:0,top:0,behavior:'instant'})`);
    await page('End',35);
    await tab.waitFor("hit(19) && document.querySelector('.w-dock-label')?.textContent === 'App 19'", {timeout:3000});
    await page('Home',36);
    await tab.waitFor('hit(0) && at() === 0', {timeout:3000});
    const forward = side ? 'ArrowDown' : rtl ? 'ArrowLeft' : 'ArrowRight';
    const back = side ? 'ArrowUp' : rtl ? 'ArrowRight' : 'ArrowLeft';
    const width = await tab.evaluate(`(() => {
      const side = ${side};
      window.clearance = () => {
        const b = document.activeElement.getBoundingClientRect(), r = strip.getBoundingClientRect();
        return side ? Math.min(b.top-r.top,r.bottom-b.bottom) : Math.min(b.left-r.left,r.right-b.right);
      };
      const slot = strip.querySelector('.w-layer');
      return side ? slot.offsetHeight : slot.offsetWidth;
    })()`);
    const advance = () => page(forward, side ? 40 : rtl ? 37 : 39);
    for (let i = 0; i < 4; i++) await advance();
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 4' && clearance() > 24", {timeout:3000});
    // Reverse before the compositor can move. The abandoned key must
    // not pull the focus ring towards the middle afterwards.
    await tab.evaluate(`(() => {
      for (const key of ['${forward}','${back}']) document.activeElement.dispatchEvent(
        new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
    })()`);
    await tab.evaluate('new Promise(resolve=>setTimeout(resolve,240))');
    assert.deepEqual(await tab.evaluate('[document.activeElement.textContent,at()]'), ['4',0], edge);
    await advance();
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'App 5' && clearance() >= 24", {timeout:3000});
    await tab.evaluate('new Promise(resolve=>setTimeout(resolve,240))');
    const [distance, gap, size] = await tab.evaluate('[Math.abs(at()),clearance(),document.activeElement.getBoundingClientRect().width]');
    assert.ok(distance > 0 && distance <= width + 1 && gap >= 24 && size > width, edge + ': ' + [distance, gap, size]);
  }
  await tab.evaluate('pane.dispose()');
});

test('document sections adapt to their own window and keep long notes scrollable', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-nav-content" data-kind="document" style="width:520px">' +
      '<div class="w-scroll fill"><div class="w-page" data-layout-page><div class="w-col" style="gap:14px">' +
      '<div style="height:128px">Q3 plan</div><div class="w-col" style="gap:14px"><hr class="w-rule">' +
      '<details class="w-disclosure dense" open><summary class="w-disclosure-header">Sub-notes</summary>' +
      '<div class="w-disclosure-body">' + ['Standups','Interviews'].map(title =>
        '<div class="w-list-row interactive"><div class="w-row-main"><div class="w-row-title-line">' +
        title + '</div><div class="w-row-sub">Notes from the team</div></div></div>').join('') +
      '</div></details><textarea class="w-input" style="height:46px"></textarea></div></div></div></div></div>';
    window.pane = document.querySelector('.w-nav-content');
    window.scroller = pane.firstChild;
    window.reply = pane.querySelector('textarea');
    window.resizeNote = height => {
      pane.style.height = height + 'px';
      return reply.getBoundingClientRect().bottom - scroller.getBoundingClientRect().top;
    };
  })()`);
  const [short, middle, tall, targets] = await tab.evaluate(`[
    resizeNote(386), resizeNote(480), resizeNote(620),
    [...pane.querySelectorAll('.w-list-row')].every(row=>row.offsetHeight >= 44)
  ]`);
  assert.ok(short <= 386 && short < middle && middle < tall && targets);
  await tab.evaluate(`resizeNote(300);
    const list = pane.querySelector('.w-disclosure-body');
    for (let i = 0; i < 12; i++) list.append(list.firstChild.cloneNode(true));
    reply.focus();`);
  await tab.send('Input.insertText', {text:'Ready for review'});
  await tab.waitFor(`reply.getBoundingClientRect().bottom <= scroller.getBoundingClientRect().bottom`);
  assert.deepEqual(await tab.evaluate('[reply.value, scroller.scrollTop > 0, pane.scrollTop]'), ['Ready for review',true,0]);
});

test('a narrow desktop keeps page gutters, card actions and disclosure rows aligned', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setDeviceMetricsOverride', {width:390,height:568,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-page" data-layout-page style="width:320px">' +
      '<div class="w-grid" style="--grid-min:8rem">' +
      '<section class="w-card interactive">Folder<div class="w-hover-toolbar">' +
      '<button class="w-btn plain icon-only">○</button></div></section><section class="w-card">File</section></div>' +
      '<div class="w-list-row"><span class="w-row-icon">+</span><div class="w-row-main">Invite people</div>' +
      '<span class="w-row-chevron">›</span></div></div>';
    const box = selector => document.querySelector(selector).getBoundingClientRect();
    const grid = box('.w-grid'), page = box('.w-page'), action = box('button');
    const row = box('.w-row-main');
    const columns = box('section').right < box('section + section').left;
    const aligned = box('.w-row-icon').right < row.left && row.right < box('.w-row-chevron').left;
    const target = document.elementFromPoint(action.x + 5, action.y + 5);
    document.querySelector('.w-page').style.width = '130px';
    return [grid.left > page.left, grid.right < page.right, columns, aligned,
      action.width >= 44 && action.height >= 44 && target === document.querySelector('button'),
      box('section').right <= box('.w-grid').right];
  })()`);
  assert.deepEqual(result, [true,true,true,true,true,true]);
});

test('a selected tile keeps its tint and only the tile itself depresses', async t => {
  const tab = await fixture(t, null, {}, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const [tile, corner] = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-grid" style="--tilo-selected:blue;--tilo-selected-hover:navy;' +
      '--tilo-hover:gray;--tilo-press:black;--tilo-fade:100ms;--tilo-move:200ms;--tilo-settle:ease">' +
      '<section class="w-card interactive selected" style="height:140px;width:220px">Workshop' +
      '<div class="w-hover-toolbar"><button class="w-btn icon-only">Deselect</button></div></section></div>';
    const card = document.querySelector('section');
    window.tileState = async () => {
      const style = getComputedStyle(card);
      await Promise.all(card.getAnimations().map(a => a.finished));
      return [style.backgroundColor, style.scale];
    };
    return [card, card.querySelector('button')].map(el => {
      const r = el.getBoundingClientRect();
      return {x:r.left+r.width/2,y:r.top+r.height/2};
    });
  })()`);
  const mouse = (type, point) => tab.send('Input.dispatchMouseEvent', {type,...point,button:'left',clickCount:1});
  await mouse('mouseMoved', corner);
  const hovered = await tab.evaluate('tileState()');
  assert.deepEqual(hovered, ['rgb(0, 0, 128)', 'none']);
  await mouse('mousePressed', corner);
  assert.deepEqual(await tab.evaluate('tileState()'), hovered);
  await mouse('mouseReleased', corner);
  await mouse('mouseMoved', tile);
  await mouse('mousePressed', tile);
  const [tint, scale] = await tab.evaluate('tileState()');
  assert.equal(tint, hovered[0]);
  assert.ok(Number(scale) < 1);
  await mouse('mouseReleased', tile);
  assert.deepEqual(await tab.evaluate('tileState()'), hovered);
});

test('file grid keys follow resized rows without opening files or taking toolbar keys', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      window.actions = [];
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-grid" style="--grid-min:120px;width:400px">' +
        Array.from({length:8}, (_,i) =>
          '<section class="w-card interactive" tabindex="0" data-k="file' + i + '" data-ev="activate">' +
          'File ' + i + '<button data-k="select' + i + '" data-ev="activate">Select</button></section>'
        ).join('') + '</div>'});
    }
    export function web_act(handle, raw) {
      window.actions.push(JSON.parse(raw).key);
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/files',
        appId:'so.tilo.file-explorer', client:{onChanges(){return () => {}; }}, onReady});
    });
    window.grid = document.querySelector('.w-grid');
    grid.firstElementChild.focus();
  })()`);
  const press = async (key, expected, modifiers = 0) => {
    for (const type of ['keyDown','keyUp']) await tab.send('Input.dispatchKeyEvent', {type,key,code:key,modifiers});
    assert.equal(await tab.evaluate('document.activeElement.dataset.k'), expected);
  };
  await press('ArrowRight','file1');
  await press('ArrowDown','file4');
  await press('End','file5');
  await press('ArrowRight','file5');
  await press('Home','file3');
  await tab.evaluate("grid.style.width='260px'; grid.dir='rtl'");
  await press('ArrowUp','file1');
  await press('ArrowRight','file0');
  await press('End','file7',2);
  await press('Home','file0',2);
  await tab.evaluate('grid.querySelector("button").focus()');
  await press('ArrowDown','select0');
  assert.deepEqual(await tab.evaluate('window.actions'), []);
  await tab.evaluate('grid.firstElementChild.focus()');
  await press('Enter','file0');
  assert.deepEqual(await tab.evaluate('window.actions'), ['file0']);
});

test('dock samples and standalone status glyphs follow live icon metrics without resizing controls', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const glyph = '<svg class="tilo-glyph" stroke="currentColor" viewBox="0 0 24 24">' +
      '<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/></svg>';
    const icon = (size, tone) => '<span class="w-icon ' + tone + '" data-icon-size="' + size + '">' + glyph + '</span>';
    const row = document.body.appendChild(document.createElement('div'));
    row.className = 'w-row';
    row.innerHTML = icon('small','secondary') + icon('regular','') + icon('large','tone-warning') +
      icon('regular','app-tile') + '<button class="w-btn icon-only">' + glyph + '</button>';
    const widths = () => Array.from(row.children, e => e.getBoundingClientRect().width);
    const initial = widths();
    const button = initial.pop();
    row.style.cssText = '--tilo-icon-sm:17px;--tilo-icon-md:22px;--tilo-icon-lg:28px;' +
      '--tilo-icon-sm-stroke:1.4px;--tilo-text-dim:#676767;--tilo-warning:#a35400';
    const changed = widths();
    await Promise.all(row.getAnimations({subtree:true}).map(a => a.finished));
    const ink = [...row.querySelectorAll('svg')].map(svg => getComputedStyle(svg));
    const clock = [...row.querySelector('svg').children].every(part =>
      getComputedStyle(part).vectorEffect === 'non-scaling-stroke');
    return [initial, changed.pop() === button, changed, clock, ink[0].strokeWidth, ink[0].color, ink[2].color];
  })()`);
  assert.deepEqual(result, [[14,20,24,20],true,[17,22,28,22],true,'1.4px','rgb(103, 103, 103)','rgb(163, 84, 0)']);
});

test('an inspector keeps short facts inline and a long path clear of Copy in either direction', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const list = document.body.appendChild(document.createElement('dl'));
    list.className = 'w-props';
    list.style.width = '220px';
    list.innerHTML = '<div class="w-prop-row"><dt>Items shown</dt><dd>8</dd></div>' +
      '<div class="w-prop-row"><dt>Location</dt><dd>~/Workshop/' + 'November'.repeat(7) +
      '<button class="w-btn plain icon-only w-prop-copy" aria-label="Copy Location"></button></dd></div>';
    const [count,path] = list.children;
    const rect = el => el.getBoundingClientRect();
    return ['ltr','rtl'].map(dir => {
      list.dir = dir;
      const copy = rect(list.querySelector('button')), value = rect(path.lastChild);
      return rect(count.firstChild).top === rect(count.lastChild).top &&
        value.top >= rect(path.firstChild).bottom && list.scrollWidth <= list.clientWidth &&
        copy.width >= 44 && (dir === 'rtl' ? copy.right <= value.left : copy.left >= value.right);
    });
  })()`);
  assert.deepEqual(result,[true,true]);
});

test('two-line filenames keep the first line whole and the suffix visible through resize and scroll', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const prefix = 'South beach at the last low ';
  const tail = 'tide before sunrise in November';
  const name = prefix + tail + '.jpg';
  const label = '<span class="w-path-lines"><span>' + prefix + '</span><span class="w-path"><span>' +
    tail + '</span><span>.jpg</span></span></span>';
  const html = '<div id="folder" style="width:138px;height:120px;overflow:auto;font:14px/20px monospace">' +
    label.repeat(100) + '</div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/files', appId:'so.tilo.file-explorer', onReady}));
    window.list = pane.surface.querySelector('#folder');
    window.fitsName = row => {
      const first = row.firstElementChild, ext = row.lastElementChild.lastElementChild;
      return row.textContent === ${JSON.stringify(name)} && row.offsetHeight === 40 &&
        first.scrollWidth <= first.clientWidth && ext.scrollWidth === ext.clientWidth &&
        ext.getBoundingClientRect().bottom <= row.getBoundingClientRect().bottom + 1;
    };
  })()`);
  await tab.waitFor('fitsName(list.firstElementChild)', {timeout:4000});
  assert.equal(await tab.evaluate('list.lastElementChild.firstElementChild.textContent'), prefix);
  await tab.evaluate('list.scrollTop = list.scrollHeight');
  await tab.waitFor('fitsName(list.lastElementChild)', {timeout:4000});
  await tab.evaluate('list.style.width = "620px"');
  await tab.waitFor('list.lastElementChild.offsetHeight === 20', {timeout:4000});
  assert.equal(await tab.evaluate('list.lastElementChild.textContent'), name);
  await tab.evaluate('list.scrollTop = 0;list.style.width = "175px"');
  await tab.waitFor('fitsName(list.firstElementChild)', {timeout:4000});
});

test('a touch file grid keeps two columns, folder navigation and selection separate', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:568,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const nav = '<button class="w-btn plain icon-only">←</button>';
    const card = name => '<section class="w-card interactive" tabindex="0"><div class="w-card-body">' +
      '<div class="w-col"><div class="w-drag-source"><div class="w-col">' +
      '<div class="w-row" style="justify-content:center"><span class="w-icon file-preview"></span></div>' +
      '<span class="w-text role-label path multiline">' + name + '</span>' +
      '<div class="w-row"><span>CSV</span><span>46 kB</span></div></div></div></div></div><div class="w-hover-toolbar">' +
      '<button class="w-btn plain icon-only">○</button></div></section>';
    document.body.innerHTML = '<div class="w-nav-content" data-kind="grid" style="height:568px">' +
      '<div class="w-col" style="flex:1"><div class="w-row" style="padding:10px;gap:10px">' + nav.repeat(3) +
      '<div class="w-col" style="flex:1"><nav class="w-breadcrumb"><button class="w-bc-seg">Files</button>' +
      '<span class="w-bc-sep"><svg class="tilo-glyph"></svg></span><span class="w-bc-seg current">Workshop</span>' +
      '</nav></div>' + nav + '</div><div class="w-scroll"><div class="w-col" style="padding:24px">' +
      '<div class="w-grid" style="--grid-min:8rem">' +
      card('<span class="w-path-lines"><span>Budget for </span><span class="w-path"><span>November workshop</span><span>.csv</span></span></span>') +
      card('Draft.csv').repeat(11) + '</div></div></div></div></div>';
    const grid = document.querySelector('.w-grid');
    const crumb = document.querySelector('.w-breadcrumb');
    const boxes = [...grid.children].map(el => el.getBoundingClientRect());
    const controls = [...document.querySelectorAll('button')].slice(0,6).every(button => {
      const b = button.getBoundingClientRect();
      return b.width >= 44 && b.height >= 44 && document.elementFromPoint(b.left+5,b.top+5) === button;
    });
    const art = grid.querySelector('.file-preview');
    const clear = [null, 'preview', 'large'].every(size => {
      if (size) art.dataset.iconSize = size;
      const box = art.getBoundingClientRect();
      return box.width > 0 && box.right < grid.querySelector('button').getBoundingClientRect().left &&
        (size !== 'large' || box.width === 24);
    });
    art.removeAttribute('data-icon-size');
    const [long, short] = grid.querySelectorAll('.w-text.path');
    const [size, other] = grid.querySelectorAll('.w-text.path + .w-row');
    const suffix = long.querySelector('.w-path > :last-child');
    const ext = suffix.getBoundingClientRect();
    if (ext.top < long.getBoundingClientRect().top + short.offsetHeight - 1 ||
        ext.right > boxes[0].right || suffix.scrollWidth > suffix.clientWidth ||
        ext.bottom > size.getBoundingClientRect().top ||
        size.getBoundingClientRect().top !== other.getBoundingClientRect().top) {
      throw Error('A wrapped name hid the suffix or displaced the sizes');
    }
    return {paired:boxes[0].top === boxes[1].top && boxes[2].top > boxes[1].bottom,
      controls, path:crumb.clientWidth === crumb.scrollWidth,
      clear};
  })()`);
  assert.deepEqual(result, {paired:true, controls:true, path:true, clear:true});
});

test('keyboard focus stays on a visible document tool through paging and resize', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = '<header class="w-nav-head" style="width:235px"><div class="w-toolbar">' +
    Array.from({length:9}, (_, i) => '<button class="w-btn icon-only" style="height:32px"' +
      (i === 2 ? ' disabled' : '') + '>' + i + '</button>').join('') +
    '</div></header><textarea>Draft stays here</textarea>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.retired = new AbortController();
    window.selected = true;
    const peer = {workspace:'studio',userPublicKey:'reader',actions:{retired:retired.signal},
      resourceScope:{workspace:'studio',origin:location.origin,hostDevice:'desk'}};
    const client = {peer, workspace:peer.workspace, onChanges(){}, async read(){return null;}};
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', client, windowBar:{selected:()=>window.selected}, onReady}));
    window.strip = pane.surface.querySelector('.w-toolbar');
    window.tools = [...strip.children];
    window.draft = pane.surface.querySelector('textarea');
    draft.setSelectionRange(2, 6);
    window.calls = 0;
    strip.addEventListener('click', () => calls++);
    window.paintTools = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
    window.shown = i => {
      const b = tools[i], r = b.getBoundingClientRect(), box = strip.getBoundingClientRect();
      return document.activeElement === b && r.left >= box.left - 1 && r.right <= box.right + 1 &&
        b.contains(document.elementFromPoint(r.x + r.width/2, r.y + r.height/2));
    };
  })()`);
  await tab.waitFor("strip.parentElement.hasAttribute('data-paged')");
  const key = async (key, back = false) => {
    const code = {Tab:9, ArrowLeft:37, ArrowRight:39, Home:36, End:35}[key];
    const event = {key,code:key,windowsVirtualKeyCode:code,modifiers:back ? 8 : 0};
    for (const type of ['keyDown','keyUp']) await tab.send('Input.dispatchKeyEvent',{type,...event});
    await tab.evaluate('paintTools()');
  };
  const resize = width => tab.evaluate(`strip.parentElement.style.width='${width}px';paintTools()`);
  await tab.evaluate('tools[0].focus()');
  for (const i of [1,3,4,5,6,7,8]) {
    await key('Tab');
    assert.ok(await tab.evaluate(`shown(${i})`), 'Tab to ' + i);
  }
  for (const i of [7,6,5,4,3,1,0]) {
    await key('Tab', true);
    assert.ok(await tab.evaluate(`shown(${i})`), 'Shift-Tab to ' + i);
  }
  for (const [name,i] of [['End',8], ['ArrowLeft',7], ['Home',0], ['ArrowRight',1], ['ArrowRight',3]]) {
    await key(name);
    assert.ok(await tab.evaluate(`shown(${i})`), name);
  }
  await resize(540);
  await key('End');
  assert.ok(await tab.evaluate('shown(8)'));
  await resize(235);
  assert.ok(await tab.evaluate('shown(8)'), 'narrowed');
  await tab.evaluate('strip.scrollLeft=0;paintTools()');
  await resize(230);
  assert.equal(await tab.evaluate('strip.scrollLeft'), 0, 'manual scroll');
  assert.ok(await tab.evaluate('document.activeElement===tools[8]'));
  const {result:{targetId}} = await tab.send('Target.createTarget', {url:'about:blank'});
  try {
    await tab.waitFor('!document.hasFocus()');
    assert.ok(await tab.evaluate('document.activeElement===tools[8] && strip.scrollLeft===0'));
    await tab.send('Page.bringToFront');
    await tab.waitFor('document.hasFocus()');
    await tab.evaluate('paintTools()');
    assert.ok(await tab.evaluate('document.activeElement===tools[8] && strip.scrollLeft===0'), 'return after manual scroll');
  } finally {
    await tab.send('Target.closeTarget', {targetId});
  }
  // Leave the strip at the first snap stop before resizing. Chromium can
  // restore a previous snap target even if focus has since left the strip.
  await key('Home');
  await tab.evaluate('draft.focus();strip.scrollLeft=0;paintTools()');
  await resize(235);
  assert.ok(await tab.evaluate('document.activeElement===draft && strip.scrollLeft===0'));
  for (const mode of ['disabled', 'inactive', 'retired']) {
    if (mode === 'disabled') await tab.evaluate('tools[8].disabled=true');
    if (mode === 'inactive') await tab.evaluate('window.selected=false');
    if (mode === 'retired') await tab.evaluate('retired.abort()');
    await tab.evaluate('tools[8].focus({preventScroll:true});paintTools()');
    assert.equal(await tab.evaluate('strip.scrollLeft'), 0, mode);
    assert.ok(await tab.evaluate(mode === 'disabled' ? 'document.activeElement===draft' : 'document.activeElement===tools[8]'));
    await tab.evaluate('tools[8].disabled=false;draft.focus();window.selected=true');
  }
  assert.deepEqual(await tab.evaluate('[calls,draft.value,draft.selectionStart,draft.selectionEnd]'),
    [0,'Draft stays here',2,6]);
});

test('narrow document pages reverse to the same tools and keyboard focus follows the column', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = '<header class="w-nav-head" style="width:254px"><div class="w-toolbar">' +
    Array.from({length:11}, (_, i) => '<button class="w-btn icon-only" style="height:32px">' + i + '</button>').join('') +
    '</div></header>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
  })()`);
  await tab.waitFor("!!document.querySelector('.document-tools[data-paged]')");
  for (const dir of ['ltr', 'rtl']) {
    const pages = await tab.evaluate(`(async () => {
      const strip = pane.surface.querySelector('.w-toolbar');
      strip.parentElement.dir = '${dir}';
      const [prev, next] = pane.surface.querySelectorAll('.w-tool-page');
      const tick = () => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      const visible = () => [...strip.children].filter(b => {
        const r = b.getBoundingClientRect();
        return b.contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2));
      }).map(b => b.textContent);
      await tick();
      const path = [visible()];
      for (const page of [next, next, prev, prev]) {
        page.click();
        await tick();
        path.push(visible());
      }
      strip.children[1].focus();
      return path;
    })()`);
    assert.deepEqual(pages[0], ['0','1','2','3','4']);
    assert.deepEqual(pages[2], ['6','7','8','9','10']);
    assert.deepEqual(pages[3], pages[1]);
    assert.deepEqual(pages[4], pages[0]);
    for (const [key, tool] of [['PageDown',pages[1][1]],['PageUp','1']]) {
      await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key});
      assert.equal(await tab.evaluate('document.activeElement.textContent'), tool);
    }
    await tab.evaluate("document.querySelector('.w-toolbar').children[4].disabled = true");
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'PageDown',code:'PageDown'});
    assert.ok(['3','5'].includes(await tab.evaluate('document.activeElement.textContent')));
    await tab.evaluate(`(() => {
      const tools = document.querySelector('.w-toolbar');
      tools.children[4].disabled = false;
      tools.scrollLeft = 0;
    })()`);
  }
  await tab.send('Emulation.setEmulatedMedia', {features:[]});
  await tab.evaluate(`(() => {
    const tools = document.querySelector('.w-toolbar');
    tools.children[1].focus();
    for (let i = 0; i < 2; i++) {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'PageDown', bubbles:true, cancelable:true}));
    }
  })()`);
  await tab.waitFor("document.querySelector('.w-toolbar + .w-tool-page').disabled");
  assert.equal(await tab.evaluate('document.activeElement.textContent'), '7');
});

test('a conversation menu follows its scroller, fits short windows and returns focus to More', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = open => '<div id="threads" style="overflow:auto;height:160px;transform:translateY(8px)">' +
    '<div style="height:600px;padding:100px 0 0 90px">' +
    '<button id="more" data-menu-toggle="thread" aria-label="More">…</button>' +
    (open ? '<div role="menu" class="w-menu-popup w-ctx-popup" data-menu-for="thread">' +
      ['Rename','Share','Archive','Delete'].map(label => '<button class="w-menu-item" role="menuitem">' +
        label + '</button>').join('') + '</div>' : '') + '</div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    const pages = ${JSON.stringify([html(false),html(true)])};
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:pages[0], css:${JSON.stringify(css)}});
    }
    export function web_act(handle, raw) {
      return JSON.stringify({ok:true, body:pages[+(JSON.parse(raw).kind === 'menu_toggle')]});
    }
    export function web_close_app() {}
  `);
  const size = height => tab.send('Emulation.setDeviceMetricsOverride',
    {width:320, height, deviceScaleFactor:1, mobile:false});
  await size(440);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'no-preference'}]});
  const animated = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/assistant', appId:'so.tilo.assistant', client:{onChanges(){return ()=>{};}}, onReady}));
    window.openActions = () => {
      more.focus();
      more.click();
      window.actions = document.querySelector('[role=menu]');
      return actions.getAnimations().map(a => a.transitionProperty);
    };
    return openActions();
  })()`);
  assert.ok(animated.includes('scale') && animated.includes('opacity'));
  await tab.evaluate('Promise.all(actions.getAnimations().map(a => a.finished)).then(() => true)');
  assert.ok(await tab.evaluate(`(() => {
    const r = actions.getBoundingClientRect();
    return r.bottom > threads.getBoundingClientRect().bottom &&
      document.elementFromPoint(r.left + 24, r.bottom - 18).textContent === 'Delete';
  })()`));
  await tab.evaluate('threads.scrollTop = 40');
  await tab.waitFor('Math.abs(actions.getBoundingClientRect().top - more.getBoundingClientRect().bottom - 6) < 1');
  await tab.evaluate('threads.scrollTop = 200');
  await tab.waitFor("getComputedStyle(actions).visibility === 'hidden'");
  await tab.evaluate('threads.scrollTop = 0');
  await tab.waitFor("getComputedStyle(actions).visibility === 'visible'");
  await size(190);
  await tab.waitFor('actions.getBoundingClientRect().bottom <= more.getBoundingClientRect().top - 5 && actions.getBoundingClientRect().top >= 8');
  const key = key => tab.send('Input.dispatchKeyEvent', {type:'keyDown', key, code:key});
  await key('ArrowDown');
  await key('End');
  assert.equal(await tab.evaluate('document.activeElement.textContent'), 'Delete');
  await key('Home');
  assert.equal(await tab.evaluate('document.activeElement.textContent'), 'Rename');
  await key('Escape');
  await tab.waitFor('!actions.isConnected && document.activeElement === more');
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.deepEqual(await tab.evaluate('openActions()'), []);
  await tab.evaluate('pane.dispose()');
});

test('a style menu stays below its tool without disturbing toolbar paging', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = open => '<div style="transform:translate(72px,40px) scale(.85);transform-origin:top left">' +
    '<header class="w-nav-head" style="width:320px"><div class="w-toolbar" role="toolbar">' +
    '<button class="w-btn plain small icon-only" data-k="style" data-a="menu_toggle" data-menu-toggle="style" ' +
    'aria-haspopup="menu" aria-expanded="' + open + '">T</button>' +
    (open ? '<div class="w-menu-popup w-ctx-popup" role="menu" data-menu-for="style">' +
      '<button role="menuitem" class="w-menu-item">Body text</button>' +
      '<button role="menuitem" class="w-menu-item">Heading 1</button></div>' : '') +
    '<button class="w-btn plain small icon-only">B</button>'.repeat(14) + '</div></header></div>';
  const tab = await fixture(t, `
    export default function init() {}
    const body = ${JSON.stringify([html(false),html(true)])};
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:body[0], css:${JSON.stringify(css)}});
    }
    export function web_act(handle, raw) {
      return JSON.stringify({ok:true, body:body[+(JSON.parse(raw).kind === 'menu_toggle')]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', client:{onChanges(){return ()=>{};}}, onReady}));
    window.styleTool = pane.surface.querySelector('[data-menu-toggle]');
  })()`);
  await tab.waitFor("!!document.querySelector('.document-tools[data-paged]')", {timeout:3500});
  await tab.evaluate('styleTool.focus()');
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
  await tab.waitFor("!!document.querySelector('[data-menu-for]')", {timeout:3500});
  assert.ok(await tab.evaluate(`(() => {
    const rect = document.querySelector('[data-menu-for]').getBoundingClientRect();
    return styleTool.isConnected && !!styleTool.closest('[data-paged]') &&
      Math.abs(rect.top - styleTool.getBoundingClientRect().bottom - 6) <= 1 &&
      Math.abs(rect.left - styleTool.getBoundingClientRect().left) <= 1 &&
      !!document.elementFromPoint(rect.left + 24, rect.top + 20).closest('[role=menuitem]');
  })()`));
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'ArrowDown',code:'ArrowDown'});
  assert.equal(await tab.evaluate("document.activeElement.textContent.slice(0,20)"),'Body text');
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await tab.waitFor("!document.querySelector('[data-menu-for]')", {timeout:3500});
  assert.equal(await tab.evaluate('document.activeElement === styleTool'), true);
});

test('desktop windows stand above the wallpaper and the bar respects reduced transparency', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const media = async features => tab.send('Emulation.setEmulatedMedia', {features:[
    {name:'prefers-reduced-motion',value:'reduce'}, ...features,
  ]});
  await media([]);
  const result = await tab.evaluate(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)} + ':root {--tilo-base:#ddd;--tilo-ground:white;' +
      '--tilo-wallpaper:linear-gradient(to bottom right,#ddd,#ccc);--tilo-window-radius:19px;' +
      '--tilo-floating-edge:#ddd;--tilo-floating-ground:white;--tilo-glass:#ffffffaa;' +
      '--tilo-glass-filter:blur(12px);--tilo-window-edge:#444;--tilo-window-focus:#078;}';
    document.head.appendChild(style);
    document.body.innerHTML = '<div class="w-backdrop" data-ground="wallpaper"></div>' +
      '<div class="w-chrome-body" data-edge="top" data-glass><div class="w-row">' +
      '<div class="w-menu-wrap open"><button>File</button><div class="w-menu-popup" role="menu">' +
      '<button class="w-menu-item">Save</button></div></div></div></div>' +
      '<section class="w-window-frame" data-square-leading style="height:180px;isolation:isolate"><button>Open</button></section>';
    const frame = document.querySelector('section');
    const wall = getComputedStyle(document.querySelector('.w-backdrop'));
    const rest = getComputedStyle(frame).boxShadow;
    frame.querySelector('button').focus();
    const front = getComputedStyle(frame);
    const menu = document.querySelector('[role=menu]');
    const rect = menu.getBoundingClientRect();
    const hit = menu.contains(document.elementFromPoint(rect.left + 30, rect.bottom - 10));
    window.barStyle = () => getComputedStyle(document.querySelector('.w-chrome-body'),'::before');
    return [wall.backgroundImage.startsWith('linear-gradient'),wall.backgroundColor !== front.backgroundColor,
      front.borderTopLeftRadius,front.borderTopRightRadius,front.boxShadow !== rest,
      getComputedStyle(frame,'::after').opacity,barStyle().backdropFilter,hit];
  })()`);
  assert.deepEqual(result, [true,true,'0px','19px',true,'1','blur(12px)',true]);
  await media([{name:'prefers-reduced-transparency',value:'reduce'}]);
  assert.deepEqual(await tab.evaluate('[barStyle().backdropFilter,barStyle().backgroundColor]'),
    ['none','rgb(255, 255, 255)']);
  await media([{name:'forced-colors',value:'active'}]);
  assert.deepEqual(await tab.evaluate(`[getComputedStyle(document.querySelector('.w-backdrop')).backgroundImage,
    getComputedStyle(document.querySelector('section')).outlineWidth]`), ['none','2px']);
});

test('menu arrows skip folded commands and Escape returns to their group', async t => {
  const html = '<div class="w-menu-wrap open"><button>File</button><div class="w-menu-popup" role="menu">' +
    '<details class="w-menu-group"><summary>Make</summary><button disabled>Unavailable</button>' +
    '<button>Task</button></details><button>Copy link</button></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:''});
    }
    export function web_close_app() {}
  `);
  const path = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell', appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
    pane.surface.querySelector('summary').focus();
    const steps = ['ArrowDown','ArrowUp','ArrowRight','Escape','ArrowDown'].map(key => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
      return document.activeElement.textContent;
    });
    pane.dispose();
    return steps;
  })()`);
  assert.deepEqual(path, ['Copy link','Make','Task','Make','Copy link']);
});

test('a strip keeps the document footer and the last tool reachable under a shared header', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const buttons = Array.from({length:14}, (_,i) => '<button class="w-btn">' + i + '</button>').join('');
  const html = '<div class="w-col" style="width:296px;height:460px;flex:none">' +
    '<div class="w-drop-target"><section class="w-window-frame focused" data-fill data-square-trailing>' +
    '<header class="w-window-bar"><span class="w-window-title">Notes</span><div class="w-row">' +
    '<button class="w-btn">+</button><button class="w-btn">×</button></div></header>' +
    '<div class="w-window-body"><div class="w-swapped" data-fill><div class="w-layer"><div class="w-layer">' +
    '<div class="w-nav-shell"><div class="w-nav-columns"><main class="w-nav-main"><header class="w-nav-head">' +
    '<div class="w-nav-head-lead"></div><div class="w-toolbar">' + buttons + '</div></header>' +
    '<div class="w-nav-content"><div style="flex:none;height:800px">Long note</div><button>Comment</button></div>' +
    '</main></div></div></div></div></div></div></section></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}, css:${JSON.stringify(css)}});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell', appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
    const frame = pane.surface.querySelector('section');
    const tools = frame.querySelector('.w-toolbar');
    const doc = frame.querySelector('.w-nav-content');
    const bar = frame.querySelector('.w-window-bar');
    const box = node => node.getBoundingClientRect();
    const [prev, next] = frame.querySelectorAll('.w-tool-page');
    const paint = async () => {
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
    };
    await paint();
    const paging = [prev.disabled, !next.disabled, box(next).right <= box(bar).left];
    next.click();
    await paint();
    paging.push(tools.scrollLeft > 0, !prev.disabled);
    prev.click();
    await paint();
    paging.push(tools.scrollLeft === 0);
    const key = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key, bubbles:true, cancelable:true}));
    tools.firstElementChild.focus();
    tools.children[1].disabled = true;
    key('ArrowRight');
    paging.push(document.activeElement === tools.children[2]);
    key('End');
    paging.push(document.activeElement === tools.lastElementChild);
    key('Home');
    paging.push(document.activeElement === tools.firstElementChild);
    tools.firstElementChild.dispatchEvent(new WheelEvent('wheel',{deltaY:900,bubbles:true,cancelable:true}));
    doc.scrollTop = doc.scrollHeight;
    const visible = node => {
      const r = box(node);
      return document.elementFromPoint(r.x+r.width/2,r.y+r.height/2) === node;
    };
    const check = [box(frame).height, box(bar).top === box(tools.parentElement).top,
      box(tools).right <= box(bar).left, visible(tools.lastElementChild), visible(doc.lastElementChild)];
    await paint();
    paging.push(next.disabled);
    frame.closest('.w-col').style.width = '1000px';
    await paint();
    const wide = !prev.getClientRects().length && !next.getClientRects().length &&
      tools.scrollWidth === tools.clientWidth;
    pane.dispose();
    return {check, paging, wide};
  })()`);
  assert.deepEqual(result.check, [460,true,true,true,true]);
  assert.ok(result.paging.every(Boolean), JSON.stringify(result.paging));
  assert.ok(result.wide);
});

test('a stacked split fits its parent and honors pane minima and key sizes when resized', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const sizes = await tab.evaluate(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.appendChild(style);
    document.body.innerHTML = '<div class="w-split" data-stack style="--primary:68;--secondary:32">' +
      '<div class="w-box" style="--pane-min:340px;--share:var(--primary)"><div class="w-row">' +
      '<button class="w-btn secondary large" data-fill style="--button-fill:1">AC<kbd class="w-kbd">Esc</kbd></button>' +
      '<button class="w-btn key large">7</button><button class="w-btn key large">8</button>' +
      '<button class="w-btn key large">9</button></div></div>' +
      '<div class="w-box" style="--pane-min:16rem;--share:var(--secondary)">Earlier</div></div>';
    const split = document.querySelector('.w-split');
    return [900, 570, 256].map(width => {
      split.style.width = width + 'px';
      const [a,b] = Array.from(split.children, el => el.getBoundingClientRect());
      const keys = Array.from(split.querySelectorAll('button'), el => el.offsetWidth);
      return {keys, stacked: b.top >= a.bottom, fits: split.scrollWidth <= width,
        balanced: Math.max(...keys) - Math.min(...keys) <= 1,
        shortcut: !!split.querySelector('kbd').offsetWidth};
    });
  })()`);
  assert.deepEqual(sizes.map(s => s.stacked), [false, true, true]);
  assert.ok(sizes.every(s => s.fits && s.balanced), JSON.stringify(sizes));
  assert.deepEqual(sizes.map(s => s.shortcut), [true, true, false]);
});

test('covered window controls stay behind the front document until their window comes forward', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const point = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-map-pins">' +
      '<div class="w-map-pin canvas-pin" style="left:220px;top:120px;width:350px;height:200px">' +
      '<section class="w-window-frame controls-leading"><header class="w-window-bar shares-document">' +
      '<button id="close">Close</button></header></section></div>' +
      '<div class="w-map-pin canvas-pin" style="left:40px;top:40px;width:380px;height:240px">' +
      '<section class="w-window-frame focused" id="note">Note</section></div></div>';
    window.hits = [];
    document.addEventListener('click', event => hits.push(event.target.id));
    const r = document.querySelector('#close').getBoundingClientRect();
    return {x:r.x+r.width/2, y:r.y+r.height/2};
  })()`);
  const click = async () => {
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type,...point,button:'left',clickCount:1});
    }
  };
  await click();
  await tab.evaluate("document.querySelector('.w-map-pins').append(document.querySelector('.canvas-pin'))");
  await click();
  assert.deepEqual(await tab.evaluate('hits'), ['note','close']);
});

test('a merged document header moves its window from the free space beside the tools', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = '<div class="w-layer" style="width:860px;height:440px;flex:none">' +
    '<div class="w-map canvas" data-fixed data-k="desk" tabindex="0" data-drop>' +
    '<div class="w-map-pins"><div class="w-map-pin canvas-pin" data-item="note" style="left:40px;top:30px;width:680px;height:310px">' +
    '<section class="w-window-frame focused"><header class="w-window-bar" data-carries="frame">' +
    '<span class="w-window-title">Notes</span><div class="w-row"><button class="w-btn">×</button></div></header>' +
    '<div class="w-window-body"><div class="w-layer"><div class="w-nav-shell"><div class="w-nav-columns">' +
    '<main class="w-nav-main"><header class="w-nav-head"><div class="w-nav-head-lead"></div><div class="w-toolbar">' +
    '<button class="w-btn icon-only">B</button>'.repeat(9) +
    '</div></header><div class="w-nav-content">Document</div></main></div></div></div></div></section></div></div></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    const body = ${JSON.stringify(body)};
    export function web_open_app() {
      window.commands = [];
      const withNotice = body.replace('<div class="w-nav-shell">','<div class="w-col" style="flex:1;gap:0"><div class="w-nav-shell">')
        .replace('</main></div></div>', '</main></div></div><div class="w-row"><button>Try again</button></div></div>');
      return JSON.stringify({ok:true, handle:1, body:withNotice, css:${JSON.stringify(css)}});
    }
    export function web_act(handle, raw) {
      window.commands.push(JSON.parse(raw));
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell', appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady}));
  })()`);
  assert.ok(await tab.evaluate(`(() => {
    const tools = document.querySelector('.w-toolbar').getBoundingClientRect();
    const bar = document.querySelector('.w-window-bar').getBoundingClientRect();
    const retry = document.querySelector('.w-col > .w-row > button').getBoundingClientRect();
    return tools.top < bar.bottom && retry.top > bar.bottom &&
      document.elementFromPoint(retry.x+8, retry.y+8)?.textContent === 'Try again';
  })()`));
  for (const leading of [false,true]) {
    const {x,y,width,height,clear} = await tab.evaluate(`(() => {
      const frame = document.querySelector('.w-window-frame');
      frame.classList.toggle('controls-leading', ${leading});
      const handle = frame.querySelector('.w-nav-head-lead');
      const r = handle.getBoundingClientRect();
      const x = r.left+r.width/2, y = r.top+r.height/2;
      return {x,y,width:r.width,height:r.height,clear:document.elementFromPoint(x,y)===handle};
    })()`);
    assert.ok(clear && width >= 44 && height >= 36, JSON.stringify({width,height,clear}));
    for (const type of ['mousePressed','mouseMoved','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, button:'left', buttons:type==='mouseReleased'?0:1,
        x:x+(type==='mousePressed'?0:30), y:y+(type==='mousePressed'?0:20), clickCount:1});
    }
    assert.deepEqual(await tab.evaluate('commands.pop()?.value'), [70,50]);
  }
});

test('a scrolling desktop follows window focus and respects a subsequent manual pan', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    function page(front) {
      const windows = ['Notes','Tasks'].map(name =>
        '<div class="w-row-item" style="min-width:320px"><div class="w-drop-target">' +
        '<section class="w-window-frame' + (front === name ? ' focused' : '') + '" data-fill data-k="' + name + '">' +
        '<button data-a="fire" data-ev="activate" data-k="pick" data-val="' + name + '">' + name + '</button>' +
        '</section></div></div>');
      return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},
        body:'<div class="w-scroll across fill" style="width:420px;height:180px"><div class="w-row">' +
          windows.join('') + '</div></div><span>' + (++window.tick) + '</span>'});
    }
    export function web_open_app() { window.tick = 0; return page('Notes'); }
    export function web_act(_, raw) { return page(JSON.parse(raw).value); }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',onReady}));
    window.lane = pane.surface.querySelector('.w-scroll');
    window.pick = name => lane.querySelector('[data-val="' + name + '"]').click();
    lane.addEventListener('scrollend', () => { lane.dataset.settled = '1'; }, {once:true});
    pick('Tasks');
  })()`);
  await tab.waitFor('lane.dataset.settled === "1"', {timeout:5000});
  assert.ok(await tab.evaluate('lane.scrollLeft > 210'));
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.deepEqual(await tab.evaluate(`(() => {
    lane.scrollLeft = 80;
    pick('Tasks');
    const held = lane.scrollLeft;
    pick('Notes');
    return [held, lane.scrollLeft, tick];
  })()`), [80,0,4]);
});

test('scrolling a tall document keeps window tabs fixed and the next window reachable', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const item = '<div class="w-row-item" style="min-width:320px;flex:1 1 0%">' +
      '<div class="w-drop-target"><section class="w-window-frame" data-fill>' +
      '<header class="w-window-bar"><div class="w-tab-strip w-seg-group">' +
      '<button class="w-tab w-seg active"><span>Q3 plan</span></button>' +
      '<button class="w-tab-close" aria-label="Close Q3 plan">×</button></div></header>' +
      '<div class="w-window-body"><div style="min-height:980px"></div></div></section></div></div>';
    document.body.innerHTML = '<div class="w-scroll across fill" style="width:480px;height:300px">' +
      '<div class="w-row" style="align-items:stretch;width:100%">' + item +
      '<div class="w-row-item" style="min-width:20px"><div class="w-drop-target"></div></div>' + item + '</div></div>';
    const lane = document.querySelector('.w-scroll');
    const body = lane.querySelector('.w-window-body');
    const close = lane.querySelector('.w-tab-close');
    const before = close.getBoundingClientRect();
    body.scrollTop = 500;
    lane.scrollTop = 500;
    const hit = document.elementFromPoint(before.x + before.width / 2, before.y + before.height / 2);
    lane.scrollLeft = lane.scrollWidth;
    const last = lane.querySelector('.w-row-item:last-child').getBoundingClientRect();
    return {inside:body.scrollTop, outside:lane.scrollTop, close:hit === close,
      next:lane.scrollLeft > 0 && last.right <= lane.getBoundingClientRect().right};
  })()`);
  assert.deepEqual(result, {inside:500, outside:0, close:true, next:true});
});

test('a desktop window casts its shadow across the dock gap without taking clicks there', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const gap = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.style.background = 'white';
    document.body.innerHTML = '<div class="w-layer" style="width:400px;height:200px">' +
      '<div class="w-layer"><div class="w-layer"><div class="w-map canvas" data-fixed>' +
      '<div class="w-map-pins"><div class="w-map-pin canvas-pin" style="left:40px;bottom:0;width:300px;height:140px">' +
      '<section class="w-window-frame focused"></section></div></div></div></div></div></div>';
    const frame = document.querySelector('.w-window-frame').getBoundingClientRect();
    const x = frame.left + frame.width / 2, y = frame.bottom + 8;
    return {x,y,hit:!!document.elementFromPoint(x,y)?.closest('.w-layer')};
  })()`);
  assert.equal(gap.hit, false);
  const shade = async () => {
    const {result:{data}} = await tab.send('Page.captureScreenshot', {
      format:'png', clip:{x:gap.x,y:gap.y,width:4,height:4,scale:1},
    });
    return tab.evaluate(`(async () => {
      const image = new Image();
      image.src = 'data:image/png;base64,${data}';
      await image.decode();
      const ctx = document.createElement('canvas').getContext('2d');
      ctx.drawImage(image,0,0);
      return 255 - ctx.getImageData(1,1,1,1).data[0];
    })()`);
  };
  const rest = await shade();
  assert.ok(rest > 0, 'the shadow fades into the gap below the frame');
  await tab.evaluate("document.querySelector('.w-window-frame').setAttribute('data-flight-to','notes')");
  assert.equal(await shade(), rest, 'starting the flight leaves the shadow continuous');
  await tab.evaluate(`document.querySelector('.w-window-frame').removeAttribute('data-flight-to');
    document.querySelector('.w-map').removeAttribute('data-fixed')`);
  assert.equal(await shade(), 0, 'a pannable canvas still clips its contents');
});

test('fixed desktop drags stop at the work area and commit the visible geometry', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    const body = '<div class="w-layer" style="width:460px;height:300px;flex:none">' +
      '<div class="w-map canvas" data-fixed data-k="desk" tabindex="0" data-drop data-resize>' +
      '<div class="w-map-pins"><div class="w-map-pin canvas-pin" data-item="note" style="left:40px;top:30px;width:150px;height:110px">' +
      '<section class="w-window-frame focused"><header class="w-window-bar" data-carries="frame">Note</header>' +
      '<div class="w-window-body"></div></section><div class="w-pin-grip" data-axis="x"></div>' +
      '<div class="w-pin-grip" data-axis="y"></div><div class="w-pin-grip"></div></div></div></div></div>';
    export function web_open_app() {
      window.commands = [];
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_act(handle, raw) {
      window.commands.push(JSON.parse(raw));
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  const origin = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
    const {x,y} = document.querySelector('.w-map').getBoundingClientRect();
    window.frameRect = async () => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const r = document.querySelector('.canvas-pin').getBoundingClientRect();
      return [r.left-x, r.top-y, r.right-x, r.bottom-y];
    };
    return {x,y};
  })()`);
  const mouse = (type,x,y) => tab.send('Input.dispatchMouseEvent', {
    type, x:origin.x+x, y:origin.y+y, button:'left', buttons:type==='mouseReleased'?0:1, clickCount:1,
  });
  await mouse('mousePressed', 88, 48);
  await mouse('mouseMoved', 500, 350);
  assert.deepEqual(await tab.evaluate('frameRect()'), [310,190,460,300]);
  await mouse('mouseMoved', 1, 1);
  assert.deepEqual(await tab.evaluate('frameRect()'), [0,0,150,110]);
  await mouse('mouseReleased', 1, 1);
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), [0,0]);
  // Moving diagonally from an edge only resizes its own axis. Escape
  // restores the original geometry and sends no resize to the app.
  await mouse('mousePressed', 189, 80);
  await mouse('mouseMoved', 239, 120);
  assert.deepEqual(await tab.evaluate('frameRect()'), [40,30,240,140]);
  assert.equal(await tab.evaluate("document.querySelector('.w-pin-size').textContent"), '200 × 110');
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased', 239, 120);
  assert.deepEqual(await tab.evaluate('frameRect()'), [40,30,190,140]);
  assert.equal(await tab.evaluate("document.querySelector('.w-pin-size') === null && commands.length === 1"), true);
  await mouse('mousePressed', 100, 139);
  await mouse('mouseMoved', 150, 179);
  assert.deepEqual(await tab.evaluate('frameRect()'), [40,30,190,180]);
  await mouse('mouseReleased', 150, 179);
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), ['note',[150,150]]);
  await tab.waitFor("!document.querySelector('.w-pin-size')");
  await mouse('mousePressed', 188, 138);
  await mouse('mouseMoved', 500, 350);
  assert.deepEqual(await tab.evaluate('frameRect()'), [40,30,460,300]);
  await mouse('mouseReleased', 500, 350);
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), ['note',[420,270]]);
  // Touch adjustment can favour a field directly behind the lower edge.
  // Even then, the grip in front must own the drag.
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const point = await tab.evaluate(`(() => {
    const pin = document.querySelector('.canvas-pin');
    const field = document.createElement('input');
    field.style.cssText = 'position:absolute;pointer-events:auto;left:40px;top:135px;width:150px;height:44px';
    pin.before(field);
    const r = pin.querySelector('[data-axis=y]').getBoundingClientRect();
    return {x:r.x+r.width/2, y:r.y+r.height/2};
  })()`);
  const touch = (type, dy) => tab.send('Input.dispatchTouchEvent', {
    type, touchPoints:type === 'touchEnd' ? [] : [{x:point.x,y:point.y+dy,id:0}],
  });
  await touch('touchStart', 0);
  await touch('touchMove', 48);
  assert.deepEqual(await tab.evaluate('frameRect()'), [40,30,190,188]);
  await touch('touchEnd');
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), ['note',[150,158]]);
  assert.equal(await tab.evaluate("document.querySelector('.w-pin-size')"), null);
});

test('canvas names follow the view and their header stays outside the resized resource', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    function page(title) {
      const body = '<div class="w-map canvas ground" data-k="room" data-resize data-zoom="0.5" style="width:640px;height:400px">' +
        '<div class="w-map-pins"><div class="w-map-pin canvas-pin" data-item="folder" style="width:500px;height:360px">' +
        '<section class="w-canvas-place" aria-label="Field guide">' +
        '<header class="w-place-controls" data-carries="folder"><div class="w-row">Actions</div></header>' +
        '<div class="w-place-body"><h3 style="margin:0">' + title + '</h3>' +
        '<button data-k="up" data-a="fire" data-ev="press">Up</button></div></section><div class="w-pin-grip" data-axis="y"></div></div></div></div>';
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_open_app() { return page('Field guide'); }
    export function web_act(handle, raw) {
      window.lastCommand = JSON.parse(raw);
      return page('Documents');
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.appendChild(style);
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
    window.caption = () => {
      const bar = document.querySelector('.w-place-controls');
      return [bar.parentElement.ariaLabel, bar.dataset.carries, bar.offsetHeight,
        getComputedStyle(bar, '::before').content.includes('Field guide')];
    };
  })()`);
  assert.deepEqual(await tab.evaluate('caption()'), ['Field guide','folder',44,false]);
  await tab.evaluate("document.querySelector('[data-k=up]').click()");
  await tab.waitFor("document.querySelector('.w-place-body h3').textContent === 'Documents'");
  assert.deepEqual(await tab.evaluate('caption()'), ['Field guide','folder',44,true]);
  // At half zoom a 20px drag adds 40 logical pixels. The header belongs
  // to the canvas and stays out of both the size chip and the action.
  const {x,y} = await tab.evaluate(`(() => {
    const r = document.querySelector('.canvas-pin').getBoundingClientRect();
    return {x:r.x + r.width/2, y:r.bottom + 1};
  })()`);
  const pointer = (type, dy) => tab.send('Input.dispatchMouseEvent', {
    type, x, y:y+dy, button:'left', buttons:type==='mouseReleased'?0:1, clickCount:1,
  });
  await pointer('mousePressed', 0);
  await pointer('mouseMoved', 20);
  const size = await tab.evaluate(`(async () => {
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const chip = document.querySelector('.w-pin-size');
    return [chip.textContent, chip.getBoundingClientRect().height / chip.offsetHeight];
  })()`);
  assert.deepEqual(size, ['500 × 356', 1]);
  await pointer('mouseReleased', 20);
  assert.deepEqual(await tab.evaluate('lastCommand.value'), ['folder',[500,356]]);
});

test('canvas fits the settled viewport until navigation and Home uses the current size', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      const body = '<div class="w-map canvas ground" data-k="room" tabindex="0" style="width:320px;height:600px;flex:none">' +
        '<div class="w-map-pins"><div class="w-map-pin canvas-pin" data-item="folder" style="position:absolute;left:40px;top:48px;width:500px;height:392px">' +
        '<section class="w-canvas-place"><header class="w-place-controls">Files</header>' +
        '<div class="w-place-body"><button style="height:44px">Preview</button></div></section></div></div></div>';
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)} + 'body { width:1280px; height:800px; }';
    document.head.appendChild(style);
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
  })()`);
  const bounds = action => tab.evaluate(`(async () => {
    const map = document.querySelector('.w-map');
    ${action}
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    const card = map.querySelector('.canvas-pin').getBoundingClientRect();
    const preview = map.querySelector('button').getBoundingClientRect();
    return [Math.round(card.x - map.getBoundingClientRect().x), Math.round(card.width), Math.round(preview.height)];
  })()`);
  assert.deepEqual(await bounds(''), [12,296,44]);
  assert.deepEqual(await bounds("map.style.width = '1280px';"), [40,500,44]);
  assert.deepEqual(await bounds("map.dispatchEvent(new WheelEvent('wheel',{deltaX:80}));"), [-40,500,44]);
  assert.deepEqual(await bounds("map.style.width = '390px';"), [-40,500,44]);
  assert.deepEqual(await bounds("map.dispatchEvent(new KeyboardEvent('keydown',{key:'Home'}));"), [12,366,44]);
});

test('the canvas reveals a new preview, preserves manual zoom and follows keyboard focus', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    function card(key, x, width) {
      return '<div class="w-map-pin canvas-pin" data-k="'+key+'" data-grows data-item="'+key+'" ' +
        'style="left:'+x+'px;top:50px;width:'+width+'px;height:360px">' +
        '<section class="w-canvas-place"><div class="w-place-body"><button>'+key+'</button></div></section></div>';
    }
    export function web_set_reading(_,name,mode) {
      const body = '<div class="w-map canvas ground" data-k="room" tabindex="0" style="width:100%;height:600px;flex:none">' +
        '<div class="w-map-pins">' + card('folder',40,500) + (mode === 'one' ? '' : card('preview',580,560)) +
        (mode === 'caret' ? '<div class="canvas-pin" data-item="caret" style="left:2000px"></div>' : '') +
        '</div></div>';
      return JSON.stringify({ok:true,handle:1,body});
    }
    export function web_open_app() { return web_set_reading(1,'frame','one'); }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.style.cssText = 'width:390px;height:650px;margin:0';
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{};}},onReady}));
    window.read = mode => pane.setReading('frame', mode);
    window.bounds = key => {
      const pin = document.querySelector('[data-item="'+key+'"]');
      const r = pin.getBoundingClientRect(), map = pin.closest('.w-map').getBoundingClientRect();
      return [Math.round(r.left-map.left),Math.round(r.right-map.left)];
    };
    window.room = document.querySelector('.w-map');
  })()`);
  assert.deepEqual(await tab.evaluate("bounds('folder')"), [12,378]);
  await tab.evaluate("read('two')");
  assert.deepEqual(await tab.evaluate("bounds('preview')"), [12,378]);
  assert.equal(await tab.evaluate("document.querySelector('[data-item=preview]').getAnimations().length"), 0);
  await tab.evaluate("document.querySelector('[data-item=folder] button').focus({preventScroll:true})");
  assert.ok(await tab.evaluate("bounds('folder')[0]>=0 && bounds('folder')[1]<=390"));
  const held = await tab.evaluate("bounds('folder')");
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'no-preference'}]});
  await tab.evaluate(`(async () => {
    document.querySelector('[data-item=preview] button').focus({preventScroll:true});
    document.querySelector('[data-item=folder] button').focus({preventScroll:true});
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  })()`);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate("read('caret'); read('two')");
  assert.deepEqual(await tab.evaluate("bounds('folder')"), held);
  await tab.evaluate(`document.body.style.width='960px';
    room.dispatchEvent(new KeyboardEvent('keydown',{key:'Home'}))`);
  assert.deepEqual(await tab.evaluate("[bounds('folder')[0],bounds('preview')[1]]"), [12,948]);
  await tab.evaluate(`read('one'); room.dispatchEvent(new KeyboardEvent('keydown',{key:'+'}))`);
  const before = await tab.evaluate("bounds('folder')");
  await tab.evaluate("read('two')");
  const [left,right] = await tab.evaluate("bounds('folder')");
  assert.ok(Math.abs((right-left)-(before[1]-before[0])) <= 1);
  assert.ok(await tab.evaluate("bounds('preview')[1]<=960 && bounds('preview')[0]>=0"));
});

test('canvas gestures keep camera changes local and send logical coordinates through the shell', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    const body = '<div class="w-map canvas ground" data-k="room" tabindex="0" data-press data-seen data-frame data-drop data-resize>' +
      '<div class="w-map-pins"><div class="w-map-pin canvas-pin" data-item="note" style="left:40px;top:30px;width:150px;height:110px">' +
      '<section class="w-window-frame"><header class="w-window-bar" data-carries="frame">Note</header>' +
      '<div class="w-window-body"><input></div></section><div class="w-pin-grip"></div></div></div></div>';
    export function web_open_app() {
      window.commands = [];
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_act(handle, raw) {
      window.commands.push(JSON.parse(raw));
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  const origin = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)} + 'body { width:640px; height:400px; }';
    document.head.appendChild(style);
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
    const {x,y} = document.querySelector('.w-map').getBoundingClientRect();
    return {x,y};
  })()`);
  const mouse = (type,x,y,button='left') => tab.send('Input.dispatchMouseEvent', {
    type, x:origin.x+x, y:origin.y+y, button, buttons:type==='mouseReleased'?0:button==='left'?1:4, clickCount:1,
  });
  const drag = async (x,y,u,v,button) => {
    await mouse('mousePressed',x,y,button);
    await mouse('mouseMoved',u,v,button);
    await mouse('mouseReleased',u,v,button);
  };
  await drag(88,48,118,68);
  assert.deepEqual(await tab.evaluate('commands.at(-1)'), {kind:'fire', key:'room',event:'drop',source:'frame',value:[70,50]});
  await drag(188,138,218,158);
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), ['note',[180,130]]);
  await drag(320,200,350,220,'middle');
  await drag(440,300,250,180);
  assert.deepEqual(await tab.evaluate('commands.slice(-2).map(c => [c.event,c.value])'), [
    ['seen',[-30,-20,640,400]], ['frame',[220,160,190,120]],
  ]);
  await tab.evaluate(`document.querySelector('.w-map').dispatchEvent(new WheelEvent('wheel',
    {clientX:${origin.x+330},clientY:${origin.y+220},ctrlKey:true,deltaY:-Math.log(2)/.003,bubbles:true}))`);
  await drag(330,220,330,220);
  assert.deepEqual(await tab.evaluate('commands.slice(-2).map(c => [c.event,c.value])'), [
    ['seen',[135,90,320,200]], ['press',[300,200]],
  ]);
  await mouse('mousePressed',330,220);
  await mouse('mouseMoved',420,240);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased',420,240);
  assert.equal(await tab.evaluate('commands.length'),8);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true,maxTouchPoints:2});
  const touch = (type, ...xs) => tab.send('Input.dispatchTouchEvent', {
    type, touchPoints:xs.map((x,id) => ({x:origin.x+x,y:origin.y+230,id})),
  });
  await touch('touchStart',280,480);
  await touch('touchMove',330,430);
  await touch('touchEnd');
  await touch('touchStart',380);
  await touch('touchEnd');
  assert.deepEqual(await tab.evaluate('commands.slice(8).map(c => c.event)'), ['seen','press']);
  assert.deepEqual(await tab.evaluate('commands.at(-1).value'), [325,205]);
  const key = key => tab.send('Input.dispatchKeyEvent',{type:'keyDown',key});
  const camera = 'new DOMMatrix(getComputedStyle(document.querySelector(".w-map-pins")).transform)';
  await key('Home');
  await tab.waitFor(camera+'.e === 0 && '+camera+'.a === 1');
  await drag(88,48,118,68,'middle');
  await drag(118,108,148,128,'middle');
  await tab.waitFor(camera+'.e === 60 && '+camera+'.f === 40');
  await key('f');
  await tab.waitFor(camera+'.e === 205 && '+camera+'.f === 115');
  await key('+');
  await key('+');
  await tab.waitFor(camera+'.a === 1.5625');
  await touch('touchStart',270,370);
  await touch('touchMove',250,390);
  await touch('touchEnd');
  await tab.waitFor(camera+'.a > 2');
  assert.equal(await tab.evaluate('commands.length'),10);
  await tab.evaluate("document.querySelector('input').focus()");
  await key('Home');
  assert.ok(await tab.evaluate(camera+'.a > 2'));
  await tab.evaluate('pane.dispose()');
});

test('drawing grip captures beyond its bounds and discards a cancelled resize', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const body = '<div class="w-drawing" data-k="grip" data-drag-start data-drag data-drag-end data-drag-cancel ' +
      'style="width:16px;height:48px;margin:100px"><svg width="16" height="48"></svg></div>';
    export function web_open_app() {
      window.commands = [];
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_act(handle, raw) {
      window.commands.push(JSON.parse(raw));
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  const origin = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
    const {x,y} = document.querySelector('.w-drawing').getBoundingClientRect();
    return {x,y};
  })()`);
  const mouse = (type,y) => tab.send('Input.dispatchMouseEvent', {
    type, x:origin.x+8, y:origin.y+y, button:'left', buttons:type==='mouseReleased'?0:1, clickCount:1,
  });
  await mouse('mousePressed',24);
  await mouse('mouseMoved',-12);
  await mouse('mouseReleased',-24);
  const events = await tab.evaluate('window.commands.splice(0)');
  assert.deepEqual(events.map(e=>e.event), ['drag_start','drag','drag_end']);
  assert.deepEqual(events.map(e=>e.value), [[0.5,0.5],[0.5,-0.25],[0.5,-0.5]]);
  await mouse('mousePressed',24);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased',0);
  assert.deepEqual(await tab.evaluate('window.commands.map(e=>e.event)'), ['drag_start','drag_cancel']);
  await tab.evaluate('window.pane.dispose()');
});

const switchCss = readFileSync(new URL('../../../../ui/ui-base/src/switch.css', import.meta.url), 'utf8');
const sliderCss = readFileSync(new URL('../../../../ui/ui-base/src/slider.css', import.meta.url), 'utf8');

test('a focused range keeps its live fill when a delayed view arrives', async t => {
  const tab = await fixture(t);
  const positions = await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const row = document.body.appendChild(document.createElement('div'));
    const view = value => '<input type="range" data-k="level" min="-20" max="20" step="5" ' +
      'value="' + value + '" style="--w-pct:25%">';
    row.innerHTML = view(-10);
    const slider = row.firstChild;
    slider.focus();
    slider.value = '14';
    const update = value => {
      const next = document.createElement('div');
      next.innerHTML = view(value);
      morphChildren(row, next, document.activeElement, false);
      return [row.firstChild === slider, slider.valueAsNumber, parseFloat(slider.style.getPropertyValue('--w-pct'))];
    };
    const held = update(-10);
    slider.blur();
    return [held, update(0)];
  })()`);
  assert.deepEqual(positions, [[true,15,87.5], [true,0,50]]);
});

test('a device slider sends a numeric change and a bound slider edits its field', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const body = '<input type="range" data-k="sound" data-a="slide" min="0" max="1" step="any">' +
      '<input type="range" data-k="size" data-a="edit" min="0.8" max="2" step="0.05">';
    export function web_open_app() {
      window.commands = [];
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_act(handle, raw) {
      window.commands.push(JSON.parse(raw));
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  const commands = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/shell',
        appId:'so.tilo.shell', client:{onChanges(){return ()=>{};}}, onReady});
    });
    for (const [key,value] of [['sound',0.73], ['size',1.45]]) {
      const input = document.querySelector('[data-k="' + key + '"]');
      input.value = value;
      input.dispatchEvent(new Event('input',{bubbles:true}));
      input.click();
    }
    return window.commands;
  })()`);
  assert.equal(commands.length, 2);
  assert.deepEqual(commands[0], {kind:'fire',key:'sound',event:'change',value:0.73});
  assert.equal(commands[1].kind, 'edit');
  assert.equal(commands[1].text, '1.45');
  await tab.evaluate('window.pane.dispose()');
});

test('media controls keep touch targets and both sliders usable as the pane narrows', async t => {
  const tab = await fixture(t);
  const css = sliderCss + readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:1200,height:660,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const button = '<button class="w-btn plain icon-only"><svg class="tilo-glyph"></svg></button>';
    const slider = '<input class="w-slider-input" type="range">';
    document.body.innerHTML = '<div class="w-root"><div class="w-media-transport">' +
      '<div class="w-track"><span class="w-media-art"></span><div class="w-transport-info">' +
      '<span class="w-row-title">' + 'An afternoon concert '.repeat(10) + '</span></div>' + button + '</div>' +
      '<div class="w-playback">' + button.repeat(2) + button.replace('plain','primary') + button.repeat(2) + '</div>' +
      '<div class="w-track-tools">' + button.repeat(3) + slider + '</div>' +
      '<div class="w-playhead"><span>1:10:47</span>' + slider + '<span>2:15:00</span></div></div></div>';
    window.player = document.querySelector('.w-media-transport');
  })()`);
  for (const width of [288, 390, 504, 618, 760, 895, 896, 1120]) {
    const result = await tab.evaluate(`(() => {
      player.style.width = '${width}px';
      const bounds = player.getBoundingClientRect();
      const boxes = [...player.querySelectorAll('button,input')].map(el => el.getBoundingClientRect());
      return {
        inside: boxes.every(b => b.left >= bounds.left && b.right <= bounds.right),
        spaced: boxes.every((a,i) => boxes.slice(i+1).every(b =>
          a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top)),
        touch: boxes.every(b => b.width >= 44 && b.height >= 44),
        sliders: [...player.querySelectorAll('input')].every(el => el.offsetWidth >= 96),
        height: bounds.height,
      };
    })()`);
    const {height, ...controls} = result;
    assert.deepEqual(controls, {inside:true, spaced:true, touch:true, sliders:true}, String(width));
    if (width >= 504) assert.ok(height <= 100, 'Playback crowded out the split pane at ' + width);
  }
});

test('the Music package clip keeps playing through updates and releases its URL on close', async t => {
  const clip = readFileSync(new URL('../../../../../apps/tl/music/media/first-light.wav', import.meta.url));
  const tab = await fixture(t, `
    let playing = false, volume = 0, position = 0;
    export default function init() {}
    const page = () => JSON.stringify({ok:true, handle:1, body:
      '<div class="w-media-transport" data-k="song" data-medium="pkg:media/first-light.wav" data-ended data-length ' +
      'data-playing="' + playing + '" data-position="' + position + '" data-volume="' + volume + '">' +
      '<button data-k="song" data-ev="act_play_pause">Play</button>' +
      '<div class="w-playhead"><span>0:00</span><input type="range" min="0" max="1" step="any" ' +
      'data-k="song" data-a="slide" data-slide="act_seek" value="0"><span>0:01</span></div>' +
      '<input type="range" min="0" max="1" step="any" data-k="song" data-a="slide" data-slide="act_volume"></div>'});
    export function web_open_app() {
      window.commands = [];
      window.reads = 0;
      return page();
    }
    export function web_media(handle,key) {
      if (key !== 'song' || handle !== 1) throw Error('wrong control');
      window.reads++;
      return Uint8Array.from(atob('${clip.toString('base64')}'), c => c.charCodeAt(0));
    }
    export function web_act(handle,raw) {
      const cmd = JSON.parse(raw);
      window.commands.push(cmd.event);
      if (cmd.event === 'act_play_pause') playing = !playing;
      if (cmd.event === 'act_volume') volume = cmd.value;
      if (cmd.event === 'ended') playing = false;
      return page();
    }
    export function web_close_app() {}
  `);
  const point = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const AudioElement = window.Audio;
    window.Audio = class extends AudioElement {
      constructor(url) {
        super(url);
        window.track = this;
        // Keep the real decoder and clock on the silent sink. Raising volume
        // must still change Audio.volume, even on a worker without speakers.
        this.muted = true;
        // Exercise playhead motion between the browser's coarse time updates.
        this.addEventListener('timeupdate', e => {
          if (!window.resumed) e.stopImmediatePropagation();
        });
      }
      play() {
        if (!window.denied) {
          window.denied = true;
          return Promise.reject(new DOMException('blocked','NotAllowedError'));
        }
        return super.play();
      }
    };
    await new Promise(onReady => {
      window.pane = mountTilolangApp({container:document.body, appDir:'apps/tl/music',
        appId:'so.tilo.music', client:{onChanges(){return ()=>{};}}, onToast:msg=>window.toast=msg, onReady});
    });
    document.querySelector('button').click();
    await new Promise(resolve=>setTimeout(resolve,20));
    if (!window.toast || document.querySelector('.w-media-transport').dataset.playing !== 'false') {
      throw Error('blocked playback did not return to paused state');
    }
    const button = document.querySelector('button').getBoundingClientRect();
    return {x:button.x+5, y:button.y+5};
  })()`);
  for (const type of ['mousePressed','mouseReleased']) {
    await tab.send('Input.dispatchMouseEvent', {type,...point,button:'left',clickCount:1});
  }
  const result = await tab.evaluate(`(async () => {
    const wait = async f => {
      for(let i=0;i<150 && !f();i++) await new Promise(resolve=>setTimeout(resolve,20));
      if (!f()) throw Error('playback failed: ' + JSON.stringify({
        commands, time:track.currentTime, duration:track.duration, paused:track.paused,
        ended:track.ended, ready:track.readyState, error:track.error?.message,
      }));
    };
    const seek = () => document.querySelector('[data-slide="act_seek"]');
    await wait(()=>track.currentTime > 0);
    const first = seek().valueAsNumber;
    await wait(()=>seek().valueAsNumber > first);
    window.resumed = true;
    document.querySelector('button').click();
    if (!track.paused) throw Error('pause did not reach the player');
    document.querySelector('button').click();
    const pausedAt = track.currentTime;
    await wait(()=>track.currentTime > pausedAt);
    const input = document.querySelector('[data-slide="act_volume"]');
    input.value = 0.01;
    input.dispatchEvent(new Event('input',{bubbles:true}));
    const volume = track.volume;
    const url = track.src;
    await wait(()=>commands.includes('ended'));
    pane.dispose();
    return {reads,volume,commands,released:!track.hasAttribute('src') &&
      await fetch(url).then(()=>false,()=>true)};
  })()`);
  assert.equal(result.reads,1);
  assert.equal(result.volume,0.01);
  assert.equal(result.released,true);
  assert.ok(result.commands.includes('length'));
  assert.equal(result.commands.filter(e=>e==='ended').length,1);
});

test('Assistant settings links open the localized model pane once per navigation', async t => {
  const tab = await fixture(t, `
    const body = '<button class="w-nav-item" data-k="node-1" data-nav-key="agent_models">Agentenmodelle</button>';
    export default function init(){ window.selections=[]; }
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body})}
    export function web_act(h,raw){
      const cmd=JSON.parse(raw);
      window.selections.push([cmd.key,cmd.event]);
      if(window.selections.length>2) return JSON.stringify({ok:true});
      return JSON.stringify({ok:true,body});
    }
    export function web_close_app(){}
  `);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    let pane;
    await new Promise(onReady=>{
      pane=mountTilolangApp({container:document.body,appDir:'apps/tl/settings',appId:'so.tilo.settings',
        initialSection:'settings://agent_models',client:{onChanges(){return ()=>{};}},onReady});
    });
    const opened=window.selections.length;
    pane.selectSection('models');
    pane.dispose();
    return [opened,window.selections];
  })()`);
  assert.deepEqual(result,[1,[['node-1','select'],['node-1','select']]]);
});

test('compact toolbar opens chat actions in place and keeps the contextual New chat', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = `<div class="w-nav-head"><div class="w-nav-actions">
    <details class="w-overflow-menu"><summary>More</summary><div class="w-menu-popup">
      <button class="w-btn icon-only" aria-label="New chat" data-record="A" data-k="start" data-ev="press"><svg></svg></button>
      <div class="w-menu-wrap"><button class="w-btn icon-only" aria-label="Chat actions" data-a="menu_toggle" data-k="chat"></button></div>
      <button class="w-btn secondary" data-k="bar~actions~action-1" data-record="A"><svg></svg><span>New chat</span></button>
      <button class="w-btn secondary" data-k="bar~actions~action-2" data-record="B"><svg></svg><span>New chat</span></button>
    </div></details></div></div>`;
  const nested = body.replace('w-menu-wrap"', 'w-menu-wrap open"').replace('</button></div>',
    '</button><div class="w-menu-popup" data-menu-for="chat"><button data-ev="press" data-k="fork">Fork</button></div></div>');
  const tab = await fixture(t, `
    export default function init(){window.events=[]}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},body:${JSON.stringify(body)}})}
    export function web_act(h,raw){
      const cmd=JSON.parse(raw);
      window.events.push(cmd.kind==='menu_toggle' || cmd.kind==='menu_close' ? cmd.kind : cmd.key);
      return JSON.stringify({ok:true,body:cmd.kind==='menu_toggle' ? ${JSON.stringify(nested)} : ${JSON.stringify(body)}});
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:320,height:568,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const menu=document.querySelector('details');
    menu.querySelector('summary').click();
    const chat=menu.querySelector('[data-k="chat"]');
    if(!getComputedStyle(chat,'::after').content.includes('Chat actions') || chat.offsetHeight<44) throw Error('missing touch label');
    const records=[...menu.querySelectorAll('[data-record]')].map(b=>b.dataset.record);
    const key=k=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true,cancelable:true}));
    chat.focus();
    chat.click();
    key('ArrowDown');
    if(document.activeElement.dataset.k!=='fork' || !document.activeElement.offsetHeight) throw Error('submenu unreachable');
    key('Escape');
    if(!menu.open || document.activeElement!==chat) throw Error('lost parent');
    chat.click();
    menu.querySelector('[data-k="fork"]').click();
    return [records,menu.open,window.events];
  })()`);
  assert.deepEqual(result,[['A','B'],false,['menu_toggle','menu_close','menu_toggle','fork']]);
});

test('a channel toolbar keeps the workspace drawer and both sets of actions across updates', async t => {
  const head = (lead, action) => `<div class="w-nav-head"><div class="w-nav-head-lead">${lead}</div>
    <div class="w-nav-actions"><details class="w-overflow-menu"><summary>More</summary><div class="w-menu-popup">
      <button data-ev="press" data-k="${action}">${action}</button></div></details></div></div>`;
  const page = (header, body, cls='') => `<div class="w-nav-shell ${cls}"><div class="w-nav-columns">
    <div class="w-nav-main">${header}<div class="w-nav-content">${body}</div></div></div></div>`;
  const body = page(head('<button class="w-sidebar-toggle" data-a="toggle_sidebar"></button>', 'team'),
    page(head('Channel', 'channel'), 'messages'), 'has-sidebar').replace('<div class="w-nav-columns">',
      '<aside><details class="w-nav-disclosure" open><summary>Team</summary></details></aside><div class="w-nav-columns">');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_act(handle,raw){window.action=JSON.parse(raw).key;return web_open_app()}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/chat',
      appId:'so.tilo.chat',client:{onChanges(){return ()=>{};}},onReady}));
    document.querySelector('summary').click();
    const more = document.querySelector('.w-overflow-menu summary');
    const up = () => more.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowUp',bubbles:true,cancelable:true}));
    if (!up()) throw Error('closed menu consumed navigation');
    more.click();
    up();
    if (document.activeElement.dataset.k !== 'team') throw Error('last action not focused');
    document.activeElement.click();
    if (more.parentElement.open) throw Error('menu stayed open');
    document.querySelector('.w-sidebar-toggle').click();
    return [window.action,document.querySelector('.w-nav-disclosure').open,document.querySelectorAll('.w-nav-head').length,
      document.querySelector('.has-sidebar').dataset.drawerOpen,
      [...document.querySelectorAll('.w-menu-popup button')].map(b=>b.textContent)];
  })()`);
  assert.deepEqual(result,['team',false,1,'true',['channel','team']]);
});

test('minimize reveals a clipped destination before landing and respects later manual scroll', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:'<div></div>'}); }
    export function web_set_reading(_, key, body) { return JSON.stringify({ok:true, body}); }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
  })()`);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:reduced ? [{name:'prefers-reduced-motion',value:'reduce'}] : []});
    for (const orientation of ['ltr','rtl','vertical']) {
      const result = await tab.evaluate(`(async () => {
        const vertical = '${orientation}' === 'vertical';
        const laneClass = vertical ? 'strip' : 'strip across';
        const dir = '${orientation}' === 'rtl' ? 'rtl' : 'ltr';
        const render = (state, keep) => {
          const win = state === 'min' ? '<section inert data-flight-to="note" data-k="window" ' +
            'style="position:absolute;left:70px;top:40px;width:260px;height:180px"></section>' : '';
          const tiles = Array.from({length:8}, (_,i) =>
            '<div class="w-magnify tiled" style="position:relative;flex:none;width:44px;height:44px" data-keep="' + i + '" ' +
            (i === 6 ? 'data-landing="note"><button><span style="display:block;width:16px;height:16px"></span></button>' +
              '<span class="w-dock-miniature" style="position:absolute;inset:3% 9% 28%"></span>' : '>') + '</div>').join('');
          pane.setReading('frame', win + '<div class="w-chrome-body" data-k="dock" dir="' + dir + '">' +
            '<div class="w-scroll ' + laneClass + '" data-keep="' + keep + '" style="display:flex;overflow:auto;' +
            'scrollbar-width:none;flex-direction:' + (vertical?'column':'row') + ';width:180px;height:180px">' +
            tiles + '</div></div><span>' + state + '</span>');
        };
        pane.setReading('frame', '<section data-k="front" data-flight-from="note" ' +
          'style="position:absolute;left:40px;top:25px;width:340px;height:193px"></section>');
        const original = pane.surface.querySelector('section').getBoundingClientRect();
        render('min', '0');
        const lane = pane.surface.querySelector('.strip');
        const frame = pane.surface.querySelector('section');
        const motion = frame.getAnimations()[0];
        const rect = el => el.getBoundingClientRect();
        const badge = lane.querySelector('[data-landing] button span');
        const arrival = badge.getAnimations()[0];
        if (!!arrival !== !!motion) throw Error('Badge ignored motion preference');
        if (arrival) {
          const picture = lane.querySelector('.w-dock-miniature');
          arrival.pause();
          arrival.currentTime = 0;
          const size = rect(picture).width;
          const small = rect(badge).width;
          arrival.currentTime = 220;
          if (rect(badge).width <= small || rect(picture).width !== size) throw Error('Badge moved its target');
          arrival.play();
        }
        if (motion) {
          motion.pause();
          motion.currentTime = 0;
          const first = rect(frame);
          if (['x','y','width','height'].some(key => Math.abs(original[key] - first[key]) > .01)) {
            throw Error('Window jumped as its dock changed size');
          }
          motion.currentTime = 120;
          if (Number(getComputedStyle(frame).opacity) < .9) throw Error('Window faded before reaching the shelf');
          motion.currentTime = 0;
          motion.play();
          await motion.finished;
        }
        const tile = rect(lane.querySelector('[data-landing]'));
        const destination = rect(frame), bounds = rect(lane);
        const visible = tile.left >= bounds.left && tile.right <= bounds.right &&
          tile.top >= bounds.top && tile.bottom <= bounds.bottom;
        const well = () => rect(lane.querySelector('.w-dock-miniature'));
        const fits = (box, target) => box.width <= target.width + 1 && box.height <= target.height + 1 &&
          Math.abs(target.x + target.width/2 - box.x - box.width/2) < 1 &&
          Math.abs(target.y + target.height/2 - box.y - box.height/2) < 1;
        const centered = !motion || fits(destination, well());
        render('done', '0');
        const manual = dir === 'rtl' ? -37 : 37;
        lane.scrollTo(vertical ? 0 : manual, vertical ? manual : 0);
        render('tick', '0');
        const at = () => Math.abs(lane.scrollLeft) + lane.scrollTop;
        const stayed = at() === 37;
        render('activate', '7');
        for (let i=0; i<60 && at()<170; i++) await new Promise(requestAnimationFrame);
        const revealed = at() >= 170;
        const origin = well();
        pane.setReading('frame', '<section data-k="return" data-flight-from="note" ' +
          'style="position:absolute;left:40px;top:25px;width:340px;height:193px"></section>');
        const restored = pane.surface.querySelector('section');
        const back = restored.getAnimations()[0];
        if (back) {
          back.pause();
          back.currentTime = 0;
          if (!fits(rect(restored), origin)) throw Error('Restore missed its miniature');
          back.finish();
        }
        return [!!motion, visible, centered, stayed, revealed, !!back];
      })()`);
      assert.deepEqual(result, [!reduced,true,true,true,true,!reduced], orientation);
    }
  }
  await tab.evaluate('pane.dispose()');
});

async function runningDock(t) {
  const {tab, css} = await assistantReadingFixture(t);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
    window.show = (apps, label='Notes') => {
      const tile = (id, name) => '<div class="w-layer" data-k="'+id+'"><div class="w-magnify tiled" style="--grow:.6">' +
        '<button class="w-btn tile large icon-only" aria-label="'+name+'"></button></div></div>';
      app.setReading('desktop','<div class="w-row" style="width:580px;justify-content:center;margin-top:150px">' +
        '<div class="w-chrome-body rounded" data-edge="bottom"><div class="w-scroll strip across">' +
        '<div class="w-row" style="gap:0">' + tile('notes',label) + tile('mail','Mail') +
        '<div class="w-drawing" data-k="resize" data-drag-start style="width:16px;height:44px"></div>' +
        apps.map(name=>tile(name,name)).join('') + '</div></div></div></div>');
    };
    show([]);
    window.pin = document.querySelector('[aria-label=Notes]');
    window.x = () => {
      const box = pin.getBoundingClientRect();
      if (document.elementFromPoint(box.left + box.width/2,box.top + box.height/2) !== pin) throw Error('lost click');
      return box.left;
    };
    window.slide = () => pin.closest('.w-layer').getAnimations()[0];
    window.frame = (animation, ms) => {
      animation.pause();
      animation.currentTime = ms;
      return x();
    };
  })()`);
  return tab;
}

test('a focused dock caption follows the painted icon through a slide and reversal', async t => {
  const tab = await runningDock(t);
  await tab.evaluate('pin.focus()');
  await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === 'Notes'");
  await tab.evaluate('window.sizes = () => [pin.getBoundingClientRect().width]');
  await settledDock(tab, false);
  const samples = await tab.evaluate(`(async () => {
    const tick = () => new Promise(requestAnimationFrame);
    const sample = async ms => {
      const motion = slide();
      motion.pause();
      motion.currentTime = ms;
      await tick();
      await tick();
      const label = document.querySelector('.w-dock-label').getBoundingClientRect();
      const face = pin.getBoundingClientRect();
      return {x:face.x+face.width/2, width:face.width, tip:label.x+label.width/2, gap:face.top-label.bottom};
    };
    show(['Tasks', 'Files']);
    const start = await sample(0), middle = await sample(50);
    show([]);
    const reverse = await sample(0), returning = await sample(60), end = await sample(205);
    app.dispose();
    return [start,middle,reverse,returning,end];
  })()`);
  const [start,middle,reverse,returning,end] = samples;
  assert.ok(middle.x < start.x - 10 && returning.x > reverse.x + 5);
  assert.ok(Math.abs(middle.x - reverse.x) < 1 && Math.abs(start.x - end.x) < 1, JSON.stringify(samples));
  assert.ok(Math.abs(middle.width - reverse.width) < 1 && Math.abs(start.width - end.width) < 1, JSON.stringify(samples));
  for (const sample of samples) {
    assert.ok(Math.abs(sample.tip - sample.x) < 1 && sample.gap >= 10, JSON.stringify(samples));
  }
});

test('opening and closing running apps slides the live dock without a minimize or a restart', async t => {
  const tab = await runningDock(t);
  const result = await tab.evaluate(`(() => {
    const start = x();
    show(['Tasks']);
    const first = slide();
    const began = frame(first, 0);
    const task = document.querySelector('[aria-label=Tasks]').closest('.w-layer');
    const fade = task.getAnimations()[0];
    frame(fade, 60);
    const opacity = Number(getComputedStyle(task).opacity);
    const middle = frame(first, 70);
    show(['Tasks'], 'Notes, 2 new');
    const stable = slide() === first;
    show(['Tasks','Files']);
    const continued = frame(slide(), 0);
    const kept = task.getAnimations().includes(fade) && Number(getComputedStyle(task).opacity) === opacity;
    const later = frame(slide(), 80);
    show([]);
    const back = frame(slide(), 0);
    const end = frame(slide(), 210);
    return [Math.abs(began-start)<.1, middle<start-5, stable, opacity>0 && opacity<1, kept,
      Math.abs(continued-middle)<.1, later<middle-5, Math.abs(back-later)<.1, Math.abs(end-start)<.1];
  })()`);
  assert.deepEqual(result, Array(9).fill(true));
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.waitFor('!slide()');
  assert.ok(await tab.evaluate(`(() => {
    const before = x();
    show(['Tasks']);
    return x() < before && !slide() && !document.querySelector('[aria-label=Tasks]').closest('.w-layer').getAnimations().length;
  })()`));
  await tab.evaluate('app.dispose()');
});

test('the dock opens a preview slot and reverses from the visible shortcut without losing clicks', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:'<div></div>'}); }
    export function web_set_reading(_, key, body) { return JSON.stringify({ok:true,body}); }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:720,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
    window.show = (held, label='Mail') => {
      const tile = (id, name, landing='') => '<div class="w-layer" data-k="'+id+'">' +
        '<div class="w-magnify tiled" style="zoom:'+(held?1:1.25)+';--grow:.6" '+landing+'>' +
        '<button class="w-btn tile large icon-only" aria-label="'+name+'"></button></div></div>';
      app.setReading('desktop','<div class="w-row" style="width:390px;justify-content:center;margin-top:180px">' +
        '<div class="w-chrome-body rounded" data-edge="bottom"><div class="w-scroll strip across">' +
        '<div class="w-row" style="gap:0">' + (held?tile('note','Restore','data-landing="note"'):'') +
        '<div class="w-drag-run" data-k="pins">' + ['Launcher',label,'Files','Chat','Notes'].map((name,i)=>
          '<div class="w-part" data-run-item="'+i+'">'+tile('pin'+i,name)+'</div>').join('') +
        '</div><div class="w-drawing" data-k="resize" data-drag-start style="width:16px;height:44px"></div>' +
        '</div></div></div></div>');
    };
    show(false);
    window.button = document.querySelector('[aria-label=Launcher]');
    window.at = () => {
      const r = button.getBoundingClientRect();
      const x = r.left+r.width/2, y = r.top+r.height/2;
      if (Math.abs(r.width-r.height) > .1 || !button.contains(document.elementFromPoint(x,y))) throw Error('miss at '+x);
      const grip = document.querySelector('[data-drag-start]').getBoundingClientRect();
      const last = document.querySelector('[aria-label=Notes]').getBoundingClientRect();
      if (grip.left < last.right || grip.left-last.right > 10) throw Error('resize grip left the last icon');
      return x;
    };
    window.motion = () => button.closest('.w-layer').getAnimations()[0];
  })()`);
  const result = await tab.evaluate(`(() => {
    const start = at();
    show(true);
    const slide = motion();
    slide.pause();
    slide.currentTime = 0;
    const continuous = Math.abs(start-at()) < .1;
    slide.currentTime = 45;
    const midway = at();
    show(true,'Mail, 2 new');
    const same = slide === motion();
    show(false);
    const back = motion();
    back.pause();
    back.currentTime = 0;
    const reversed = Math.abs(midway-at()) < .1;
    back.currentTime = 70;
    return [continuous,midway > start+5,same,reversed,at() < midway];
  })()`);
  assert.deepEqual(result,[true,true,true,true,true]);
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.waitFor('!motion()');
  assert.equal(await tab.evaluate('show(true); !motion() && at() > 80'),true);
  await tab.evaluate('app.dispose()');
});

test('a minimizing window follows a moving dock preview without a new flight', async t => {
  const {tab, css} = await assistantReadingFixture(t);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
  })()`);
  for (const mode of ['scroll', 'hover', 'side']) {
    const result = await tab.evaluate(`(async () => {
      const side = '${mode}' === 'side', scroll = '${mode}' === 'scroll';
      const tiles = Array.from({length:5}, (_, i) =>
        '<div class="w-layer"><div class="w-magnify tiled' + (side ? ' vertical' : '') +
        '" style="--grow:.65"' + (i === 2 ? ' data-landing="doc"' : '') + '>' +
        '<button class="w-btn tile icon-only" aria-label="App ' + i + '">' + i + '</button>' +
        (i === 2 ? '<span class="w-dock-miniature"></span>' : '') + '</div></div>').join('');
      app.setReading('frame', '<section inert data-flight-to="doc" data-k="doc" ' +
        'style="position:absolute;left:35px;top:20px;width:320px;height:205px"></section>' +
        '<div class="w-chrome-body rounded" data-edge="' + (side ? 'leading' : 'bottom') +
        '" style="position:absolute;left:85px;top:95px;width:max-content">' +
        '<div class="w-scroll strip' + (side ? '' : ' across') + '" style="' +
        (scroll ? 'width:195px;overflow:auto' : '') + '"><div class="w-drag-run">' + tiles + '</div></div></div>');
      const frame = app.surface.querySelector('section');
      const motion = frame.getAnimations()[0];
      motion.pause();
      motion.currentTime = 105;
      const box = node => {
        const r = node.getBoundingClientRect();
        return [r.x+r.width/2,r.y+r.height/2,r.width,r.height,Number(getComputedStyle(node).opacity)];
      };
      const picture = app.surface.querySelector('.w-dock-miniature');
      const first = box(picture), before = box(frame);
      if (scroll) app.surface.querySelector('.strip').scrollLeft = 28;
      else {
        const face = app.surface.querySelectorAll('button')[1];
        const [clientX,clientY] = box(face);
        face.dispatchEvent(new PointerEvent('pointerover',{bubbles:true,pointerType:'mouse',clientX,clientY}));
      }
      for (let i=0; i<24; i++) await new Promise(requestAnimationFrame);
      const final = box(picture);
      const continuous = motion === frame.getAnimations()[0] && motion.currentTime === 105 &&
        box(frame).every((n,i) => Math.abs(n-before[i]) < .03);
      motion.finish();
      const [x,y,w,h] = box(frame);
      const moved = Math.hypot(first[0]-final[0],first[1]-final[1]);
      const error = Math.hypot(x-final[0],y-final[1]);
      app.setReading('frame','<div></div>');
      return {continuous,moved,error,fit:w<=final[2]+1 && h<=final[3]+1};
    })()`);
    assert.ok(result.continuous && result.moved > 2 && result.error < 1 && result.fit,
      mode + ' ' + JSON.stringify(result));
  }
  await tab.evaluate('app.dispose()');
});

test('a second minimize recenters both destinations without restarting the first window', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:'<div></div>'}); }
    export function web_set_reading(_, key, body) { return JSON.stringify({ok:true,body}); }
    export function web_close_app() {}
  `);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    let app;
    await new Promise(onReady => app = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
    try {
      const render = ids => app.setReading('desktop', ids.map(id =>
        '<section inert data-k="' + id + '" data-flight-to="' + id + '" ' +
        'style="position:absolute;left:40px;top:35px;width:380px;height:240px"></section>').join('') +
        '<div data-k="dock" style="display:flex;justify-content:center;position:absolute;bottom:0;width:100%">' +
        ids.map(id => '<div data-landing="' + id + '" style="width:74px;height:74px"></div>').join('') + '</div>');
      const pose = node => {
        const r = node.getBoundingClientRect();
        return [r.x+r.width/2, r.y+r.height/2, r.width, r.height, Number(getComputedStyle(node).opacity)];
      };
      render(['note']);
      const note = app.surface.querySelector('section');
      const motion = note.getAnimations()[0];
      motion.pause();
      motion.currentTime = 110;
      const before = pose(note);
      render(['note','tasks']);
      const continuous = note.getAnimations()[0] === motion && pose(note).every((n,i) => Math.abs(n-before[i]) < .02);
      const distances = [...app.surface.querySelectorAll('section')].map(frame => {
        const tile = app.surface.querySelector('[data-landing="' + frame.dataset.flightTo + '"]');
        frame.getAnimations()[0].finish();
        const [x,y] = pose(frame);
        const [tx,ty] = pose(tile);
        return Math.hypot(x-tx,y-ty) < .1;
      });
      return {continuous,distances};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,{continuous:true,distances:[true,true]});
});

test('window flights follow repeated resizes without jumping or restarting', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:'<div></div>'}); }
    export function web_set_reading(_, key, body) { return JSON.stringify({ok:true, body}); }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
    }));
    const surface = pane.surface;
    Object.assign(surface.style, {position:'relative', flex:'none', width:'700px', height:'500px'});
    const tile = '<div data-landing="doc" style="position:absolute;right:32px;bottom:10px;width:48px;height:48px"></div>';
    const layout = (outgoing, inset, title = 'Notes') => {
      pane.setReading('frame', '<section data-k="win" title="' + title + '" style="position:absolute;inset:' + inset + '" ' +
        (outgoing ? 'inert data-flight-to="doc"></section>' + tile : 'data-flight-from="doc"></section>'));
    };
    const show = outgoing => {
      layout(outgoing, '20px 32px 84px 44px');
      const motion = surface.querySelector('section').getAnimations()[0];
      motion.pause();
      motion.currentTime = 0;
      return motion;
    };
    const pose = () => {
      const el = surface.querySelector('section');
      const r = el.getBoundingClientRect();
      return [r.x,r.y,r.width,r.height,Number(getComputedStyle(el).opacity)];
    };
    const checkPose = before => {
      if (pose().some((n,i) => Math.abs(n-before[i]) > .02)) throw Error('Jump from ' + before + ' to ' + pose());
    };
    const resize = async (motion, time, width, height) => {
      motion.currentTime = time;
      const before = pose();
      Object.assign(surface.style, {width:width+'px', height:height+'px'});
      await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      checkPose(before);
      if (surface.querySelector('section').getAnimations()[0] !== motion) throw Error('Restarted');
    };
    // A shell update can snap or maximize a window without resizing
    // the browser. Keep the painted rectangle and animation clock.
    const reflow = (motion, outgoing, time, inset) => {
      motion.currentTime = time;
      const before = pose();
      layout(outgoing, inset);
      checkPose(before);
      if (surface.querySelector('section').getAnimations()[0] !== motion) throw Error('Restarted on reflow');
      motion.currentTime = time + 10;
      const frames = JSON.stringify(motion.effect.getKeyframes());
      layout(outgoing, inset, 'Renamed note');
      if (JSON.stringify(motion.effect.getKeyframes()) !== frames) throw Error('Rebuilt motion on title change');
    };
    const down = show(true);
    reflow(down, true, 40, '24px 28px 80px 40px');
    await resize(down, 65, 550, 620);
    await resize(down, 135, 390, 560);
    await resize(down, 200, 610, 420);
    down.finish();
    const [x,y,w,h] = pose();
    const target = surface.querySelector('[data-landing]').getBoundingClientRect();
    if (Math.abs(x+w/2-target.x-24) > .02 || Math.abs(y+h/2-target.y-24) > .02) throw Error('Missed dock');
    pane.setReading('frame', tile);
    const up = show(false);
    await resize(up, 60, 470, 540);
    reflow(up, false, 90, '0px 0px 72px 0px');
    await resize(up, 135, 680, 480);
    const returning = pose();
    window.reversed = show(true);
    checkPose(returning);
    await resize(reversed, 90, 400, 580);
  })()`);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  assert.equal(await tab.evaluate(`reversed.finished.then(() =>
    getComputedStyle(pane.surface.querySelector('section')).opacity)`), '0');
  await tab.evaluate('pane.dispose()');
});

test('minimize follows its dock tile, reverses in place and respects reduced motion', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const buttons = '<button data-k="min" data-ev="press">Minimize</button><button data-k="restore" data-ev="press">Restore</button>';
    const frame = '<section data-k="win" style="position:absolute;left:40px;top:80px;width:400px;height:200px" ';
    const tile = '<div data-landing="tile" style="position:absolute;left:640px;top:400px;width:40px;height:40px"></div>';
    const page = html => JSON.stringify({ok:true, handle:1, body:buttons + html});
    export function web_open_app() {
      window.done = 0;
      return page(frame + '></section>');
    }
    export function web_act(handle, raw) {
      const {key,event} = JSON.parse(raw);
      if (key === 'win' && event === 'departed') { window.done++; return page(tile); }
      if (key === 'restore') return page(frame + 'data-flight-from="tile"></section>');
      return page(frame + 'inert data-flight-to="tile" data-departed></section>' + tile);
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/shell', appId: 'so.tilo.shell',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    window.press = key => document.querySelector('[data-k="' + key + '"]').click();
    press('min');
    const first = document.querySelector('[data-flight-to]').getAnimations()[0];
    window.windowPose = () => {
      const el = document.querySelector('section');
      const r = el.getBoundingClientRect();
      return [r.x, r.y, r.width, r.height, Number(getComputedStyle(el).opacity)];
    };
    window.samePose = before => windowPose().every((n,i) => Math.abs(n-before[i]) < .01);
    window.resting=windowPose();
    first.pause();
    first.currentTime = 115;
    const outgoing = windowPose();
    if (outgoing[4] !== 1) throw Error('Background shows through the departing window');
    press('restore');
    if (first.playState !== 'idle' || !samePose(outgoing)) throw Error('jump on restore');
    const reverse = document.querySelector('section').getAnimations()[0];
    reverse.pause();
    reverse.currentTime = 95;
    const incoming = windowPose();
    press('min');
    if (reverse.playState !== 'idle' || !samePose(incoming)) throw Error('jump on minimize');
    const frame = document.querySelector('[data-flight-to]');
    const flight = frame.getAnimations()[0];
    flight.finish();
    const box = frame.getBoundingClientRect();
    const tile = document.querySelector('[data-landing]').getBoundingClientRect();
    window.folded = [tile.x,tile.y + tile.height / 4,tile.width,tile.height / 2,0];
    window.landed = Math.abs(box.x + box.width / 2 - tile.x - tile.width / 2) < 1
      && Math.abs(box.y + box.height / 2 - tile.y - tile.height / 2) < 1;
  })()`);
  assert.equal(await tab.evaluate('landed'), true);
  await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
  assert.equal(await tab.evaluate('done'), 1);
  await tab.evaluate(`(() => {
    press('restore');
    const restore = document.querySelector('section').getAnimations()[0];
    restore.pause();
    restore.currentTime = 0;
    if (!samePose(folded)) throw Error('missed dock tile: ' + windowPose());
    restore.finish();
    if (!samePose(resting)) throw Error('missed window bounds');
  })()`);
  await tab.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-reduced-motion', value: 'reduce'}]});
  await tab.evaluate("press('min')");
  assert.equal(await tab.evaluate('done'), 2);
  await tab.evaluate("press('restore')");
  assert.equal(await tab.evaluate("document.querySelector('section').getAnimations().length"), 0);
  assert.equal(await tab.evaluate("document.querySelector('[data-flight-to]') === null"), true);
  await tab.evaluate('pane.dispose()');
});

test('file clicks preview, extend the selection and activate on the second click', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      window.actions = [];
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-vlist" data-k="folder" data-select-value data-select-many>' +
        ['notes','report','budget'].map((name,i) => '<div data-list-value="' + name + '"' +
          (i ? '' : ' aria-current="true"') + '><div data-ev="activate" class="w-list-row" data-k="' +
          name + '">' + name + '</div></div>').join('') + '</div>'});
    }
    export function web_act(handle, raw) {
      const {event,key,value} = JSON.parse(raw);
      window.actions.push([event,key,value ?? null]);
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `);
  assert.deepEqual(await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/files', appId: 'so.tilo.files',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    const row = document.querySelector('[data-k="budget"]');
    for (const opt of [{ctrlKey:true},{shiftKey:true},{},{detail:2}]) {
      row.dispatchEvent(new MouseEvent('click', {bubbles:true, detail:1, ...opt}));
    }
    pane.dispose();
    return actions;
  })()`), [
    ['selected_values', 'folder', ['notes', 'budget']],
    ['selected_values', 'folder', ['notes', 'report', 'budget']],
    ['select_value', 'folder', 'budget'],
    ['activate', 'budget', null],
  ]);
});

test('reaction counts follow their own emoji through edits without moving keyboard focus', async t => {
  const tab = await fixture(t);
  assert.deepEqual(await tab.evaluate(`(async () => {
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const strip = document.body.appendChild(document.createElement('div'));
    const show = rows => {
      const next = document.createElement('div');
      for (const [emoji,count] of rows) {
        const button = next.appendChild(document.createElement('button'));
        button.className = 'w-reaction';
        button.dataset.k = 'message.reactions';
        button.dataset.val = emoji;
        button.textContent = emoji;
        button.appendChild(document.createElement('span')).textContent = count;
      }
      morphChildren(strip, next, document.activeElement, false);
    };
    show([['👍',1],['🎉',2]]);
    const party = strip.lastChild;
    party.focus();
    show([['🎉',3],['👍',1]]);
    const count = party.querySelector('span');
    const pulse = count.getAnimations()[0];
    show([['🎉',3]]);
    return [document.activeElement === party, party.dataset.val, count.textContent,
      !!pulse && count.getAnimations()[0] === pulse];
  })()`), [true,'🎉','3',true]);
});

test('the emoji picker targets one live message and never fires on dismissal', async t => {
  const body = '<div class="w-msg" data-row="note"><button data-k="react" data-ev="pick" data-emoji-picker>Add reaction</button></div>';
  const tab = await fixture(t, `
    export default function init(){ window.picks = []; }
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_set_reading(h,k,body){return JSON.stringify({ok:true,body})}
    export function web_emoji(query,group,tone){
      const up = tone ? '👍🏾' : '👍';
      const choices = query ? (query==='up' ? [[up,'Thumbs up']] : [])
        : group === 0 ? [['🍋','Lemon']] : [[up,'Thumbs up'],['🚀','Rocket']];
      return JSON.stringify({title:'Emoji',search:'Search',close:'Close',skin:'Skin',categories:'Categories',
        tones:[['👍','Default'],['👍🏾','Darker']],groups:[['🍕','Food']],choices,empty:'None'});
    }
    export function web_act(h,raw){window.picks.push(JSON.parse(raw));return JSON.stringify({ok:true})}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:320,height:568,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`(async () => {
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app=mountTilolangApp({container:document.body,
      appDir:'apps/tl/chat',appId:'so.tilo.chat',onReady}));
    window.openPicker=()=>document.querySelector('[data-emoji-picker]').click();
    openPicker();
  })()`);
  const key = async key => {
    const windowsVirtualKeyCode = {Escape:27, Enter:13, ArrowDown:40}[key];
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key,windowsVirtualKeyCode,text:key==='Enter'?'\r':''});
    await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key,code:key,windowsVirtualKeyCode});
  };
  assert.deepEqual(await tab.evaluate(`(() => {
    const panel=document.querySelector('dialog[open]');
    const group=panel.querySelector('select');
    group.selectedIndex=1;group.dispatchEvent(new Event('change'));
    const result=panel.querySelector('.w-emoji-btn');
    return [picks.length, panel.offsetWidth<=innerWidth, result.offsetHeight>=44, result.textContent];
  })()`), [0,true,true,'🍋']);
  await key('Escape');
  await tab.waitFor('!document.querySelector("dialog[open]")',{timeout:2000});
  await tab.evaluate(`(() => {
    openPicker();
    const panel=document.querySelector('dialog[open]');
    const tone=panel.querySelectorAll('select')[1];
    tone.selectedIndex=1;tone.dispatchEvent(new Event('change'));
    panel.querySelector('input').focus();
  })()`);
  await tab.send('Input.insertText',{text:'up'});
  await key('ArrowDown');
  assert.equal(await tab.evaluate('document.activeElement.textContent'), '👍🏾');
  await key('Enter');
  await tab.waitFor('picks.length === 1',{timeout:2000});
  assert.deepEqual(await tab.evaluate('picks'), [{kind:'fire',level:'root',event:'pick',key:'react',value:'👍🏾'}]);
  await tab.evaluate(`openPicker();app.setReading('chat',${JSON.stringify(body.replace('data-row="note"', 'data-row="other"'))})`);
  assert.deepEqual(await tab.evaluate('[!!document.querySelector("dialog[open]"),picks.length]'),[false,1]);
  await tab.evaluate('app.dispose()');
});

test('Tab visits each dialogue action row once and arrows move without activating an action', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const actions = ['copy','reply','pin','trash'].map(icon =>
    `<button class="w-btn icon-only" data-icon="${icon}" ${icon === 'pin' ? 'disabled' : ''}>${icon}</button>`).join('');
  const body = `<button id="before">Before</button><div data-dialogue class="w-vlist" data-page-column>
    <div class="w-msg w-list-item" data-mine="1"><article class="w-reading">Question</article>
      <div class="w-hover-toolbar">${actions}</div></div>
    <div class="w-msg w-list-item" data-agent="1"><article class="w-reading">Answer</article>
      <div class="w-row" dir="rtl">${actions}</div></div></div><button id="after">After</button>`;
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_close_app(){}
  `, {}, {args:['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4']});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    window.clicks = 0;
    document.addEventListener('click',()=>window.clicks++);
    document.querySelector('#before').focus();
  })()`);
  const press = async (key, windowsVirtualKeyCode, modifiers = 0) => {
    for (const type of ['keyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode,modifiers});
    }
    return tab.evaluate(`(()=>{
      const b = document.activeElement, row = b.closest('[role="toolbar"]');
      return row ? [row.className,b.dataset.icon,getComputedStyle(row).opacity] : b.id;
    })()`);
  };
  assert.deepEqual(await press('Tab',9), ['w-hover-toolbar','copy','1']);
  assert.deepEqual(await press('ArrowRight',39), ['w-hover-toolbar','reply','1']);
  assert.deepEqual(await press('ArrowRight',39), ['w-hover-toolbar','trash','1']);
  assert.deepEqual(await press('Tab',9), ['w-row','copy','1']);
  assert.deepEqual(await press('ArrowLeft',37), ['w-row','reply','1']);
  assert.equal(await press('Tab',9), 'after');
  assert.deepEqual(await press('Tab',9,8), ['w-row','reply','1']);
  assert.equal(await tab.evaluate('window.clicks'), 0);
});

test('own prompts keep actions beside the text on touch and below it on desktop', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const more = '<button class="w-btn icon-only w-msg-more">More</button>';
  const time = '<time class="w-msg-time" title="Oct 29, 10:00 AM">10:00 AM</time>';
  const body = '<div class="w-vlist" data-page-column data-dialogue="1">' +
    ['first', 'next', 'other'].map(id => `<div class="w-list-item w-msg${id === 'next' ? ' grouped' : ''}"
      data-k="${id}" ${id === 'other' ? '' : 'data-mine="1"'}>
      ${id === 'next' ? time.replace('w-msg-time', 'w-msg-time grouped-time') + more :
        '<div class="w-msg-head"><span class="w-msg-author">Ada</span>' + time + more + '</div>'}
      <article class="w-reading"><p>${id === 'first' ? 'Long prompt. '.repeat(60) : id}</p></article>
      <div class="w-hover-toolbar"><button class="w-btn icon-only" data-k="reply-${id}"
        data-ev="press" aria-label="Reply"></button></div><div class="w-part"></div></div>`).join('') + '</div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_set_reading(handle,key,body){return JSON.stringify({ok:true,body})}
    export function web_act(handle,raw){window.action=JSON.parse(raw).key;return web_open_app()}
    export function web_close_app(){}
  `, {}, {args:['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4']});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const list = document.querySelector('.w-vlist');
    const [first, next, other] = list.children;
    const rect = (row, sel) => row.querySelector(sel).getBoundingClientRect();
    list.style.cssText = 'width:640px;height:220px;overflow:auto';
    const desktop = [first, next].every(row => {
      row.querySelector('.w-hover-toolbar button').focus();
      const text = rect(row,'.w-reading'), tools = rect(row,'.w-hover-toolbar'), time = rect(row,'time');
      return tools.width > 0 && tools.top >= text.bottom && tools.right <= time.left && time.width > 1;
    });
    list.style.width = '310px';
    const narrow = ['ltr','rtl'].every(dir => {
      list.dir = dir;
      list.scrollTop = 120;
      const trigger = rect(first,'.w-msg-more');
      return trigger.top >= list.getBoundingClientRect().top &&
        rect(other,'.w-msg-author').width > 1 &&
        rect(other,'.w-reading').width === other.clientWidth && list.scrollWidth <= list.clientWidth &&
        [first,next].every(row => {
          const menu = rect(row,'.w-msg-more'), text = rect(row,'.w-reading');
          return menu.width >= 44 && menu.height >= 44 &&
            (menu.left >= text.right || menu.right <= text.left) && menu.bottom > text.top;
        });
    });
    next.querySelector('.w-msg-more').click();
    app.setReading('thread',${JSON.stringify(body.replace('>other</p>', '>other continued</p>'))});
    const sheet = next.querySelector('.w-hover-toolbar');
    const stamped = sheet.matches(':popover-open') && getComputedStyle(sheet,'::after').content.includes('Oct 29');
    sheet.querySelector('button').click();
    app.dispose();
    return {desktop,narrow,stamped,action:window.action};
  })()`);
  assert.deepEqual(result, {desktop:true,narrow:true,stamped:true,action:'reply-next'});
});

test('a touch laptop keeps message actions beside their prompt even with a mouse connected', async t => {
  const tab = await fixture(t, null, {}, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=6'],
  });
  await tab.send('Emulation.setDeviceMetricsOverride',{width:800,height:600,deviceScaleFactor:1,mobile:false});
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div data-tl-app="so.tilo.assistant"><div class="w-vlist" data-page-column data-dialogue>' +
      '<div class="w-msg w-list-item" data-mine="1"><div class="w-msg-head"><time class="w-msg-time">10:00</time>' +
      '<button class="w-btn icon-only w-msg-more">More</button></div><article class="w-reading">Update</article>' +
      '<div class="w-hover-toolbar" popover="auto">' +
      ['Copy','Reply','Fork','Edit','Pin','Delete'].map(label =>
        '<button class="w-btn icon-only" aria-label="' + label + '"></button>').join('') + '</div></div>' +
      '<div class="w-msg" data-agent><div class="w-row"><button class="w-btn icon-only" data-icon="copy"></button>' +
      '<button class="w-btn icon-only" data-icon="reply"></button></div></div></div></div>';
    window.more = document.querySelector('.w-msg-more');
    window.menu = document.querySelector('.w-hover-toolbar');
    more.popoverTargetElement = menu;
    menu.dataset.excerpt = 'Update';
    menu.dataset.stamp = '10:00';
    window.list = document.querySelector('.w-vlist');
    list.style.cssText='position:fixed;left:40px;width:690px';
  })()`);
  for (const [top,dir] of [[20,'ltr'],[275,'ltr'],[275,'rtl'],[470,'ltr']]) {
    const result = await tab.evaluate(`(async()=>{
      list.style.top = '${top}px';
      list.dir = '${dir}';
      const trigger = more.getBoundingClientRect();
      const reply = document.querySelector('[data-icon="reply"]').getBoundingClientRect();
      const reachable = document.elementFromPoint(trigger.x + 22, trigger.y + 22) === more;
      more.focus();
      more.click();
      const box = menu.getBoundingClientRect();
      await Promise.all(menu.getAnimations().map(a=>a.finished));
      const last = menu.lastElementChild.getBoundingClientRect();
      const gap = Math.max(trigger.top-box.bottom, box.top-trigger.bottom, trigger.left-box.right, box.left-trigger.right);
      menu.hidePopover();
      return {reachable, targets:[trigger,reply,last].every(r=>r.width>=44 && r.height>=44),
        fits:box.left>=0 && box.top>=0 && box.right<=innerWidth && box.bottom<=innerHeight && last.bottom<=box.bottom,
        adjacent:gap>=0 && gap<=12};
    })()`);
    assert.deepEqual(result, {reachable:true,targets:true,fits:true,adjacent:true}, `${top} ${dir}`);
  }
});

test('message sheets release the target while fading and reverse on a second tap', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = '<div class="w-list-item w-msg"><div class="w-msg-head">Ada' +
    '<button class="w-btn w-msg-more">More</button></div><div class="w-reading">Team update</div>' +
    '<div class="w-hover-toolbar"><button class="w-btn icon-only" aria-label="Reply"></button></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:720,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    window.trigger = document.querySelector('.w-msg-more');
    window.sheet = document.querySelector('.w-hover-toolbar');
    trigger.focus();
    trigger.click();
  })()`);
  const settle = () => tab.evaluate("Promise.all(sheet.getAnimations().map(a=>a.finished)).then(()=>true)");
  await settle();
  const result = await tab.evaluate(`(async()=>{
    const rect = sheet.getBoundingClientRect();
    sheet.firstElementChild.focus();
    sheet.hidePopover();
    for (const motion of sheet.getAnimations()) {
      motion.pause();
      motion.currentTime = motion.effect.getComputedTiming().duration / 2;
    }
    await new Promise(requestAnimationFrame);
    const midway = Number(getComputedStyle(sheet).opacity);
    const fading = midway > 0 && midway < 1 && sheet.offsetWidth === rect.width &&
      getComputedStyle(sheet,'::before').content.includes('Team update');
    const released = document.activeElement === trigger &&
      !sheet.contains(document.elementFromPoint(rect.x+22,rect.bottom-22));
    trigger.click();
    const reversed = Math.abs(Number(getComputedStyle(sheet).opacity)-midway) < .01;
    return {fading,released,reversed};
  })()`);
  assert.deepEqual(result,{fading:true,released:true,reversed:true});
  await settle();
  assert.equal(await tab.evaluate("sheet.matches(':popover-open') && getComputedStyle(sheet).opacity === '1'"),true);
  await tab.evaluate("new Promise(done=>{sheet.addEventListener('toggle',()=>done(true),{once:true});sheet.hidePopover()})");
  await settle();
  assert.equal(await tab.evaluate("!sheet.hasAttribute('popover') && !sheet.offsetWidth"),true);
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.equal(await tab.evaluate(`trigger.click(); sheet.getBoundingClientRect(); sheet.hidePopover(); sheet.offsetWidth`),0);
  await tab.evaluate('app.dispose()');
});

test('touch actions open for one message and keep their target across a streaming update', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const more = '<button type="button" class="w-btn icon-only w-msg-more" data-stop-prop="true">…</button>';
  const body = ['one', 'two'].map((id, i) => `<div class="w-list-item w-msg${i ? ' grouped' : ''}" data-k="${id}">
    ${i ? more : '<div class="w-msg-head">Assistant' + more + '</div>'}
    <div class="w-reading">Message ${id}</div>
    <div class="w-hover-toolbar" data-stop-prop="true" role="toolbar">
      <button class="w-btn icon-only" data-ev="press" data-k="reply-${id}" aria-label="Reply"></button>
      <div class="w-menu-wrap"><button class="w-btn icon-only" data-a="menu_toggle"
        data-k="about-${id}" aria-label="About Ada"></button></div>
      <button class="w-btn destructive icon-only" data-ev="press" data-k="delete-${id}" aria-label="Delete"></button>
    </div></div>`).join('');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_set_reading(handle,key,body){return JSON.stringify({ok:true,body})}
    export function web_act(handle,raw){
      const {kind,key}=JSON.parse(raw);
      if (kind==='menu_toggle') {
        const doc=new DOMParser().parseFromString(JSON.parse(web_open_app()).body,'text/html');
        const wrap=doc.querySelector('[data-k="'+key+'"]').parentElement;
        wrap.classList.add('open');
        wrap.insertAdjacentHTML('beforeend','<div class="w-popover-body">Ada</div>');
        return JSON.stringify({ok:true,body:doc.body.innerHTML});
      }
      window.action=key;
      return web_open_app();
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:320,height:480,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const trigger = document.querySelectorAll('.w-msg-more')[1];
    const tools = document.querySelectorAll('.w-hover-toolbar')[1];
    const rect = trigger.getBoundingClientRect();
    const compact = !tools.offsetHeight && rect.height >= 44 && rect.width >= 44 &&
      document.querySelector('.grouped .w-reading').getBoundingClientRect().right <= rect.left &&
      document.elementFromPoint(rect.x + 22, rect.y + 22) === trigger;
    document.body.style.setProperty('--tilo-danger', 'rgb(185, 24, 16)');
    trigger.click();
    const opening = getComputedStyle(tools, '::before').content;
    app.setReading('thread', ${JSON.stringify(body.replace('Message two','Message two continued'))});
    const excerpt = opening.includes('Message two') &&
      getComputedStyle(tools, '::before').content.includes('Message two continued');
    const button = tools.querySelector('button');
    const r = button.getBoundingClientRect();
    const visible = tools.matches(':popover-open') && r.height >= 44 && r.left >= 0 && r.right <= innerWidth &&
      r.bottom <= innerHeight && getComputedStyle(button,'::after').content.includes('Reply');
    const danger = getComputedStyle(tools.querySelector('.destructive')).color === 'rgb(185, 24, 16)';
    button.click();
    const closed = !tools.matches(':popover-open');
    trigger.click();
    const about = tools.querySelector('[data-a="menu_toggle"]');
    const labeled = getComputedStyle(about,'::after').content.includes('About Ada');
    about.click();
    const card = tools.querySelector('.w-popover-body')?.getBoundingClientRect();
    const nested = tools.matches(':popover-open') && card?.height > 0 && card.bottom <= innerHeight;
    app.dispose();
    return {compact, visible, excerpt, danger, closed, labeled, nested, action:window.action};
  })()`);
  assert.deepEqual(result, {compact:true, visible:true, excerpt:true, danger:true, closed:true, labeled:true, nested:true, action:'reply-two'});
});

test('fallback touch message actions stay below the reply and fit a narrow conversation', async t => {
  const tab = await fixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-vlist" data-page-column style="width:260px">' +
      '<div class="w-list-item w-msg"><div class="w-msg-head">Assistant</div>' +
      '<div class="w-reading">Here is your draft.</div><div class="w-hover-toolbar">' +
      ['Copy','Reply','Regenerate','Continue','Pin'].map(label =>
        '<button class="w-btn icon-only" aria-label="' + label + '"></button>').join('') +
      '</div></div><div class="w-list-item w-msg">Next message</div></div>';
    const list = document.querySelector('.w-vlist');
    const bottom = list.querySelector('.w-reading').getBoundingClientRect().bottom;
    const next = list.lastElementChild.getBoundingClientRect().top;
    const visible = getComputedStyle(list.querySelector('.w-hover-toolbar')).opacity === '1';
    const reachable = [...list.querySelectorAll('button')].every(button => {
      const r = button.getBoundingClientRect();
      return r.width >= 44 && r.height >= 44 && r.top >= bottom && r.bottom <= next &&
        document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === button;
    });
    return {visible, reachable, fits:list.scrollWidth <= list.clientWidth};
  })()`);
  assert.deepEqual(result, {visible:true, reachable:true, fits:true});
});

async function hostedConversationFixture(t, options = {}) {
  const tab = await fixture(t, null, {}, options);
  const script = ['./reply-motion.mjs', './reading-copy.mjs', './pane-divider.mjs', './visible-viewport.mjs', './slider.mjs', '../../../tilo-runtime/src/device/keep/web/page/page.mjs']
    .map(path => readFileSync(new URL(path, import.meta.url), 'utf8')).join('\n');
  const css = sliderCss + readFileSync(new URL('../../../../ui/ui-base/src/page.css', import.meta.url), 'utf8') + switchCss;
  await tab.evaluate(`(() => {
    window.hostedURL = URL.createObjectURL(new Blob([${JSON.stringify(script)}], {type:'text/javascript'}));
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
  })()`);
  return tab;
}

test('tree arrows and peer carets follow theme travel and reduced motion', async t => {
  const tab = await hostedConversationFixture(t);
  for (const reduced of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'},
    ]});
    for (const travel of [0, 50, 160]) {
      const result = await tab.evaluate(`(async () => {
        document.body.innerHTML = '<div class="tilo-view" style="--tilo-move:${travel}ms;--tilo-settle:ease-out">' +
          '<div role="treeitem"><button data-t="fold:a"></button><button data-t="fold:b" dir="rtl"></button></div>' +
          '<div class="tilo-presence-caret" style="left:2px"></div></div>';
        const arrows = [...document.querySelectorAll('[data-t]')];
        const caret = document.querySelector('.tilo-presence-caret');
        const direction = b => {
          const m = new DOMMatrix(getComputedStyle(b,'::before').transform);
          return m.m11 < 0 ? 'left' : m.m12 < 0 ? 'right' : 'down';
        };
        const closed = arrows.map(direction);
        caret.getBoundingClientRect();
        for (const b of arrows) b.ariaExpanded = 'true';
        caret.style.left = '60px';
        const motion = [...arrows,caret].map(node => node.getAnimations({subtree:true})
          .find(a => ['transform','left'].includes(a.transitionProperty)));
        const times = motion.map(a => a?.effect.getTiming().duration ?? 0);
        for (const a of motion) a?.finish();
        return [closed,arrows.map(direction),times];
      })()`);
      const duration = reduced ? 0 : travel;
      assert.deepEqual(result, [['right','left'],['down','down'],[duration,duration,Math.min(duration,70)]]);
    }
  }
});

test('switches keep their focus and travel inside the track in both reading directions', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  for (const dir of ['ltr','rtl']) {
    for (const reduced of [false,true]) {
      await tab.send('Emulation.setEmulatedMedia', {features:[
        {name:'prefers-reduced-motion', value:reduced ? 'reduce' : 'no-preference'},
      ]});
      const result = await tab.evaluate(`(async () => {
        const {replacePageElement} = await import(window.hostedURL);
        document.body.dir = '${dir}';
        document.body.innerHTML = '<div class="tilo-view"><label class="w-toggle">' +
          '<input type="checkbox" role="switch"><span class="w-toggle-track"></span>Dock</label></div>';
        const app = document.querySelector('.w-toggle');
        const make = (checked, target) => {
          const label = document.createElement('label');
          label.setAttribute('role','switch');
          label.setAttribute('aria-checked',String(checked));
          label.tabIndex = 0;
          Object.assign(label.dataset,{p:'10',a:'toggle',t:target});
          label.innerHTML = '<input type="checkbox" role="switch" aria-hidden="true" tabindex="-1">Dock';
          return label;
        };
        const hosted = make(false,'dock');
        app.after(hosted);
        const track = app.querySelector('span');
        const at = element => {
          const thumb = getComputedStyle(element,'::after');
          const inset = parseFloat(thumb.insetInlineStart);
          const travel = new DOMMatrix(thumb.transform).m41;
          const x = inset + (document.body.dir === 'rtl' ? -travel : travel);
          return [x, parseFloat(getComputedStyle(element,'::before').width) - x - parseFloat(thumb.width)];
        };
        const before = [at(track),at(hosted)];
        app.click();
        hosted.focus();
        replacePageElement(hosted,make(true,'dock'));
        const moving = [track,hosted].map(e => e.getAnimations({subtree:true})
          .filter(a => a.transitionProperty === 'transform'));
        await Promise.all(moving.flat().map(a => a.finished));
        const kept = document.activeElement === hosted && hosted.ariaChecked === 'true';
        const after = [at(track),at(hosted)];
        const touch = app.offsetHeight >= 44 && hosted.offsetHeight >= 44;
        replacePageElement(hosted,make(false,'bar'));
        return {before,after,kept,touch,changed:!hosted.isConnected,motion:moving.map(list => list.length > 0)};
      })()`);
      const {before,after,...behavior} = result;
      assert.deepEqual(behavior, {kept:true,touch:true,changed:true,motion:[!reduced,!reduced]});
      for (const [start,end] of before) assert.ok(start >= 0 && start < end);
      assert.deepEqual(after, before.map(([start,end]) => [end,start]));
    }
  }
});

test('hosted range feedback tracks native keyboard steps before any workspace reply', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(async () => {
    document.body.innerHTML = '<div id="tilo-page"></div><script id="tilo-page-config" type="application/json">' +
      JSON.stringify({address:{workspace:'home',app:'settings'}}) + '</script>';
    // Start the real input listeners offline, with no workspace to answer.
    await import(window.hostedURL);
    const page = document.querySelector('#tilo-page');
    page.innerHTML = '<div class="tilo-view"><input type="range" class="tilo-slider" min="-40" max="60" ' +
      'step="5" value="-20" data-a="value" data-p="14" style="--tilo-slider-pct:20%"></div>';
    window.slider = page.querySelector('input');
    slider.focus();
  })()`);
  for (const [key, code, expected] of [['ArrowRight',39,25],['End',35,100],['Home',36,0]]) {
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key,windowsVirtualKeyCode:code});
    await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key,code:key,windowsVirtualKeyCode:code});
    assert.equal(await tab.evaluate("parseFloat(getComputedStyle(slider).getPropertyValue('--stop'))"), expected);
  }
  assert.ok(await tab.evaluate('slider.offsetHeight >= 44'));
  assert.equal(await tab.evaluate("slider.dir = 'rtl'; getComputedStyle(slider).getPropertyValue('--direction').trim()"), 'to left');
});

test('hosted composer sends once on Enter and leaves line breaks and composition alone', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.evaluate(`(async () => {
    const {fieldSubmissions} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    page.innerHTML = '<textarea data-submit="tilo.submit"></textarea>';
    window.editor = page.firstChild;
    window.sends = [];
    fieldSubmissions(page, (field, action, _, target) => sends.push([field.value, action, target]),
      () => window.composing);
    editor.focus();
  })()`);
  const enter = async (modifiers = 0, autoRepeat = false) => {
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', code:'Enter',
      windowsVirtualKeyCode:13, text:'\r', modifiers, autoRepeat});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', code:'Enter'});
  };
  await tab.send('Input.insertText', {text:'First'});
  await enter(8);
  await tab.send('Input.insertText', {text:'Second'});
  await enter();
  await enter(0, true);
  assert.equal(await tab.evaluate('editor.value'), 'First\nSecond');
  assert.deepEqual(await tab.evaluate('sends'), [['First\nSecond','activate','tilo.submit']]);
  assert.equal(await tab.evaluate(`(() => {
    const allowed = init => editor.dispatchEvent(new KeyboardEvent('keydown',
      {bubbles:true, cancelable:true, key:'Enter', ...init}));
    if (![ {isComposing:true}, {ctrlKey:true}, {metaKey:true}, {altKey:true} ].every(allowed)) return false;
    window.composing = true;
    if (!allowed()) return false;
    window.composing = false;
    editor.readOnly = true;
    if (!allowed()) return false;
    editor.readOnly = false;
    delete editor.dataset.submit;
    return allowed() && sends.length === 1;
  })()`), true);
});

for (const hosted of [false, true]) {
  test('a docked draft follows typing through a split and respects rereading' +
      (hosted ? ' on a hosted page' : ' in the shell'), async t => {
    const {tab, css} = hosted ? {tab:await hostedConversationFixture(t)} : await assistantReadingFixture(t);
    await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    await tab.evaluate(`(async () => {
      if (${hosted}) {
        const {fieldSubmissions} = await import(window.hostedURL);
        document.body.innerHTML = '<div class="tilo-view"><section data-w="Docked"><main></main><footer>' +
          '<textarea class="tilo-field" rows="1" data-w="RichInput" data-submit="send"></textarea></footer></section></div>';
        fieldSubmissions(document.body, () => {}, () => false);
      } else {
        document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
        const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
        await new Promise(onReady => window.app = mountTilolangApp({container:document.body,
          appDir:'apps/tl/assistant', appId:'so.tilo.assistant', onReady}));
        app.setReading('chat', '<div class="w-nav-main"><div class="w-docked"><div class="w-docked-content">Reply</div>' +
          '<div class="w-docked-foot"><div class="w-row"><textarea class="w-input w-rich-input" rows="1" data-submit data-autogrow></textarea>' +
          '<button class="w-btn icon-only">Send</button></div></div></div></div>');
      }
      window.field = document.querySelector('textarea');
      window.resizeField = async (width, height) => {
        field.style.cssText = 'flex:none!important;width:' + width + 'px!important;height:' + height + 'px!important';
        await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
        return field.scrollHeight - field.clientHeight - field.scrollTop;
      };
      await resizeField(360, 140);
      field.focus();
    })()`);
    const text = 'Review the desktop preview before sending a summary to Mia. '.repeat(14);
    await tab.send('Input.insertText', {text});
    await tab.evaluate('resizeField(360,140)');
    assert.ok(await tab.evaluate('resizeField(260,84)') <= 1);
    await tab.evaluate('field.scrollTop = 0; resizeField(260,84)');
    await tab.evaluate('resizeField(220,74)');
    assert.equal(await tab.evaluate('field.scrollTop'), 0);
    await tab.evaluate('field.setSelectionRange(3,12); resizeField(340,120)');
    assert.deepEqual(await tab.evaluate('[field === document.activeElement, field.value, field.selectionStart, field.selectionEnd]'),
      [true, text, 3, 12]);
  });
}

test('hosted long drafts keep Send and the conversation visible', async t => {
  const tab = await hostedConversationFixture(t);
  for (const [width, height] of [[320,568], [1280,800]]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width,height,deviceScaleFactor:1,mobile:false});
    const view = await tab.evaluate(`(() => {
      document.body.innerHTML = '<div class="tilo-view" style="--tilo-focus:blue;--tilo-fade:0s;--tilo-settle:ease">' +
        '<section data-w="Docked"><main></main><footer><div style="display:flex;padding:8px">' +
        '<textarea class="tilo-field" rows="1" data-w="RichInput" data-submit="tilo.submit"></textarea>' +
        '<button>Send</button></div></footer></section></div>';
      const field = document.querySelector('textarea');
      const initial = field.offsetHeight;
      field.focus();
      field.value = 'The next step in the plan. '.repeat(140);
      field.scrollTop = field.scrollHeight;
      const send = document.querySelector('button').getBoundingClientRect();
      return {grew:field.offsetHeight > initial, scroll:field.scrollTop > 0,
        focus:getComputedStyle(field.parentElement).boxShadow !== 'none',
        visible:send.right <= innerWidth && send.bottom <= innerHeight,
        reading:document.querySelector('main').offsetHeight > innerHeight / 2};
    })()`);
    assert.deepEqual(view, {grew:true,scroll:true,focus:true,visible:true,reading:true});
  }
});

test('hosted lines settle across replacements and yield to a same-frame scroll', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {
      features:[{name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'}],
    });
    const result = await tab.evaluate(`(async () => {
      const page = document.createElement('div');
      document.body.append(page);
      const {followConversations} = await import(window.hostedURL);
      const update = followConversations(page);
      const tick = () => new Promise(requestAnimationFrame);
      page.innerHTML = '<div class="tilo-view" style="height:360px"><section data-w="Docked">' +
        '<main></main><footer style="height:48px"></footer></section></div>';
      const pane = page.querySelector('main');
      const write = lines => {
        pane.innerHTML = '<div data-follow-end="true" style="line-height:24px">' +
          'Line<br>'.repeat(lines) + 'Writing</div>';
        update('one');
      };
      write(30);
      await tick(); await tick();
      const offsets = [pane.scrollTop];
      write(31);
      for (let i = 0; i < 40; i++) {
        await tick();
        offsets.push(pane.scrollTop);
        if (pane.scrollTop > offsets[0]) break;
      }
      const intermediate = pane.scrollTop > offsets[0] && pane.scrollTop < offsets[0] + 24;
      write(33);
      for (let i = 0; i < 40; i++) {
        await tick();
        offsets.push(pane.scrollTop);
        if (pane.scrollTop === pane.scrollHeight - pane.clientHeight) break;
      }
      const landed = pane.scrollTop === offsets[0] + 72 && offsets.every((v,i) => !i || v >= offsets[i-1]);
      // Grow between scroll dispatch and ResizeObserver. A queued pin
      // must not take the viewport back from the reader.
      await tick();
      pane.firstChild.append(' More', document.createElement('br'), 'Next line');
      pane.scrollTop = 107;
      update('one');
      await tick(); await tick();
      write(36);
      await tick(); await tick();
      const held = pane.scrollTop === 107;
      page.replaceChildren();
      update('one');
      page.remove();
      return {landed, intermediate, held};
    })()`);
    assert.deepEqual(result, {landed:true, intermediate:!reduced, held:true});
  }
});

test('hosted replies follow growth and remember a reader across pane replacements and Back', async t => {
  const tab = await hostedConversationFixture(t);
  const result = await tab.evaluate(`(async () => {
    const {followConversations} = await import(window.hostedURL);
    const page = document.body;
    const update = followConversations(page);
    const paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
    const open = async address => {
      page.innerHTML = '<div class="tilo-view" style="height:300px"><section data-w="Docked">' +
        '<main><div data-follow-end="true" style="height:800px"></div></main>' +
        '<footer style="height:40px"></footer></section></div>';
      update(address);
      await paint();
      return page.querySelector('main');
    };
    const first = '/w/home/assistant/one';
    let pane = await open(first);
    const atEnd = () => pane.scrollHeight === pane.scrollTop + pane.clientHeight;
    const opened = atEnd();
    pane.firstChild.style.height = '960px';
    update(first);
    await paint();
    const streamed = atEnd();
    pane.scrollTop = 115;
    await paint();
    pane.firstChild.style.height = '1120px';
    update(first);
    await paint();
    const paused = pane.scrollTop;
    pane = await open(first);
    const replaced = pane.scrollTop;
    pane = await open('/w/home/assistant/two');
    const other = atEnd();
    pane = await open(first);
    const back = pane.scrollTop;
    pane = await open('/w/home/assistant/two');
    page.style.display = 'none';
    pane = await open(first);
    page.style.display = '';
    await paint();
    const revealed = pane.scrollTop;
    pane.scrollTop = pane.scrollHeight;
    await paint();
    page.querySelector('footer').style.height = '96px';
    await paint();
    return {opened, streamed, paused, replaced, other, back, revealed, resumed:atEnd()};
  })()`);
  assert.deepEqual(result, {opened:true, streamed:true, paused:115, replaced:115, other:true, back:115, revealed:115, resumed:true});
});

test('conversation history keeps the reading position and offers unread and latest jumps', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() { window.requests = []; }
    let unreadAt = 70;
    function page(start) {
      const spacer = (edge, count) => count ? '<div data-vlist-spacer="' + edge +
        '" class="w-vlist-spacer" style="height:' + (count * 88) + 'px"></div>' : '';
      const rows = Array.from({length:40}, (_, i) => i + start).map(n =>
        (n === unreadAt ? '<div data-unread>New messages</div>' : '') +
        '<div class="w-list-item w-msg" data-k="m' + n + '" style="flex:none;height:' +
        (n % 2 ? 60 : 90) + 'px">Message ' + n +
        (n === 99 ? '<div class="w-row" style="align-self:flex-end;margin-top:auto">' +
          '<button class="w-btn small plain">Undo</button></div>' : '') +
        '</div>').join('');
      const body = '<div class="w-docked" style="width:320px;height:360px;flex:none">' +
        '<div class="w-docked-content"><div class="w-col" style="flex:1 1 0%;gap:0">' +
        '<div class="w-vlist" data-page-column data-has-unread data-follow-end="true" data-k="conversation" ' +
        'data-row-count="40" data-row-total="100" data-row-start="' + start + '">' +
        spacer("top",start) + rows + spacer("bottom",60-start) + '</div>' +
        '<div class="w-history-jump"><button class="w-btn" data-jump="unread"><svg class="tilo-glyph"></svg>Zu ungelesenen Nachrichten</button>' +
        '<button class="w-btn" data-jump="latest"><svg class="tilo-glyph"></svg>Zur neuesten Nachricht</button></div></div></div>' +
        '<div class="w-docked-foot"><textarea rows="1"></textarea></div></div>';
      return JSON.stringify({ok:true, handle:1, body});
    }
    export function web_open_app() { return page(60); }
    export function web_act(handle, raw) {
      const {kind, key, start, target} = JSON.parse(raw);
      if (kind !== 'history' || key !== 'conversation') throw Error(raw);
      requests.push(target ?? start);
      if (target === 'unread') return page(0);
      if (start === 100) unreadAt = 12;
      return page(Math.min(start,60));
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({container:document.body, appDir:'apps/tl/chat', appId:'so.tilo.chat',
        client:{onChanges(){return () => {}; }}, onReady});
    });
    const pane = app.surface.querySelector('.w-docked-content');
    const box = el => el.getBoundingClientRect();
    const row = n => pane.querySelector('[data-k="m' + n + '"]');
    const offset = el => box(el).top - box(pane).top;
    const visible = el => offset(el) >= 0 && offset(el) < pane.clientHeight;
    const edges = [];
    const readEdges = () => edges.push(['::before','::after'].map(edge => getComputedStyle(pane, edge).opacity));
    const jump = () => app.surface.querySelector('.w-history-jump').dataset.show;
    const wait = async () => {
      for (let i = 0; i < 5; i++) await new Promise(requestAnimationFrame);
    };
    try {
      await wait();
      const unread = app.surface.querySelector('[data-jump=unread]');
      readEdges();
      const first = jump() === 'unread' && box(unread).bottom <= box(app.surface.querySelector('textarea')).top;
      const undo = row(99).querySelector('button');
      const action = box(undo);
      const clear = action.height >= 44 && box(unread).height >= 44 && action.bottom <= box(unread).top &&
        document.elementFromPoint(action.x + action.width/2, action.y + action.height/2) === undo;
      // Scroll until Undo would sit directly under a floating button.
      pane.scrollTop -= 24;
      await wait();
      readEdges();
      const moved = box(undo);
      const separate = box(unread).top >= box(pane).bottom &&
        document.elementFromPoint(moved.right - 12, moved.top + 6) === undo;
      const latest = app.surface.querySelector('[data-jump=latest]');
      const rail = latest.parentElement;
      const fits = dir => {
        rail.dir = dir;
        return [unread, latest].every(button => {
          const r = box(button);
          return r.left >= box(pane).left && r.right <= box(pane).right &&
            button.scrollWidth <= button.clientWidth && button.scrollHeight <= button.clientHeight &&
            button.contains(document.elementFromPoint(r.x + r.width/2, r.y + r.height/2));
        });
      };
      const paired = fits('rtl') && fits('ltr') && jump() === 'unread latest' && box(latest).height >= 44 &&
        box(unread).right <= box(latest).left && box(latest).right <= box(pane).right &&
        box(latest).top >= box(pane).bottom;
      latest.focus({preventScroll:true});
      latest.click();
      await wait();
      const pinned = jump() === 'unread' && visible(row(99)) && document.activeElement === unread;
      pane.scrollTop -= 24;
      await wait();
      unread.focus({preventScroll:true});
      unread.click();
      await wait();
      const focus = document.activeElement.dataset.jump;
      const reached = visible(row(70)) && jump() === 'latest';
      const divider = pane.querySelector('[data-unread]');
      pane.scrollTop += offset(divider) + box(divider).height / 2;
      await wait();
      if (jump() !== 'unread latest') throw Error('Lost the jump with half the divider clipped');
      unread.click();
      await wait();
      if (Math.abs(offset(divider) - 12) > 1 || jump() !== 'latest') throw Error('Unread divider stayed clipped');
      const anchor = row(60);
      pane.scrollTop += offset(anchor);
      await wait();
      const held = row(60) === anchor && Math.abs(offset(anchor)) <= 1 && !!row(59);
      pane.scrollTop = 0;
      await wait();
      readEdges();
      const earliest = pane.scrollTop === 0 && visible(row(0)) && !row(99);
      const target = box(latest);
      const clickable = document.elementFromPoint(target.x + target.width/2, target.y + target.height/2) === latest;
      latest.click();
      await wait();
      const returned = visible(row(99)) && !row(0) && jump() === 'unread' && requests.length === 3;
      unread.click();
      await wait();
      const direct = requests.length === 4 && requests.at(-1) === 'unread' && visible(row(12)) &&
        Math.abs(offset(pane.querySelector('[data-unread]')) - 12) <= 1 && jump() === 'latest';
      latest.click();
      await wait();
      return {edges, first, clear, separate, paired, pinned, focus, reached, held, earliest, clickable, returned, direct, back:visible(row(99)),
        pages:requests.length, still:latest.getAnimations().length === 0};
    } finally { app.dispose(); }
  })()`);
  const {edges, ...navigation} = result;
  assert.deepEqual(edges, [['1','0'], ['1','1'], ['0','1']]);
  assert.deepEqual(navigation, {first:true, clear:true, separate:true, paired:true, pinned:true, focus:"latest", reached:true, held:true, earliest:true, clickable:true, returned:true, direct:true, back:true, pages:5, still:true});
});

test('a selection keeps its controls in reach through scrolling, paging and changing folders', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:'<div></div>'}); }
    export function web_set_reading(handle, key, body) { return JSON.stringify({ok:true, body}); }
    export function web_act(handle, cmd) { window.lastAction = JSON.parse(cmd).key; return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:568,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const writes = [], errors = [];
    let app, finish;
    Object.defineProperty(navigator, 'clipboard', {value:{writeText(value) {
      writes.push(value);
      return new Promise((resolve,reject) => { finish = ok => ok ? resolve() : reject(Error('Denied')); });
    }}});
    await new Promise(onReady => { app = mountTilolangApp({container:document.body,appDir:'apps/tl/files',
      appId:'so.tilo.file-explorer',onToast:message=>errors.push(message),onReady}); });
    const tick = () => new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
    const show = (path, count) => app.setReading('files',
      '<div class="w-nav-content" style="height:540px;flex:none"><div class="w-col" style="flex:1">' +
      '<div class="w-vlist" data-select-many>' + '<div style="height:44px">A file</div>'.repeat(count) + '</div>' +
      '<div class="w-col"><hr class="w-rule"><div class="w-row" style="gap:10px;padding:10px">' +
      '<div class="w-col" style="width:100%;max-width:10rem;margin-inline:auto">1 selected</div>' +
      '<div class="w-toolbar" data-fill="1"><span class="w-toolbar-spacer"></span>' +
      ['Copy','Cut','Compress','Rename','Trash'].map(name =>
        '<button class="w-btn small icon-only" data-ev="press" data-a="fire" data-k="' + name + '">' + name[0] + '</button>').join('') +
      '</div><button class="w-btn icon-only">X</button></div></div></div></div>' +
      '<button class="w-prop-copy" data-copy-text="' + path + '" data-copy-done="Copied" data-copy-failure="Denied"><span></span></button>');
    show('Home', 2);
    await tick();
    const tools = app.surface.querySelector('.w-toolbar');
    const top = () => tools.getBoundingClientRect().top;
    const y = top();
    show('Home', 100);
    await tick();
    const list = app.surface.querySelector('.w-vlist');
    list.scrollTop = list.scrollHeight;
    const next = app.surface.querySelector('[data-step="1"]');
    if (next.offsetWidth < 44) throw Error('No touch paging');
    for (let i = 0; i < 4 && !next.disabled; i++) { next.click(); await tick(); }
    const trash = tools.querySelector('[data-k="Trash"]').getBoundingClientRect();
    document.elementFromPoint(trash.x+trash.width/2, trash.y+trash.height/2).click();
    const fixed = list.scrollTop > 0 && y === top() && trash.width >= 44 && trash.height >= 44;
    const copy = app.surface.querySelector('.w-prop-copy');
    copy.click();
    show('Work', 2);
    finish(true);
    await tick();
    const stale = copy.hasAttribute('data-copied');
    copy.click();
    finish(false);
    await tick();
    copy.click();
    finish(true);
    await tick();
    const confirmed = copy.textContent;
    app.dispose();
    return {fixed, action:window.lastAction, writes, errors, stale, confirmed};
  })()`);
  assert.deepEqual(result, {fixed:true, action:'Trash', writes:['Home','Work','Work'], errors:['Denied'],
    stale:false, confirmed:'Copied'});
});

async function assistantReadingFixture(t) {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:'<div></div>'}); }
    export function web_set_reading(handle, key, body) { return JSON.stringify({ok:true, body}); }
    export function web_close_app() {}
  `);
  return {css, tab};
}

test('a docked sidebar keeps history and management reachable in a short pane', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    try {
      const row = '<button class="w-nav-item">Chat</button>';
      const heading = '<div class="w-nav-sec-title"><details class="w-nav-disclosure" open>' +
        '<summary>Chats</summary></details></div>';
      app.setReading('places','<aside class="w-nav-sidebar" style="height:720px;flex:none">' +
        '<div class="w-nav-pane-body"><div class="w-docked"><div class="w-docked-content">' +
        '<nav class="w-nav-list"><button class="w-nav-item">New chat</button>' +
        '<div class="w-nav-section">'+heading+'<div class="w-nav-item-wrap">'+row+
        '<button class="w-nav-item-more">More</button></div>'+row.repeat(30)+'</div></nav></div>' +
        '<div class="w-docked-foot"><nav class="w-nav-list">'+row.repeat(4)+'</nav></div></div></div></aside>');
      const side = app.surface.querySelector('aside');
      const list = side.querySelector('.w-docked-content');
      const foot = side.querySelector('.w-docked-foot');
      const summary = side.querySelector('summary');
      const more = side.querySelector('.w-nav-item-more');
      const touch = [summary,more].every(el=>el.offsetHeight>=44 && el.offsetWidth>=44);
      const top = foot.getBoundingClientRect().top;
      list.scrollTop = 500;
      const pinned = list.scrollTop > 0 && foot.getBoundingClientRect().top === top;
      side.style.height='260px';
      const dock = side.querySelector('.w-docked');
      const whole = list.scrollHeight === list.clientHeight && dock.scrollHeight > dock.clientHeight;
      dock.scrollTop = dock.scrollHeight;
      const end = foot.getBoundingClientRect().bottom <= side.getBoundingClientRect().bottom+1;
      dock.scrollTop = 0;
      summary.click();
      const folded = !more.offsetHeight && list.querySelector('button').offsetHeight > 0;
      return {touch,pinned,whole,end,folded};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,{touch:true,pinned:true,whole:true,end:true,folded:true});
});

test('navigation branches keep independent folds through live updates and section toggles', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const group = (name, level, content) => '<div class="w-nav-tree-group" style="--tree-depth:'+level+'">' +
      '<div class="w-nav-tree-row"><button class="w-nav-tree-toggle" data-tree-toggle="1" aria-expanded="true"></button>' +
      '<button class="w-nav-item" data-nav-key="'+name+'"><span class="w-nav-item-label">'+name+'</span></button></div>' +
      '<div class="w-nav-tree-children">'+content+'</div></div>';
    const show = name => app.setReading('jobs','<div class="w-nav-section" style="width:260px">' +
      '<div class="w-nav-sec-title"><details class="w-nav-disclosure" open><summary>Chats</summary></details></div>' +
      group('Chat',0,group('Proofs',1,'<button class="w-nav-item tree-child" style="--tree-depth:2">'+name+'</button>')) +
      '<div class="w-nav-item-wrap"><button class="w-nav-item">Archive</button></div></div>');
    try {
      show('Working');
      const [outer, inner] = app.surface.querySelectorAll('[data-tree-toggle]');
      const leaf = () => app.surface.querySelector('.tree-child');
      const visible = el => el.offsetHeight > 0;
      const hit = inner.offsetWidth >= 44 && inner.getAttribute('aria-label') === 'Proofs';
      const indented = leaf().getBoundingClientRect().left > inner.getBoundingClientRect().left;
      inner.click();
      outer.click();
      show('Done');
      const closed = !visible(inner) && !visible(leaf());
      outer.click();
      const nested = visible(inner) && !visible(leaf());
      inner.click();
      const updated = visible(leaf()) && leaf().textContent === 'Done' && !leaf().getAnimations().length;
      app.surface.querySelector('summary').click();
      const section = !visible(outer) && !visible(app.surface.querySelector('.w-nav-item-wrap'));
      return {hit,indented,closed,nested,updated,section};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result, {hit:true,indented:true,closed:true,nested:true,updated:true,section:true});
});

test('a reply opens for typing and a live patch leaves focus in the subject', async t => {
  const {tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/mail',
      appId:'so.tilo.mail',client:{onChanges(){return ()=>{};}},onReady}));
    const show = (id, subject)=>app.setReading('draft',
      '<input data-k="subject" value="'+subject+'">' +
      '<textarea class="w-block-editor" data-k="body" data-record="'+id+'" autofocus>\\n\\n\\nOn Friday, Sam wrote:</textarea>');
    try {
      show('one','Re: Friday');
      const body = ()=>app.surface.querySelector('textarea');
      const ready = document.activeElement === body() && body().selectionStart === 0 && body().value.startsWith('\\n\\nOn');
      const subject = app.surface.querySelector('input');
      subject.focus();
      subject.setSelectionRange(4,10);
      show('one','Re: Friday afternoon');
      const kept = document.activeElement === subject && subject.selectionStart === 4 && subject.selectionEnd === 10;
      show('two','Re: Sunday');
      return [ready, kept, document.activeElement === body()];
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,[true,true,true]);
});

test('a long reply keeps Copy with its sample and scrolls only genuinely wide tables', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:568,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const table = value => '<div class="w-table-wrap"><table class="w-table"><thead><tr><th>Run</th>' +
      '<th>Before</th><th>After</th><th>Diff</th></tr></thead><tbody><tr><td>'+value+'</td>' +
      '<td>380 ms</td><td>205 ms</td><td data-align="right">−46%</td></tr></tbody></table></div>';
    app.setReading('thread','<div class="w-docked-content" style="width:286px;height:320px;flex:none">' +
      '<article class="w-reading" style="flex:none">' + table('Cold') + table('abc'.repeat(60)) +
      '<div class="w-code-block"><div class="w-code-head"><span class="w-code-lang">JS</span>' +
      '<button class="w-btn w-code-wrap" aria-pressed="false">Wrap</button>' +
      '<button class="w-btn w-code-copy">Copy</button></div><pre class="w-reading-code"><code>' +
      ('const name = "abcdefghijklmnopqrstuvwxyz0123456789";\\n').repeat(50) +
      '</code></pre></div><p style="height:360px">After the example</p></article></div>');
    const pane = app.surface.querySelector('.w-docked-content');
    const [small,large] = pane.querySelectorAll('.w-table-wrap');
    const head = pane.querySelector('.w-code-head'), code = pane.querySelector('pre');
    const top = el=>el.getBoundingClientRect().top;
    pane.scrollTop = top(code)-top(pane)+160;
    code.scrollLeft = large.scrollLeft = 45;
    const button = head.querySelector('.w-code-copy').getBoundingClientRect();
    const pinned = Math.abs(top(head)-top(pane))<1 &&
      document.elementFromPoint(button.x+10,button.y+10)===head.querySelector('.w-code-copy');
    const wrap = head.querySelector('.w-code-wrap');
    const point = document.caretPositionFromPoint(button.left,head.getBoundingClientRect().bottom + 10);
    const line = document.createRange();
    const start = point.offsetNode.textContent.lastIndexOf('\\n',point.offset-1)+1;
    line.setStart(point.offsetNode,start);
    line.collapse(true);
    const y = top(line), scrolled = code.scrollLeft > 0;
    wrap.click();
    const held = Math.abs(top(line)-y)<1 && code.scrollWidth === code.clientWidth;
    wrap.click();
    const back = Math.abs(top(line)-y)<1 && code.scrollWidth > code.clientWidth;
    pane.scrollTop = pane.scrollHeight;
    return [small.scrollWidth<=small.clientWidth, large.scrollLeft>0, pane.scrollWidth<=pane.clientWidth,
      getComputedStyle(small.querySelector('td:last-child')).textAlign, scrolled, pinned, held, back,
      head.getBoundingClientRect().bottom<=top(pane)];
  })()`);
  assert.deepEqual(result,[true,true,true,'right',true,true,true,true,true]);
});

test('a streaming reply copies its visible code once and only confirms successful writes', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:568,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.append(style);
    const writes = [], errors = [];
    let finish, app;
    const clipboard = {writeText(text) {
      writes.push(text);
      return new Promise((resolve, reject) => { finish = ok => ok ? resolve() : reject(new DOMException('Denied')); });
    }};
    const settle = async ok => { finish(ok); await Promise.resolve(); };
    Object.defineProperty(navigator, 'clipboard', {configurable:true, value:clipboard});
    await new Promise(onReady => {
      app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant', appId:'so.tilo.assistant',
        client:{onChanges(){return ()=>{};}}, onToast:text=>errors.push(text), onReady});
    });
    const show = (source, after = '') => app.setReading('thread', '<article class="w-reading">' +
      '<div class="w-code-block"><div class="w-code-head"><span class="w-code-lang">' +
      'A-very-long-language-name-for-this-example</span>' +
      '<button class="w-btn plain icon-only w-code-wrap" aria-pressed="false">↩</button>' +
      '<button class="w-btn plain small w-code-copy" ' +
      'data-copy-code="1" data-copy-done="Kopiert" data-copy-failure="Fehler" aria-label="Code kopieren">' +
      '<svg class="tilo-glyph"></svg><svg class="tilo-glyph"></svg><span role="status">Kopieren</span></button></div>' +
      '<pre class="w-reading-code"><code>' + source + '</code></pre></div>' + after + '</article>');
    const source = 'if (a &lt; b) {\\n    print(&quot;&amp;&quot;);\\n}';
    const long = 'const response = ' + 'value'.repeat(28);
    show(long);
    const button = app.surface.querySelector('.w-code-copy');
    const wrap = app.surface.querySelector('.w-code-wrap');
    const pre = app.surface.querySelector('pre');
    const wide = pre.scrollWidth > pre.clientWidth;
    wrap.focus();
    wrap.click();
    show(long + ';');
    const wrapped = wide && pre.scrollWidth === pre.clientWidth && wrap === document.activeElement &&
      wrap.getAttribute('aria-pressed') === 'true' && wrap.offsetWidth >= 44 && wrap.offsetHeight >= 44;
    button.click();
    await settle(true);
    wrap.click();
    const restored = pre.scrollWidth > pre.clientWidth && wrap.getAttribute('aria-pressed') === 'false';
    show(source);
    const box = button.getBoundingClientRect();
    const fits = box.height >= 44 && box.right <= innerWidth && box.left >= 0;
    button.focus();
    button.querySelector('svg').dispatchEvent(new MouseEvent('click', {bubbles:true}));
    const pending = button.textContent === 'Kopieren';
    await settle(true);
    show(source, '<p>More words</p>');
    const kept = button.textContent === 'Kopiert' && document.activeElement === button &&
      button.getBoundingClientRect().width === box.width && button.querySelector('svg + svg').getBoundingClientRect().width > 0;
    button.click();
    show('return 42;');
    await settle(true);
    const fresh = button.textContent === 'Kopieren' && !button.hasAttribute('data-copied');
    button.click();
    await settle(false);
    Object.defineProperty(navigator, 'clipboard', {value:undefined});
    button.click();
    const refused = !button.hasAttribute('data-copied') && button.textContent === 'Kopieren';
    Object.defineProperty(navigator, 'clipboard', {value:clipboard});
    button.click();
    app.dispose();
    await settle(false);
    return {wrapped, restored, fits, pending, kept, fresh, refused, writes, errors};
  })()`);
  const code = 'if (a < b) {\n    print("&");\n}';
  assert.deepEqual(result, {wrapped:true, restored:true, fits:true, pending:true, kept:true, fresh:true, refused:true,
    writes:['const response = ' + 'value'.repeat(28) + ';',code,code,'return 42;','return 42;'], errors:['Fehler','Fehler']});
});

test('the Assistant question index reveals distinct drafts without moving its marks or covering the closed transcript', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1080,height:800,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'no-preference'}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const prefix = 'Draft an update for the team that explains the changes to ';
    const show = questions => app.setReading('thread',
      '<main class="w-nav-main"><div class="w-docked" style="width:960px;height:680px;flex:none">' +
      '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
      questions.map(q=>'<div class="w-msg" data-mine="1"><article class="w-reading">'+q+'</article></div>').join('') +
      '</div><div class="w-history-jump"><button data-jump="latest">Latest</button></div></div>' +
      '<div class="w-docked-foot"><textarea class="w-rich-input">Draft</textarea></div></div></main>');
    try {
      show([prefix+'installation',prefix+'shortcuts',prefix+'installation']);
      const rail = app.surface.querySelector('.w-prompts');
      const [first,second,third] = rail.children;
      const cases = [];
      for (const dir of ['ltr','rtl']) {
        rail.parentElement.dir = dir;
        for (const a of rail.getAnimations()) a.finish();
        const box = first.getBoundingClientRect();
        const y = box.y + box.height / 2;
        const mark = dir==='ltr' ? box.right-12 : box.left+12;
        const text = box.left+box.width/2;
        const hit = x=>document.elementFromPoint(x,y);
        const idle = hit(mark) === first && !rail.contains(hit(text));
        first.focus();
        const reveal = rail.getAnimations().find(a=>a.transitionProperty==='clip-path');
        reveal.pause();
        reveal.currentTime = reveal.effect.getTiming().duration/2;
        const steady = hit(mark) === first;
        reveal.finish();
        const label = button=>getComputedStyle(button,'::before').content;
        cases.push(idle && steady && hit(text) === first && first.ariaLabel === prefix+'installation' &&
          label(first).includes('installation') && label(first) === label(third) &&
          label(second).includes('shortcuts') && label(first).length < prefix.length);
        first.blur();
        for (const a of rail.getAnimations()) a.finish();
      }
      const long = prefix.repeat(4);
      show([long+'installation',long+'shortcuts','Last']);
      cases.push(first.ariaLabel.endsWith('installation') && second.ariaLabel.endsWith('shortcuts') &&
        first.dataset.preview.endsWith('installation') && first.ariaLabel.length <= 160);
      show([long+'printing',long+'shortcuts','Last']);
      cases.push(first.ariaLabel.endsWith('printing') && first.dataset.preview.endsWith('printing'));
      show(['A different question', 'Another', 'Last']);
      return [...cases, !first.hasAttribute('data-preview') && first.ariaLabel === 'A different question'];
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,[true,true,true,true,true]);
});

test('Assistant jumps between questions without following a streaming reply or losing the draft', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1080,height:800,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const frame = () => new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done)));
    const show = (suffix='', count=8) => app.setReading('thread',
      '<main class="w-nav-main"><div class="w-docked" style="width:960px;height:680px;flex:none">' +
      '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
      Array.from({length:count},(_,i)=>'<div class="w-msg" data-mine="1"><article class="w-reading"><p>Plan '+i+'</p></article></div>' +
        '<div class="w-msg" data-agent="1" style="min-height:420px">Reply '+i+(i===count-1?suffix:'')+'</div>').join('') +
      '</div><div class="w-history-jump"><button class="w-btn" data-jump="latest">Latest</button></div></div>' +
      '<div class="w-docked-foot"><textarea class="w-rich-input" data-k="draft">My draft</textarea></div></div></main>');
    try {
      show();
      await frame();
      const find = selector => app.surface.querySelector(selector);
      const pane = find('.w-docked-content'), rail = find('.w-prompts'), draft = find('textarea');
      const current = () => rail.querySelector('[aria-current]')?.getAttribute('aria-label');
      draft.focus();
      draft.setSelectionRange(1,4);
      const last = current(), narrow = rail.offsetWidth;
      rail.lastElementChild.focus();
      const key = key=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
      key('Home');
      key('ArrowDown');
      const open = rail.offsetWidth > narrow && document.activeElement === rail.children[1];
      document.activeElement.click();
      await frame();
      const offset = () => app.surface.querySelectorAll('[data-mine]')[1].getBoundingClientRect().top - pane.getBoundingClientRect().top;
      const jumped = [current(),Math.round(offset()),document.activeElement === pane];
      show(' more');
      await frame();
      const steady = Math.round(offset()) === 12 && draft.selectionStart === 1 && draft.selectionEnd === 4;
      find('[data-jump=latest]').click();
      await frame();
      const latest = current();
      const tap = () => rail.children[2].dispatchEvent(new PointerEvent('click', {pointerType:'touch',bubbles:true}));
      tap();
      const preview = rail.offsetWidth > narrow && current() === latest;
      tap();
      await frame();
      const touch = preview && rail.offsetWidth === narrow && current() === 'Plan 2';
      find('.w-docked').style.width = '500px';
      const collapsed = !rail.offsetWidth;
      show('',32);
      find('.w-docked').style.width = '500px';
      find('[data-jump=latest]').click();
      await frame();
      find('.w-docked').style.width = '960px';
      await frame();
      const marker = rail.querySelector('[aria-current]').getBoundingClientRect();
      const bounds = rail.getBoundingClientRect();
      const visible = current() === 'Plan 31' && marker.top >= bounds.top && marker.bottom <= bounds.bottom;
      show('',2);
      await frame();
      return {last,narrow,open,jumped,steady,latest,touch,collapsed,visible,short:!rail.offsetWidth};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result, {last:'Plan 7',narrow:32,open:true,jumped:['Plan 1',12,true],steady:true,
    latest:'Plan 7',touch:true,collapsed:true,visible:true,short:true});
});

test('compact Assistant lets a reader revisit a question beside a document while the answer streams', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:960,height:640,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    window.show = (suffix='') => app.setReading('thread',
      '<main class="w-nav-main"><div class="w-docked" style="width:320px;height:500px;flex:none">' +
      '<div class="w-docked-content"><div class="w-vlist" data-questions="Fragen" data-follow-end="true">' +
      Array.from({length:12},(_,i)=>'<div class="w-msg" data-mine="1"><article class="w-reading">Plan '+i+'</article></div>' +
        '<div class="w-msg" data-agent="1" style="min-height:400px">Reply '+i+(i===11?suffix:'')+'</div>').join('') +
      '</div><div class="w-history-jump"><button class="w-btn" data-jump="latest">Zum Neuesten</button></div></div>' +
      '<div class="w-docked-foot"><textarea class="w-rich-input" data-k="draft">My draft</textarea></div></div></main>');
    show();
    window.findTool = selector => app.surface.querySelector(selector);
    window.pane = findTool('.w-docked-content');
    window.rail = findTool('.w-prompts');
    window.toggle = findTool('.w-prompt-toggle');
    window.draft = findTool('textarea');
    draft.focus();
    draft.setSelectionRange(2,5);
  })()`);
  await tab.waitFor('pane.scrollTop > 1000');
  await tab.evaluate('pane.scrollTop = 1');
  await tab.waitFor('toggle.offsetWidth > 0');
  const tap = async target => {
    const point = await tab.evaluate(`(() => {
      const b = ${target}, r = b.getBoundingClientRect();
      if (r.height < 44 || r.width < 44) throw Error('Small target');
      return {x:r.x+r.width/2, y:r.y+r.height/2};
    })()`);
    await tab.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[point]});
    await tab.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
  };
  const transcript = () => tab.evaluate('[pane.clientWidth, pane.scrollTop, getComputedStyle(pane).scrollbarColor]');
  const closed = await transcript();
  await tap('toggle');
  await tab.waitFor('rail.offsetWidth > 0');
  const opened = await transcript();
  assert.deepEqual(opened.slice(0,2), closed.slice(0,2));
  assert.notEqual(opened[2], closed[2]);
  assert.deepEqual(await tab.evaluate(`[toggle.textContent, rail.ariaLabel, rail.scrollWidth <= rail.clientWidth,
    rail.getBoundingClientRect().bottom <= toggle.getBoundingClientRect().top]`), ['Fragen','Fragen',true,true]);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  assert.ok(await tab.evaluate("!rail.offsetWidth && document.activeElement === toggle"));
  assert.deepEqual(await transcript(), closed);
  await tap('toggle');
  await tab.waitFor('rail.offsetWidth > 0');
  await tab.evaluate("show(' more')");
  assert.ok(await tab.evaluate("rail.isConnected && rail.offsetWidth && toggle.getAttribute('aria-expanded') === 'true'"));
  await tap('rail.children[2]');
  await tab.waitFor("!rail.offsetWidth && pane.scrollTop > 700");
  assert.deepEqual(await tab.evaluate(`[rail.querySelector('[aria-current]').ariaLabel,
    draft.value, draft.selectionStart, draft.selectionEnd]`), ['Plan 2','My draft',2,5]);
  await tap('toggle');
  await tab.waitFor('rail.offsetWidth > 0');
  await tab.evaluate("findTool('.w-docked').style.height='145px'");
  await tab.waitFor("!toggle.offsetWidth && !rail.offsetWidth");
  await tab.evaluate("findTool('.w-docked').style.height='500px'");
  await tab.waitFor("toggle.offsetWidth > 0 && !rail.offsetWidth");
  await tab.evaluate("findTool('[data-jump=latest]').click()");
  await tab.waitFor("!toggle.offsetWidth && pane.scrollTop > 4000");
  await tab.evaluate('app.dispose()');
});

test('Assistant jumps directly across long threads and marks only the chosen question', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1080,height:800,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'no-preference'}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    try {
      app.setReading('thread','<main class="w-nav-main"><div class="w-docked" style="width:960px;height:680px;flex:none">' +
        '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
        Array.from({length:20},(_,i)=>(i===4?'<div class="w-day-sep" data-unread>Unread</div>':'') +
          '<div class="w-msg" data-mine="1"><article class="w-reading">Question '+i+'</article></div>' +
          '<div class="w-msg" data-agent="1" style="min-height:400px">Reply</div>').join('') +
        '</div><div class="w-history-jump"><button data-jump="unread">Unread</button><button data-jump="latest">Latest</button></div></div>' +
        '<div class="w-docked-foot"><textarea class="w-rich-input">Draft</textarea></div></div></main>');
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      const pane = app.surface.querySelector('.w-docked-content');
      const prompts = app.surface.querySelectorAll('.w-prompts button');
      const at = i => Math.round(pane.querySelectorAll('[data-mine]')[i].getBoundingClientRect().top -
        pane.getBoundingClientRect().top);
      const marked = () => [...pane.querySelectorAll('.w-reading')].filter(e=>e.getAnimations().length).map(e=>e.textContent);
      const before = pane.scrollTop;
      prompts[1].click();
      const first = [at(1), marked()];
      prompts[16].click();
      const second = [at(16), marked()];
      const find = selector => app.surface.querySelector(selector);
      find('[data-jump=unread]').click();
      const unread = Math.round(find('[data-unread]').getBoundingClientRect().top - pane.getBoundingClientRect().top);
      const draft = find('textarea');
      draft.focus({preventScroll:true});
      draft.setSelectionRange(1,4);
      find('[data-jump=latest]').click();
      const gap = () => pane.scrollHeight - pane.clientHeight - pane.scrollTop;
      const direct = gap() <= 1 && !marked().length;
      pane.querySelector('.w-vlist').lastElementChild.style.minHeight = '550px';
      // Latest lands immediately. Growth after that follows the same
      // motion as any other stream, keeping the selection throughout.
      const selected = () => document.activeElement === draft &&
        draft.selectionStart === 1 && draft.selectionEnd === 4;
      let following = selected();
      for (let i = 0; i < 40 && gap() > 1; i++) {
        const previous = gap();
        await new Promise(requestAnimationFrame);
        following &&= selected() && gap() <= previous;
      }
      following &&= gap() <= 1 && selected();
      return [before > 3000, first, second, unread >= 8 && unread <= 12, direct, following];
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,[true,[12,['Question 1']],[12,['Question 16']],true,true,true]);
});

test('Assistant shows the current step on the way back to the live reply', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320, height:568, deviceScaleFactor:1, mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    const show = (title, total = 2, request = '') => app.setReading('thread',
      '<div class="w-docked" style="width:310px;height:530px;flex:none">' +
      '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true" ' +
      'data-row-start="0" data-row-count="2" data-row-total="' + total + '">' +
      '<div class="w-day-sep" data-unread>Unread</div><div class="w-msg" style="min-height:920px">Earlier</div>' +
      '<div class="w-msg" data-agent><div class="w-col"><div class="w-col"><div class="w-row">' +
      (title ? '<span class="w-spinner inline"></span><span class="w-text role-caption fill">' +
        title + '</span>' : 'Done') + '</div>' + request + '</div></div></div></div>' +
      '<div class="w-history-jump"><button class="w-btn" data-jump="unread"><svg class="tilo-glyph"></svg>Ungelesen</button>' +
      '<button class="w-btn" data-jump="latest"><svg class="tilo-glyph"></svg>Zum Ende</button></div></div>' +
      '<div class="w-docked-foot"><textarea class="w-input" data-k="draft">Keep this</textarea></div></div>');
    try {
      show('Reading the calendar');
      await frame();
      const pane = app.surface.querySelector('.w-docked-content');
      const draft = app.surface.querySelector('textarea');
      const jump = app.surface.querySelector('[data-jump="latest"]');
      draft.focus();
      draft.setSelectionRange(2, 5);
      pane.scrollTop = 120;
      await frame();
      const height = jump.offsetHeight;
      const title = 'Checking the release date against the team calendar ' + 'x'.repeat(180);
      show(title, 2, '<div class="w-row"><span class="w-spinner inline"></span>' +
        '<span class="w-text role-caption fill">Checking tasks</span></div>');
      await frame();
      const bounds = jump.getBoundingClientRect();
      const steady = pane.scrollTop === 120 && document.activeElement === draft &&
        draft.selectionStart === 2 && draft.selectionEnd === 5;
      const fitted = height >= 44 && height === bounds.height && bounds.right <= 320 &&
        bounds.bottom <= draft.getBoundingClientRect().top && jump.scrollWidth <= jump.clientWidth;
      const current = jump.querySelector('.w-parallel-count')?.textContent === '+1' &&
        jump.textContent.includes(title) && jump.textContent.includes('Zum Ende') &&
        !jump.querySelector('[role=status]') && !jump.getAnimations({subtree:true}).length;
      jump.focus();
      show('');
      await frame();
      const done = document.activeElement === jump && jump.textContent === 'Zum Ende' && !jump.title;
      show('Old step', 12);
      const paged = !jump.textContent.includes('Old step');
      show('Sending the update', 2, '<div style="min-height:360px">Details</div>');
      await frame();
      const caption = jump.querySelector('.w-current-step');
      const summarized = caption.offsetWidth > 0;
      pane.querySelector('.w-text.role-caption').scrollIntoView({block:'center'});
      await frame(); await frame();
      const once = summarized && !caption.offsetWidth && jump.querySelector('.w-jump-action').offsetWidth > 10;
      pane.scrollTop = 120;
      await frame(); await frame();
      const restored = caption.offsetWidth > 0;
      jump.click();
      await frame();
      const returned = !jump.offsetHeight && pane.scrollHeight - pane.scrollTop - pane.clientHeight <= 1;
      pane.scrollTop = 120;
      await frame();
      jump.focus();
      show('Another running step', 2, '<section class="w-card"><header class="w-card-head">' +
        '<h3 class="w-card-title">Freigabe erforderlich</h3></header>' +
        '<div style="min-height:700px">Reason</div><button>Allow once</button></section>');
      await frame();
      const review = app.surface.querySelector('[data-jump=review]');
      const card = pane.querySelector('.w-card');
      let decided = false;
      card.querySelector('button').onclick = () => { decided = true; };
      const separate = review.textContent === 'Freigabe erforderlich' && review.offsetHeight >= 44 &&
        app.surface.querySelector('[data-jump=unread]').offsetWidth >= 44 &&
        review.getBoundingClientRect().right <= 320 && jump.offsetHeight >= 44 && jump.dataset.jump === 'latest' && document.activeElement === jump;
      review.firstElementChild.click();
      await frame();
      const top = card.getBoundingClientRect().top - pane.getBoundingClientRect().top;
      const safe = top >= 0 && top < 20 && document.activeElement === card && !decided;
      show('');
      await frame();
      const cleared = !app.surface.querySelector('[data-jump=review]');
      const pending = '<section class="w-card"><header class="w-card-head">' +
        '<h3 class="w-card-title">Approval needed</h3></header><div class="w-card-body">' +
        '<span class="w-text role-subheading">Send the revised plan to Mia?</span>' +
        '<div style="min-height:720px">Details</div><button>Send</button></div></section>';
      pane.scrollTop = pane.scrollHeight;
      await frame();
      draft.focus();
      draft.setSelectionRange(1, 4);
      show('', 2, pending + pending);
      await frame();
      const offset = () => pane.querySelector('.w-card').getBoundingClientRect().top - pane.getBoundingClientRect().top;
      const framed = offset() >= 0 && offset() < 20 && document.activeElement === draft &&
        draft.selectionStart === 1 && draft.selectionEnd === 4;
      pane.scrollTop = 120;
      await frame();
      const chip = app.surface.querySelector('[data-jump=review]');
      const question = chip.querySelector('.w-request-reason');
      const parallel = question.textContent === 'Send the revised plan to Mia?' &&
        question.clientHeight > 0 && question.scrollHeight <= question.clientHeight &&
        question.getBoundingClientRect().top > chip.querySelector('.w-current-step').getBoundingClientRect().top &&
        chip.querySelector('.w-parallel-count')?.textContent === '+1' &&
        chip.getBoundingClientRect().right <= 320 && chip.scrollWidth <= chip.clientWidth;
      jump.click();
      await frame();
      show('', 2, pending.replace('720px', '780px') + pending);
      await frame();
      const end = pane.scrollHeight - pane.scrollTop - pane.clientHeight <= 1;
      show('');
      await frame();
      show('', 2, pending);
      await frame();
      const next = offset() >= 0 && offset() < 20;
      show('');
      await frame();
      const resumed = pane.scrollHeight - pane.scrollTop - pane.clientHeight <= 1;
      return {once, restored, steady, fitted, current, done, paged, returned, separate, safe, cleared, framed, parallel, end, next, resumed};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result, {once:true, restored:true, steady:true, fitted:true, current:true, done:true, paged:true, returned:true,
    separate:true, safe:true, cleared:true, framed:true, parallel:true, end:true, next:true, resumed:true});
});

test('Assistant keeps long activity accessible while reading earlier replies', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:800, height:760, deviceScaleFactor:1, mobile:false});
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {
      features: [{name:'prefers-reduced-motion', value:reduced ? 'reduce' : 'no-preference'}],
    });
    await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      let app;
      await new Promise(onReady => {
        app = mountTilolangApp({
          container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
          client: {onChanges() { return () => {}; }}, onReady,
        });
      });
      const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      try {
        const steps = Array.from({length:24}, (_, i) =>
          '<details class="w-disclosure dense"><summary class="w-disclosure-header">' +
          '<span class="w-row-icon"></span>Step ' + i + '</summary></details>').join('');
        app.setReading('thread', '<div class="w-nav-main" style="width:390px;height:680px;flex:none">' +
          '<div class="w-docked"><div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
          '<div class="w-msg" style="min-height:720px">Earlier</div>' +
          '<div class="w-list-item w-msg" data-agent><div class="w-col"><details class="w-disclosure dense">' +
          '<summary class="w-disclosure-header">Completed 24 steps</summary>' +
          '<div class="w-disclosure-body"><div class="w-col">' + steps + '</div></div></details></div></div>' +
          '<div class="w-msg" style="min-height:720px">Later</div></div><div class="w-history-jump"></div></div>' +
          '<div class="w-docked-foot"><textarea class="w-input w-rich-input" data-k="draft"></textarea></div></div></div>');
        await frame();
        const pane = app.surface.querySelector('.w-docked-content');
        const group = pane.querySelector('details');
        const heading = group.firstElementChild;
        const top = node => node.getBoundingClientRect().top;
        const draft = app.surface.querySelector('textarea');
        draft.value = 'Review the fourth step';
        draft.setSelectionRange(11,17);
        const bottom = node => node.getBoundingClientRect().bottom;
        pane.scrollTop += bottom(heading) - bottom(pane) + 6;
        await frame();
        heading.click();
        const fourth = group.querySelectorAll('.w-row-icon')[3].closest('summary');
        const visible = () => fourth.offsetHeight > 0 && bottom(fourth) <= Math.min(bottom(group), bottom(pane));
        for (let i=0; i<60 && !visible(); i++) await frame();
        if (!visible() || top(heading)<top(pane)+80) throw Error('Lost activity context');
        if (draft.value!=='Review the fourth step' || draft.selectionStart!==11 || draft.selectionEnd!==17) {
          throw Error('Reading steps changed the draft');
        }
        pane.scrollTo({top:pane.scrollTop,behavior:'instant'});
        heading.click();
        await frame();
        group.getAnimations({subtree:true}).forEach(a=>a.finish());
        await frame();
        pane.scrollTop += bottom(heading) - bottom(pane) + 6;
        await frame();
        const before = pane.scrollTop;
        heading.click();
        pane.dispatchEvent(new WheelEvent('wheel', {deltaY:-20}));
        await frame();
        group.getAnimations({subtree:true}).forEach(a=>a.finish());
        await frame();
        if (Math.abs(pane.scrollTop-before)>1) throw Error('Scroll input should cancel the reveal');
        heading.click();
        await frame();
        group.getAnimations({subtree:true}).forEach(a=>a.finish());
        await frame();
        pane.scrollTop += top(group) - top(pane) - 40;
        await frame();
        heading.click();
        await frame();
        group.getAnimations({subtree:true}).forEach(a => a.finish());
        await frame();
        const step = group.querySelectorAll('details > summary')[7];
        pane.scrollTop += top(step) - top(pane) - 8;
        await frame();
        const rect = heading.getBoundingClientRect();
        if (Math.abs(rect.top - top(pane)) > 1 || !heading.contains(document.elementFromPoint(rect.left + 20, rect.top + 10))) {
          throw Error('Lost the collapse control ' + [rect.top, top(pane), top(group)]);
        }
        step.focus({preventScroll:true});
        if (top(step) < heading.getBoundingClientRect().bottom) throw Error('Focused step hidden under heading');
        heading.click();
        await frame();
        group.getAnimations({subtree:true}).forEach(a => a.finish());
        await frame();
        if (group.open || Math.abs(top(heading) - top(pane)) > 2) throw Error('Lost earlier reply after collapse');
      } finally { app.dispose(); style.remove(); }
    })()`);
  }
});

test('a new Assistant chat keeps the first question together as the keyboard opens', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:768, height:740, deviceScaleFactor:1, mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({container:document.body,
      appDir:'apps/tl/assistant',appId:'so.tilo.assistant',client:{onChanges(){}},onReady}));
    window.show = (menu, sent) => app.setReading('thread', '<main class="w-nav-main" style="flex:none;width:' +
      (menu ? '320px;height:620px' : '610px;height:340px;transform-origin:top left;transform:scale(.8)') + '">' +
      '<div class="w-docked"' + (sent ? '' : ' data-centre') + '><div class="w-docked-content">' +
      (sent ? '<div class="w-vlist" data-follow-end><div class="w-msg">Answer</div></div><div class="w-history-jump"></div>' :
      '<div class="w-col"><div class="w-col">' +
      '<div class="w-empty inline introduction"><div class="w-empty-icon"><svg class="tilo-glyph"></svg></div>' +
      '<div class="w-empty-title">What can I do for you?</div></div><div class="w-col"></div>' +
      '</div></div>') + '</div><div class="w-docked-foot"><div class="w-col"><div class="w-row">' +
      '<textarea class="w-input w-rich-input" data-submit data-k="question" rows="1">First question</textarea>' +
      '<button class="w-btn icon-only">Send</button></div><div class="w-row"><div class="w-menu-wrap ' +
      (menu?'open':'')+'"><button class="w-btn">Model</button>' +
      (menu?'<div class="w-popover-body" data-side="above"><button class="w-btn">Model B</button></div>':'') +
      '</div></div></div></div></div></main>');
    show(false);
    for (const animation of app.surface.getAnimations({subtree:true})) animation.finish();
  })()`);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:reduced?'reduce':'no-preference'}]});
    const result = await tab.evaluate(`(async()=>{
      const pane = app.surface.querySelector('main'), field = pane.querySelector('textarea');
      const icon = pane.querySelector('.w-empty-icon svg'), model = pane.querySelector('.w-menu-wrap');
      const rect = el => el.getBoundingClientRect();
      field.focus({preventScroll:true});
      field.setSelectionRange(2,7);
      icon.getAnimations().forEach(a=>a.finish());
      const moves = getComputedStyle(icon).rotate !== 'none';
      for (const width of [320,610]) {
        pane.style.width = width + 'px';
        let previous;
        for (const height of [580,502,501,500,499,498,412,411,410,409,408,320,260,200]) {
          pane.style.height = height + 'px';
          const draft = rect(field), tool = rect(model);
          if (previous?.height === height+1 && Math.abs(draft.top-previous.y)>4) throw Error('Draft jumped at '+height);
          if (draft.width < rect(pane).width*.65 || draft.bottom > tool.top || tool.bottom > rect(pane).bottom ||
              !model.contains(document.elementFromPoint(tool.left+10,tool.top+10))) throw Error('Lost controls at '+[width,height]);
          previous = {height,y:draft.top};
        }
      }
      const kept = field === document.activeElement && field.selectionStart === 2 && field.selectionEnd === 7;
      field.blur();
      return {kept,moves};
    })()`);
    assert.deepEqual(result,{kept:true,moves:!reduced});
  }
  await tab.evaluate('show(true)');
  await tab.waitFor("!!document.querySelector('.w-popover-body[data-flipped]')", {timeout:3000});
  assert.ok(await tab.evaluate(`(()=>{
    const panel = document.querySelector('.w-popover-body').getBoundingClientRect();
    return panel.top >= document.querySelector('.w-menu-wrap').getBoundingClientRect().bottom &&
      panel.bottom <= app.surface.querySelector('main').getBoundingClientRect().bottom;
  })()`));
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'no-preference'}]});
  await tab.evaluate(`(()=>{
    show(false);
    const pane = app.surface.querySelector('main');
    const field = pane.querySelector('textarea');
    field.focus({preventScroll:true});
    const positions = () => [...pane.querySelectorAll('button')].map(el=>el.getBoundingClientRect());
    app.surface.getAnimations({subtree:true}).forEach(a=>a.finish());
    const initial = positions();
    show(false, true);
    const animations = app.surface.getAnimations({subtree:true});
    const transcript = pane.querySelector('.w-conversation');
    const height = transcript.clientHeight;
    for (let time=0; time<=240; time+=8) {
      for (const motion of animations) { motion.pause(); motion.currentTime=time; }
      const [send, tool] = positions();
      if (!time && [send,tool].some((r,i)=>Math.hypot(r.x-initial[i].x,r.y-initial[i].y)>1)) {
        throw Error('First reply displaced a control '+JSON.stringify([initial,positions()]));
      }
      if (send.right>tool.left+1 && send.bottom>tool.top+1 || transcript.clientHeight!==height) {
        throw Error('Controls crossed or transcript shifted at '+time);
      }
    }
    if (document.activeElement!==field || positions()[1].top>=positions()[0].bottom) throw Error('Lost inline draft');
  })()`);
  await tab.evaluate('app.dispose()');
});

test('Assistant keeps the first draft focused as it settles below the reply', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  for (const [width, reduced] of [[800, false], [800, true], [768, false]]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width, height:760, deviceScaleFactor:1, mobile:false});
    await tab.send('Emulation.setEmulatedMedia', {
      features: [{name:'prefers-reduced-motion', value:reduced ? 'reduce' : 'no-preference'}],
    });
    const result = await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      let app;
      await new Promise(onReady => {
        app = mountTilolangApp({
          container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
          client: {onChanges() { return () => {}; }}, onReady,
        });
      });
      const show = body => app.setReading('thread', '<div class="w-nav-main" style="width:768px;height:680px;flex:none">' +
        '<div class="w-docked"' + (!body.includes('w-empty') ? '' : ' data-centre') + '><div class="w-docked-content">' + body +
        '</div><div class="w-docked-foot"><div class="w-row">' +
        '<div class="w-col" style="width:100%;max-width:40rem"><div class="w-col" style="gap:6px"><div class="w-row">' +
        '<textarea rows="1" class="w-input w-rich-input" data-submit data-k="draft">Draft</textarea>' +
        '<button class="w-btn icon-only">Send</button></div><div class="w-row">Attach</div></div></div></div></div></div></div>');
      try {
        show('<div class="w-col"><div class="w-col"><div class="w-empty inline introduction">Welcome</div>' +
          '<div class="w-col"><button class="w-btn" data-fill>Catch up</button></div></div></div>');
        const field = app.surface.querySelector('textarea');
        const foot = field.closest('.w-docked-foot');
        foot.getAnimations().forEach(a => a.finish());
        field.focus({preventScroll:true});
        field.setSelectionRange(1, 3);
        const y = node => node.getBoundingClientRect().top;
        const grid = app.surface.querySelector('button[data-fill]').parentElement;
        const draft = field.closest('.w-col').getBoundingClientRect();
        const bounds = grid.getBoundingClientRect();
        const inset = parseFloat(getComputedStyle(grid).paddingInlineStart);
        if (Math.abs(bounds.left + inset - draft.left) > 1 || Math.abs(bounds.right - inset - draft.right) > 1) {
          throw Error('Draft edges diverged from suggestions ' + [bounds.width, inset, draft.width]);
        }
        const centered = y(app.surface.querySelector('.w-empty')) < y(field) &&
          y(field) < y(app.surface.querySelector('button[data-fill]'));
        // Opening a navigation rail reduces the conversation width without
        // changing the viewport. Keep typing in place until the first reply.
        foot.parentElement.parentElement.style.width = '560px';
        const besideRail = y(app.surface.querySelector('.w-empty')) < y(field) &&
          y(field) < y(app.surface.querySelector('button[data-fill]'));
        const pane = foot.parentElement.parentElement;
        pane.style.height = '510px';
        const starter = app.surface.querySelector('button[data-fill]');
        if (y(field) >= y(starter) || starter.getBoundingClientRect().bottom > pane.getBoundingClientRect().bottom) {
          throw Error('A short desktop split displaced the draft or clipped its starter');
        }
        for (const width of [360, 349, 320]) {
          pane.style.width = width + 'px';
          if (y(field) >= y(starter) || document.activeElement !== field) {
            throw Error('Narrowing the workspace displaced the draft at ' + width);
          }
        }
        pane.style.height = '360px';
        if (y(field) <= y(starter)) throw Error('The keyboard covered the draft');
        pane.style.height = '680px';
        const transcript = '<div class="w-vlist" data-follow-end="true"><div class="w-msg">Hello</div></div>' +
          '<div class="w-history-jump"></div>';
        const panel = field.closest('.w-col');
        const tools = panel.lastElementChild;
        const origin = [field, tools].map(y);
        const metrics = () => {
          const {fontSize, lineHeight} = getComputedStyle(field);
          return [fontSize, lineHeight].join('/');
        };
        const welcome = metrics();
        show(transcript);
        if (metrics() !== welcome) throw Error('Draft type changed on send from ' + welcome + ' to ' + metrics());
        const history = app.surface.querySelector('.w-conversation');
        const move = foot.getAnimations()[0];
        const reveal = history.getAnimations()[0];
        const shrink = panel.getAnimations().find(a => a.effect.getKeyframes().some(k => 'rowGap' in k));
        if (!${reduced}) {
          for (const motion of [move, reveal, shrink]) {
            motion.pause();
            motion.currentTime = 0;
          }
          if ([field, tools].some((node, i) => Math.abs(y(node) - origin[i]) > 1)) {
            throw Error('Draft or attachment controls jumped on send');
          }
          const viewportHeight = history.clientHeight;
          let previous = y(tools);
          // Hit testing follows the visible transcript edge, even while a
          // long first message would extend behind the moving composer.
          for (const time of [24, 65, 110]) {
            move.currentTime = reveal.currentTime = shrink.currentTime = time;
            if (y(tools) <= previous || history.clientHeight !== viewportHeight) {
              throw Error('Tools reversed or transcript resized during send');
            }
            previous = y(tools);
            const x = history.getBoundingClientRect().left + 10;
            const inside = dy => document.elementsFromPoint(x, y(foot) + dy).includes(history);
            if (!inside(-2) || inside(2)) throw Error('Transcript crossed the composer at ' + time);
          }
        }
        show(transcript.replace('Hello', 'Hello again'));
        const once = ${reduced} ? !move && !reveal && !shrink : foot.getAnimations()[0] === move &&
          history.getAnimations()[0] === reveal;
        move?.finish();
        reveal?.finish();
        shrink?.finish();
        return {centered, besideRail, once, focused:document.activeElement === field && field.selectionStart === 1 &&
          field.selectionEnd === 3, pinned:y(foot) > y(foot.parentElement) + 500};
      } finally {
        app.dispose();
        style.remove();
      }
    })()`);
    assert.deepEqual(result, {centered:true, besideRail:true, once:true, focused:true, pinned:true});
  }
});

test('selecting part of a live answer holds the shell transcript while the same paragraph grows', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant',
        appId:'so.tilo.assistant', client:{onChanges(){return () => {}; }}, onReady});
    });
    try {
      const write = n => app.setReading('thread',
        '<div class="w-docked" style="width:340px;height:360px;flex:none">' +
        '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
        '<div class="w-msg" data-k="question" style="height:480px">Question</div>' +
        '<div class="w-msg" data-agent="1" data-k="reply"><p style="width:270px;line-height:24px">' +
        'North inlet' + ' along the shore'.repeat(n) + '</p></div></div><div class="w-history-jump">' +
        '<button data-jump="latest" class="w-btn">Latest</button></div></div></div>');
      const paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
      write(0);
      await paint();
      const pane = app.surface.querySelector('.w-docked-content');
      const text = pane.querySelector('p').firstChild;
      getSelection().setBaseAndExtent(text, 0, text, text.length);
      const top = pane.scrollTop;
      write(6);
      await paint();
      write(12);
      await paint();
      return [getSelection().toString(), pane.scrollTop === top && top > 0,
        !!app.surface.querySelector('[data-show~="latest"]')];
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result, ['North inlet',true,true]);
});

test('streamed Assistant lines settle together and yield to the reader', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {
      features:[{name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'}],
    });
    const result = await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      let app;
      await new Promise(onReady => {
        app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant',
          appId:'so.tilo.assistant', client:{onChanges(){return () => {}; }}, onReady});
      });
      try {
        const write = n => app.setReading('thread',
          '<div class="w-docked" style="width:340px;height:360px;flex:none">' +
          '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
          '<div class="w-msg" data-k="question" style="height:480px">Question</div>' +
          '<div class="w-msg" data-agent="1" data-k="reply"><p style="line-height:24px">' +
          'Line<br>'.repeat(n) + 'Writing</p></div></div><div class="w-history-jump">' +
          '<button data-jump="latest" class="w-btn">Latest</button></div></div></div>');
        const tick = () => new Promise(requestAnimationFrame);
        write(2);
        await tick(); await tick();
        const pane = app.surface.querySelector('.w-docked-content');
        const gap = () => pane.scrollHeight - pane.clientHeight - pane.scrollTop;
        const start = pane.scrollTop;
        write(4);
        let intermediate = false;
        for (let i = 0; i < 40; i++) {
          await tick();
          if (gap() <= 1) break;
          if (pane.scrollTop > start) intermediate = true;
        }
        const landed = gap() <= 1 && pane.scrollTop > start;
        write(5);
        await tick(); await tick();
        pane.scrollBy({top:-100,behavior:'instant'});
        const reading = pane.scrollTop;
        await tick();
        write(6);
        await tick(); await tick();
        const held = pane.scrollTop === reading && !!app.surface.querySelector('[data-show~="latest"]');
        pane.scrollTop = pane.scrollHeight;
        await tick(); await tick();
        write(7);
        await tick(); await tick();
        write(8);
        for (let i = 0; i < 40 && gap() > 1; i++) await tick();
        const resumed = gap() <= 1;
        // Keep real layout, scroll events and ResizeObserver delivery, but
        // sample the same burst at two display rates even on a busy worker.
        const request = window.requestAnimationFrame;
        let now = performance.now(), lines = 8;
        window.requestAnimationFrame = fn => request.call(window, () => fn(now));
        performance.now = () => now;
        const bursts = [];
        try {
          for (const hz of [60, 120]) {
            const steps = [];
            let previous = pane.scrollTop;
            for (let i = 0; i < hz / 2; i++) {
              // A line per frame followed by a single six-line chunk.
              if (i < 12) write(++lines);
              if (i === 12) write(lines += 6);
              now += 1000 / hz;
              await tick();
              steps.push(pane.scrollTop - previous);
              previous = pane.scrollTop;
            }
            bursts.push({hz, steps, gap:gap()});
          }
          // Start near the end and stream ten lines into the same reply
          // during the return. The old destination must not become a stop
          // followed by a single jump over the entire new chunk.
          const latest = app.surface.querySelector('[data-jump="latest"]');
          pane.scrollTop -= 220;
          await tick(); await tick();
          let previous = pane.scrollTop;
          latest.click();
          const steps = [];
          for (let i = 0; i < 30; i++) {
            if (i === 4) write(lines += 10);
            now += 1000 / 60;
            await tick();
            steps.push(pane.scrollTop - previous);
            previous = pane.scrollTop;
          }
          bursts.push({returning:true, steps, gap:gap()});
          // A reader can change direction before the next resize callback.
          pane.scrollTop -= 220;
          await tick(); await tick();
          latest.click();
          now += 32;
          await tick();
          pane.scrollTop -= 80;
          const interrupted = pane.scrollTop;
          write(++lines);
          now += 32;
          await tick(); await tick();
          const yielded = pane.scrollTop === interrupted && latest.offsetWidth > 0;
          if (!yielded) throw Error('return to latest overrode a manual scroll');
          pane.scrollTop = pane.scrollHeight;
          await tick(); await tick();
        } finally {
          window.requestAnimationFrame = request;
          delete performance.now;
        }
        // A scroll made during this frame is visible to ResizeObserver
        // before the browser delivers its scroll event on the next one.
        await tick();
        write(++lines);
        pane.scrollBy({top:-120, behavior:'instant'});
        const chosen = pane.scrollTop;
        await tick(); await tick();
        return {intermediate, landed, held, resumed, bursts, stayed:pane.scrollTop === chosen};
      } finally { app.dispose(); style.remove(); }
    })()`);
    const {bursts, ...reading} = result;
    assert.deepEqual(reading, {intermediate:!reduced, landed:true, held:true, resumed:true, stayed:true});
    for (const burst of bursts) {
      assert.ok(Math.abs(burst.gap) <= 1, JSON.stringify(burst));
      assert.ok(burst.steps.every(step => step >= 0), JSON.stringify(burst));
      // No single-frame skip of even half the batch. Reduced motion
      // should expose the new lines immediately instead.
      const limit = burst.returning ? 120 : 72;
      assert.equal(Math.max(...burst.steps) >= limit, reduced, JSON.stringify(burst));
      if (burst.returning) assert.ok(burst.steps.reduce((a,b) => a+b,0) > 360, JSON.stringify(burst));
    }
  }
});

test('opening a live Assistant result reveals its editor without losing the keyboard control', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {
      features:[{name:'prefers-reduced-motion', value:reduced ? 'reduce' : 'no-preference'}],
    });
    const result = await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      let app;
      await new Promise(onReady => app = mountTilolangApp({container:document.body,
        appDir:'apps/tl/assistant', appId:'so.tilo.assistant', client:{onChanges(){return ()=>{};}}, onReady}));
      const frame = () => new Promise(done => requestAnimationFrame(done));
      const render = open => app.setReading('thread',
        '<div class="w-docked" style="height:320px;width:360px;flex:none"><div class="w-docked-content">' +
        '<div class="w-vlist" data-page-column data-follow-end="true">' +
        '<div class="w-list-item w-msg" data-k="a" style="min-height:600px">Earlier turns</div>' +
        '<div class="w-list-item w-msg" data-agent data-k="b"><div class="w-col" style="gap:0">' +
        '<div class="w-row"><div class="w-col"><div class="w-drag-source" data-resource="note" role="button">Plan</div></div>' +
        '<button data-k="toggle" class="w-btn" data-icon="chevron-' + (open ? 'up' : 'down') + '">Details</button></div>' +
        (open ? '<div class="w-col" style="height:380px;flex:none"><textarea>Title</textarea></div>' : '') +
        '</div></div></div><div class="w-history-jump"><button data-jump="latest">Latest</button></div>' +
        '</div></div>');
      try {
        render(false);
        await frame(); await frame();
        const pane = app.surface.querySelector('.w-docked-content');
        const button = pane.querySelector('button');
        const y = () => button.getBoundingClientRect().top - pane.getBoundingClientRect().top;
        button.focus();
        const before = y();
        button.click();
        render(true);
        const immediate = y();
        for (let i = 0; i < 60 && y() > 40; i++) await frame();
        const revealed = y() >= 0 && y() <= 40 && button.getAttribute('aria-expanded') === 'true';
        const focused = document.activeElement === button;
        button.click();
        render(false);
        await frame(); await frame();
        return {revealed, focused, moved:before - immediate > 50,
          resumed:Math.abs(y() - before) <= 1 && button.getAttribute('aria-expanded') === 'false'};
      } finally { app.dispose(); style.remove(); }
    })()`);
    assert.deepEqual(result, {revealed:true, focused:true, moved:reduced, resumed:true});
  }
});

test('Assistant follows replies and a growing draft until the reader scrolls up', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {
      features: [{name:'prefers-reduced-motion', value:reduced ? 'reduce' : 'no-preference'}],
    });
    const result = await tab.evaluate(`(async () => {
      const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
      const style = document.createElement('style');
      style.textContent = ${JSON.stringify(css)};
      document.head.append(style);
      let app;
      await new Promise(onReady => {
        app = mountTilolangApp({
          container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
          client: {onChanges() { return () => {}; }}, onReady,
        });
      });
      const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const render = (count, draft = 'Working draft', tail = '') => app.setReading('thread',
        '<div class="w-docked" style="width:340px;height:360px;flex:none">' +
        '<div class="w-docked-content"><div class="w-vlist" data-page-column data-follow-end="true">' +
        Array.from({length: count}, (_, i) =>
          (i === 24 ? '<div class="w-day-sep">Today</div><div class="w-day-sep" data-unread>New messages</div>' : '') +
          '<div class="w-list-item w-msg" data-k="m' + i + '">' +
          'Message ' + i + (i === count - 1 ? tail : '') + '</div>').join('') +
        '</div><div class="w-history-jump"><button class="w-btn" data-jump="latest">Jump to latest</button>' +
        '</div></div><div class="w-docked-foot"><div class="w-row">' +
        '<textarea class="w-input" rows="1" data-autogrow data-submit="1" data-k="draft">' + draft +
        '</textarea></div></div></div>');
      try {
        render(24);
        await frame();
        const pane = app.surface.querySelector('.w-docked-content');
        const field = app.surface.querySelector('textarea');
        const gap = () => pane.scrollHeight - pane.scrollTop - pane.clientHeight;
        const initial = gap();
        const height = field.offsetHeight;
        field.focus();
        const draft = 'Long line of text '.repeat(12);
        field.value = draft;
        field.dispatchEvent(new Event('input', {bubbles:true}));
        field.setSelectionRange(2, 7);
        await frame();
        const grew = field.offsetHeight > height && gap() <= 1;
        render(25, draft);
        const reply = pane.firstElementChild.lastElementChild;
        const arrival = reply.getAnimations()[0];
        render(25, draft, ' more words'.repeat(30));
        const once = ${reduced} ? !arrival : !!arrival && reply.getAnimations()[0] === arrival;
        await frame();
        // The next chunk can render before the scroll from the previous
        // chunk reaches the list's listener. The reader hasn't moved.
        let advanced = false;
        pane.addEventListener('scroll', () => {
          reply.append(' another line'.repeat(6));
          advanced = true;
        }, {capture:true, once:true});
        reply.append(' streaming'.repeat(6));
        await frame();
        await frame();
        const streamed = advanced && gap();
        pane.scrollTop -= 48;
        await frame();
        const top = pane.scrollTop;
        render(26, draft, ' more words'.repeat(60));
        await frame();
        const held = pane.scrollTop === top && !pane.firstElementChild.lastElementChild.getAnimations().length;
        app.surface.querySelector('[data-jump=latest]').click();
        await frame();
        const tail = pane.firstElementChild.lastElementChild;
        tail.append(' still streaming'.repeat(16));
        for (let i = 0; i < 60 && gap() > 1; i++) await frame();
        tail.append(' and one more line'.repeat(6));
        await frame();
        const jumped = gap();
        render(27, draft);
        await frame();
        const history = '<details class="w-disclosure dense"><summary class="w-disclosure-header">Steps</summary>' +
          '<div class="w-disclosure-body" style="height:680px">Completed work</div></details>';
        render(27, draft, history);
        await frame();
        const header = pane.querySelector('summary');
        const details = header.parentElement;
        const collapsed = details.offsetHeight;
        const toggle = async () => {
          const target = collapsed + (details.open ? 0 : 680);
          header.click();
          for (let i = 0; i < 60 && details.offsetHeight !== target; i++) await frame();
          await frame();
        };
        const before = header.getBoundingClientRect().top;
        await toggle();
        const anchored = gap() > 500 && Math.abs(header.getBoundingClientRect().top - before) <= 1;
        render(27, draft, history.replace('Steps', 'More steps'));
        await frame();
        const reading = header.parentElement.open && header.textContent === "More steps" && gap() > 500;
        await toggle();
        render(28, draft);
        await frame();
        const kept = document.activeElement === field && field.selectionStart === 2 && field.selectionEnd === 7;
        const nativeKeys = [{isComposing:true}, {keyCode:229}, {shiftKey:true}].every(options =>
          field.dispatchEvent(new KeyboardEvent('keydown', {bubbles:true, cancelable:true, key:'Enter', ...options})));
        return {initial, grew, once, streamed, held, jumped, anchored, reading, resumed:gap(), kept, nativeKeys};
      } finally { app.dispose(); }
    })()`);
    assert.deepEqual(result, {initial:0, grew:true, once:true, streamed:0, held:true, jumped:0, anchored:true, reading:true, resumed:0, kept:true, nativeKeys:true});
  }
});

test('reply details stay inside a narrow transcript above or below their button', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const placements = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant', appId:'so.tilo.assistant',
        client:{onChanges() { return () => {}; }}, onReady});
    });
    const result = [];
    app.setReading('thread', '<div class="w-docked-content" style="width:280px;height:230px;flex:none;overflow:auto">' +
      '<div class="w-list-item w-msg" style="padding-block:150px 300px">' +
      '<div class="w-row">Answered by GPT-5<div class="w-menu-wrap open">' +
      '<button class="w-btn">Usage</button><div class="w-popover-body" data-side="above">' +
      '1.5k tokens (1.2k in / 300 out) · $0.0123</div></div></div></div></div>');
    const pane = document.querySelector('.w-docked-content');
    // Move the same open panel across both edges without another render.
    for (const [top,height] of [[0,230],[150,230],[65,230],[65,130],[0,230]]) {
      pane.style.height = height + "px";
      pane.scrollTop = top;
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const area = pane.getBoundingClientRect();
      const popup = pane.querySelector('.w-popover-body').getBoundingClientRect();
      const row = pane.querySelector('.w-row').getBoundingClientRect();
      result.push([pane.scrollWidth === pane.clientWidth, popup.top >= area.top && popup.bottom <= area.bottom,
        popup.top >= row.bottom, popup.bottom <= row.top]);
    }
    app.surface.dataset.tlApp = 'so.tilo.assistant';
    const panel = pane.querySelector('.w-popover-body');
    const facts = document.createElement('div');
    facts.className = 'w-row';
    panel.replaceChildren(facts);
    for (const label of ['1.5k tokens', '1.2k input', '300 output', '$0.0123']) {
      const fact = document.createElement('span');
      fact.className = 'w-text role-caption';
      fact.textContent = label;
      facts.append(fact);
    }
    const [total, input, output, cost] = facts.children;
    const grouped = total.offsetTop === cost.offsetTop && input.offsetTop === output.offsetTop &&
      input.offsetTop > total.offsetTop && panel.scrollWidth === panel.clientWidth;
    cost.remove();
    const noPrice = total.offsetTop < input.offsetTop && input.offsetTop === output.offsetTop;
    const row = panel.parentElement.parentElement;
    panel.parentElement.classList.remove('open');
    panel.remove();
    row.firstChild.remove();
    const model = document.createElement('span');
    model.className = 'w-text role-caption truncate fill';
    model.style.setProperty('--text-fill', '1');
    const duration = document.createElement('span');
    duration.className = 'w-text role-caption numeric';
    duration.textContent = '· 12m 39s';
    row.prepend(model, duration);
    model.textContent = 'Answered by GPT-5';
    const compact = duration.offsetLeft - model.offsetLeft - model.offsetWidth <= 8;
    const height = duration.offsetHeight;
    model.textContent = 'Answered by ' + 'extended-model-'.repeat(8);
    const together = model.scrollWidth > model.clientWidth && duration.offsetHeight === height &&
      row.scrollWidth === row.clientWidth;
    app.dispose();
    return {result, grouped, noPrice, compact, together};
  })()`);
  const above = [true,true,false,true], below = [true,true,true,false];
  assert.deepEqual(placements, {result:[above,below,below,above,above], grouped:true, noPrice:true, compact:true, together:true});
});

test('a compact thread preview wraps beneath its reply button and keeps the date in view', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-msg"><div class="w-row" style="width:250px;flex-wrap:wrap">' +
      '<button class="w-chip">2 replies</button><div class="w-row" style="min-width:9rem;flex:1 1 0%;width:100%">' +
      '<span class="w-avatar">L</span><span class="w-text fill multiline" style="--lines:2">Hi</span>' +
      '<time>Jun 29</time></div></div></div>';
    const button = document.querySelector('button');
    const text = document.querySelector('.w-text');
    const date = document.querySelector('time');
    const bounds = el => el.getBoundingClientRect();
    const line = bounds(text).height;
    text.textContent = 'a'.repeat(400);
    const narrow = bounds(button).height >= 44 && bounds(button).bottom <= bounds(text).top &&
      bounds(text).height === 2 * line && text.scrollHeight > text.clientHeight &&
      bounds(text).right <= bounds(date).left && bounds(date).right <= bounds(button.parentNode).right;
    button.parentNode.style.width = '600px';
    return {narrow, wide:bounds(button).right <= bounds(text).left && bounds(button).bottom > bounds(text).top};
  })()`);
  assert.deepEqual(result, {narrow:true, wide:true});
});

test('result titles use a second line only when needed and keep the resource type in view', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const sizes = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const row = (text, mode) => '<div class="w-list-row dense" style="width:240px">' +
      '<div class="w-row-main"><div class="w-row-title-line"><span class="w-row-title ' + mode + '">' +
      text + '</span></div></div><span class="w-row-val">message</span></div>';
    const long = 'a'.repeat(400);
    document.body.innerHTML = row('Hi', 'multiline') + row(long, 'multiline') + row(long, '');
    return [...document.querySelectorAll('.w-list-row')].map(r => {
      const title = r.querySelector('.w-row-title');
      return [title.offsetHeight, r.scrollWidth <= r.clientWidth,
        title.getBoundingClientRect().right <= r.querySelector('.w-row-val').getBoundingClientRect().left];
    });
  })()`);
  const line = sizes[0][0];
  assert.ok(line > 0);
  assert.ok(Math.abs(sizes[1][0] - 2 * line) <= 1);
  assert.deepEqual(sizes, [[line, true, true], [sizes[1][0], true, true], [line, true, true]]);
});

test('list groups keep their folds through new rows and never count partial pages', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
    const show=(extra='',spacer='')=>app.setReading('thread',
      '<div class="w-nav-columns"><section class="w-nav-overview"><div class="w-vlist" data-k="today" data-opens-item>' +
      '<h3 class="w-list-group-head"><time datetime="2026-06-30">Today</time></h3>' +
      '<div class="w-list-item">Send report</div>' + extra +
      '<h3 class="w-list-group-head">No date</h3><div class="w-list-item">Buy boxes</div>' +
      '<h3 class="w-list-group-head" data-tail>Done</h3><div class="w-list-item">Book ticket</div>' +
      spacer + '</div></section></div>');
    show();
    const groups=()=>[...app.surface.querySelectorAll('.w-list-group')];
    const initial=groups().map(g=>g.open);
    const summary=groups()[0].querySelector('summary');
    summary.focus();
    summary.click();
    show('<div class="w-list-item">Review budget</div>');
    const preserved=!groups()[0].open && document.activeElement===summary &&
      summary.querySelector('.w-group-count').textContent==='2' && groups()[1].open;
    groups()[2].querySelector('summary').click();
    show();
    const completed=groups()[2].open;
    show('', '<div class="w-vlist-spacer" data-vlist-spacer="bottom"></div>');
    const partial=!groups().length && app.surface.querySelectorAll('.w-list-group-head').length===3;
    app.dispose();
    return {initial,preserved,completed,partial};
  })()`);
  assert.deepEqual(result,{initial:[true,true,false],preserved:true,completed:true,partial:true});
});

test('Calendar quick entry cancels just its draft and submits separate lines', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    function draw(text) {
      return JSON.stringify({ok:true, handle:1, body:
        '<input type="text" class="w-input entry" data-record="root-calendar" data-k="line"'
        + ' data-a="edit" data-submit="1" data-entry-cancel aria-label="New event" value="' + text + '">'});
    }
    export function web_open_app() { window.lines = []; window.events = []; return draw(''); }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') return draw(cmd.text);
      events.push([cmd.key, cmd.event]);
      if (cmd.key !== 'line') return '{"ok":true}';
      if (cmd.event === 'submit') lines.push(cmd.value);
      else if (cmd.event !== 'cancel') return '{"ok":false}';
      return draw('');
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/calendar', appId:'so.tilo.calendar', onReady}));
    window.entry = pane.surface.querySelector('input.entry');
    entry.focus();
  })()`);
  const press = async key => {
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key});
  };
  await tab.send('Input.imeSetComposition', {text:'test', selectionStart:4, selectionEnd:4});
  await press('Escape');
  assert.deepEqual(await tab.evaluate('[document.activeElement === entry, events]'), [true, []]);
  await tab.send('Input.imeSetComposition', {text:'', selectionStart:0, selectionEnd:0});
  await tab.send('Input.insertText', {text:'Tentative rehearsal!'});
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Backspace', code:'Backspace', windowsVirtualKeyCode:8});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Backspace', code:'Backspace', windowsVirtualKeyCode:8});
  assert.equal(await tab.evaluate('entry.value'), 'Tentative rehearsal');
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Escape', autoRepeat:true});
  assert.deepEqual(await tab.evaluate('[entry.value, events]'), ['Tentative rehearsal', []]);

  // A modal and an autocomplete own Escape before the underlying quick entry.
  await tab.evaluate(`pane.surface.insertAdjacentHTML('beforeend',
    '<div class="w-modal-backdrop"><div class="w-modal" data-k="dialog"></div></div>')`);
  await press('Escape');
  await tab.evaluate(`pane.surface.querySelector('.w-modal-backdrop').remove();
    pane.surface.insertAdjacentHTML('beforeend', '<div class="w-autocomplete"><input data-k="find" data-ac-cancel="true"></div>');
    pane.surface.querySelector('[data-k=find]').focus()`);
  await press('Escape');
  assert.deepEqual(await tab.evaluate('[entry.value, events]'),
    ['Tentative rehearsal', [['dialog', 'dismiss'], ['find', 'cancel']]]);
  await tab.evaluate('entry.focus()');
  await press('Escape');
  assert.deepEqual(await tab.evaluate('[entry.value, document.activeElement === entry, lines, events.at(-1)]'),
    ['', false, [], ['line', 'cancel']]);
  await tab.evaluate('entry.focus()');
  for (const text of ['Lighting Friday 3pm', 'Doors Friday 6pm']) {
    await tab.send('Input.insertText', {text});
    await press('Enter');
    assert.equal(await tab.evaluate('entry.value'), '');
  }
  assert.deepEqual(await tab.evaluate('lines'), ['Lighting Friday 3pm', 'Doors Friday 6pm']);
});

test('a mini month keeps keyboard focus in its own week and fits the sidebar', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/calendar',
      appId:'so.tilo.calendar',client:{onChanges(){return ()=>{};}},onReady}));
    try {
      const dates = Array.from({length:42},(_,i)=>'<button class="w-mini-day" data-k="day" data-a="edit" data-val="'+i+
        '" tabindex="'+(i===8?0:-1)+'"><time>'+i+'</time></button>').join('');
      app.setReading('thread','<div class="w-mini-month" style="width:210px">'+dates+'</div>');
      const month = app.surface.querySelector('.w-mini-month');
      const days = [...month.querySelectorAll('.w-mini-day')];
      days[8].focus();
      const move = key => {
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
        return days.indexOf(document.activeElement);
      };
      const path = ['ArrowDown','Home','End'].map(move);
      month.dir = 'rtl';
      path.push(move('ArrowRight'));
      return {path, fits:month.scrollWidth===month.clientWidth && days[7].offsetTop>days[0].offsetTop,
        stops:days.filter(day=>day.tabIndex===0).map(day=>day.dataset.val)};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result,{path:[15,14,20,19],fits:true,stops:['19']});
});

test('Calendar keeps busy weeks level and lets the keyboard explore dates before opening a day', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/calendar',
      appId:'so.tilo.calendar',client:{onChanges(){return ()=>{};}},onReady}));
    try {
      const meetings = Array.from({length:8},(_,i)=>'<button aria-label="Meeting '+i+'" class="w-timeline-chip tone-info">Meeting</button>').join('');
      const days = Array.from({length:42},(_,i)=>'<div class="w-timeline-cell'+(i===8?' selected':'')+'">' +
        '<button class="w-month-date"><time class="w-timeline-daynum">'+i+'</time></button>' +
        (i===8?meetings:'')+'</div>').join('');
      app.setReading('thread','<div class="w-timeline-month" style="width:350px">'+days+'</div>');
      const month = app.surface.querySelector('.w-timeline-month');
      const dates = [...month.querySelectorAll('.w-month-date')];
      const busy = dates[8], event = month.querySelector('.w-timeline-chip');
      const compact = busy.offsetHeight >= 44 && busy.offsetHeight === dates[0].offsetHeight &&
        busy.getAttribute('aria-description')?.includes('Meeting 7') && !event.offsetWidth;
      const rect = busy.getBoundingClientRect();
      const hit = document.elementFromPoint(rect.left + rect.width/2, rect.bottom - 10)?.closest('button') === busy;
      busy.focus();
      const move = key => {
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
        return dates.indexOf(document.activeElement);
      };
      const path = ['ArrowDown','ArrowLeft','Home','End','ArrowUp'].map(move);
      month.dir = 'rtl';
      path.push(move('ArrowRight'));
      month.style.width = '900px';
      return {compact,hit,path,wide:event.offsetWidth > 0 && !busy.querySelector('.w-day-marks').offsetWidth};
    } finally { app.dispose(); }
  })()`);
  assert.deepEqual(result, {compact:true,hit:true,path:[15,14,14,20,13,12],wide:true});
});

test('a due group drops its overdue warning at the last check and restores it on undo', async t => {
  const {tab} = await assistantReadingFixture(t);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
    const show = done => {
      const rows = ['Tea','Coffee'].map((name,i) => '<div class="w-list-item' + (done > i ? ' done' : '') +
        '" data-resource="'+name+'" data-k="'+name+'">'+name+'</div>');
      app.setReading('thread','<div class="w-nav-columns"><section class="w-nav-overview">' +
        '<div class="w-vlist" data-k="plan" data-opens-item><h3 class="w-list-group-head tone-danger" data-due-date="5. Mai">' +
        '<time datetime="2025-05-05">Überfällig seit 5. Mai</time></h3>'+rows.join('')+'</div></section></div>');
      const summary = app.surface.querySelector('summary');
      return [summary.querySelector('time').textContent,!!summary.querySelector('.tone-danger'),
        summary.querySelector('.w-group-count').textContent,summary.parentElement.open];
    };
    const first = show(0);
    app.surface.querySelector('details').open=false;
    const readings=[first,show(1),show(2),show(1)];
    app.dispose();
    return readings;
  })()`);
  assert.deepEqual(result,[
    ['Überfällig seit 5. Mai',true,'2',true],
    ['Überfällig seit 5. Mai',true,'1/2',false],
    ['5. Mai',false,'2/2',false],
    ['Überfällig seit 5. Mai',true,'1/2',false],
  ]);
});

test('a mixed title checkbox follows live changes without losing its touch target or focus', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
    const show = state => app.setReading('thread',
      '<div class="w-row" style="--tilo-on-state:#123456;--tilo-on-state-mark:white">' +
      '<label class="w-checkbox" data-k="done"><input type="checkbox" data-k="done" '+state+'></label>' +
      '<textarea class="w-input title" data-single-line>Groceries</textarea></div>');
    show('aria-checked="mixed"');
    const input = app.surface.querySelector('input');
    input.focus();
    const box = input.parentElement.getBoundingClientRect();
    const mixed = [input.indeterminate, getComputedStyle(input,'::before').opacity,box.width>=44,box.height>=44];
    show('checked');
    const checked = [input.indeterminate,input.checked,getComputedStyle(input).backgroundColor];
    show('');
    return [mixed,checked,input.checked,document.activeElement===input,input.getAnimations({subtree:true}).length];
  })()`);
  assert.deepEqual(result,[[true,'1',true,true],[false,true,'rgb(18, 52, 86)'],false,true,0]);
});

test('checking a task by touch leaves the title and adjacent rows independent', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const item = id => '<div class="w-list-item" data-resource="' + id + '" data-k="' + id + '">' +
    '<div class="w-list-row"><label class="w-row-check-target" data-stop-prop="true">' +
    '<input type="checkbox" class="w-row-check" data-ev="check" data-k="' + id + '" data-stop-prop="true"></label>' +
    '<div class="w-row-main"><div class="w-row-title-line"><span class="w-row-title">' + id + '</span></div></div></div></div>';
  const body = '<div class="w-nav-columns"><section class="w-nav-overview"><div class="w-vlist" data-k="list" data-opens-item>' +
    '<h3 class="w-list-group-head">Today</h3>' + item('Milk') + item('Books') + '</div></section></div>';
  const tab = await fixture(t, `
    export default function init() { window.calls = []; }
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)},css:${JSON.stringify(css)}}); }
    export function web_act(_,raw) {
      const cmd=JSON.parse(raw);
      window.calls.push([cmd.event,cmd.row ?? cmd.key]);
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
  })()`);
  const tap = async (selector, dx, dy) => {
    const {x,y} = await tab.evaluate(`(()=>{
      const r = document.querySelector('${selector}').getBoundingClientRect();
      return {x:r.x+r.width/2,y:r.y+r.height/2};
    })()`);
    await tab.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x:x+dx,y:y+dy}]});
    await tab.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
  };
  await tap('.w-row-check', -19, 18);
  await tap('.w-row-check', 19, -18);
  await tap('[data-resource=Books] .w-row-check', 0, -19);
  await tap('.w-open-item', 0, 0);
  assert.deepEqual(await tab.evaluate('window.calls'), [
    ['check','Milk'], ['check','Milk'], ['check','Books'], ['opened','Milk'],
  ]);
});

for (const motion of ['reduce','no-preference']) test('grouped task navigation follows live moves, skips folds and keeps the editor focused (' + motion + ')', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:motion}]});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
    const task = id => '<div class="w-list-item" data-k="'+id+'" data-resource="'+id+'">' +
      '<div class="w-list-row"><input class="w-row-check" type="checkbox"><div class="w-row-main">' +
      '<div class="w-row-title-line"><span class="w-row-title">'+id+'</span></div></div></div></div>';
    const show = (id, moved=false) => app.setReading('thread',
      '<div class="w-nav-columns"><section class="w-nav-overview"><div class="w-nav-pane-body" style="height:170px;flex:none">' +
      '<div class="w-vlist" data-k="today" data-opens-item data-open-item="'+id+'">' +
      '<h3 class="w-list-group-head">Today</h3>' + (moved ? '' : task('Milk')) +
      Array.from({length:14},(_,i)=>task('Call'+i)).join('') +
      '<h3 class="w-list-group-head">Tomorrow</h3>' + task('Books') + (moved ? task('Milk') : '') +
      '</div></div></section><textarea>Draft</textarea></div>');
    const key = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
    show('Milk');
    const pane=app.surface.querySelector('.w-nav-pane-body');
    const [first,second]=pane.querySelectorAll('details');
    const editor=app.surface.querySelector('textarea');
    const row = id => [...pane.querySelectorAll('.w-list-item')].find(n=>n.dataset.resource===id);
    const title = id => row(id).querySelector('button');
    const box = n => n.getBoundingClientRect();
    const visible = id => box(title(id)).top >= box(row(id).closest('details').firstElementChild).bottom &&
      box(title(id)).bottom <= box(pane).bottom;
    first.firstElementChild.focus();
    key('ArrowLeft');
    key('ArrowDown');
    const skipped=!first.open && document.activeElement===second.firstElementChild;
    key('Home');
    key('ArrowRight');
    key('ArrowRight');
    const entered=document.activeElement===title('Milk');
    second.open=false;
    row('Milk').querySelector('input').focus();
    show('Milk',true);
    const moved=second.open && document.activeElement===row('Milk').querySelector('input') && visible('Milk');
    title('Milk').focus();
    key('Home');
    key('ArrowDown');
    const top=visible('Call0');
    key('End');
    const end=visible('Milk') && document.activeElement===title('Milk');
    editor.focus();
    editor.setSelectionRange(1,3);
    first.open=false;
    await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    await Promise.all(first.getAnimations({subtree:true}).map(a=>a.finished.catch(()=>{})));
    show('Call9',true);
    const revealed=first.open && visible('Call9') && document.activeElement===editor && editor.selectionStart===1;
    const pinned=box(first).top < box(pane).top && box(first.firstElementChild).top >= box(pane).top;
    first.firstElementChild.click();
    const anchored=box(first).top >= box(pane).top - 1;
    show('Call9',false);
    const folded=!first.open && document.activeElement===editor;
    app.dispose();
    return {skipped,entered,moved,top,end,revealed,pinned,anchored,folded};
  })()`);
  assert.deepEqual(result,{skipped:true,entered:true,moved:true,top:true,end:true,revealed:true,pinned:true,anchored:true,folded:true});
});

test('a mailbox opens the row resource with one detail header and keeps its sidebar and return path', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = open => `<div class="w-nav-shell has-sidebar has-overview${open ? '' : ' overview-only'}" style="height:560px">
    <div class="w-nav-columns">
    <aside class="w-nav-sidebar">Accounts</aside>
    <section class="w-nav-overview">
      <div class="w-nav-pane-head"><div class="w-nav-pane-title-wrap">
      ${open ? '' : '<button class="w-sidebar-toggle" data-a="toggle_sidebar">Menu</button>'}
      <span class="w-nav-pane-title">Inbox</span></div></div>
      <div class="w-vlist" data-k="letters" data-opens-item="activate">
        <div class="w-list-item" data-resource="lease" data-k="row">
          <div class="w-list-row"><div class="w-row-main"><div class="w-row-title-line">
            <span class="w-row-title">Sam</span></div><div class="w-row-subtitle">Lease</div></div></div>
        </div>
      </div>
    </section>
    <main class="w-nav-main" ${open ? '' : 'data-empty="1"'}>${open ? `
      <header class="w-nav-head"><div class="w-nav-head-lead">
      <button class="w-sidebar-toggle" data-a="toggle_sidebar">Menu</button>
      <button class="w-list-back">Back</button><h1 class="w-nav-title">Inbox</h1></div></header>
      <div class="w-nav-content"><div class="w-nav-shell" data-record="lease">
      <div class="w-nav-columns"><main class="w-nav-main">
      <header class="w-nav-head"><div class="w-nav-head-lead"><button data-a="back">Back</button>
      <h1 class="w-nav-title">Lease</h1></div></header>
      <div class="w-nav-content">Letter</div></main></div></div></div>` : ''}</main>
    </div></div>`;
  const tab = await fixture(t, `
    export default function init(){}
    window.actions=[];
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body(false))}})}
    export function web_act(h,cmd){
      const c=JSON.parse(cmd);
      window.actions.push(c);
      return JSON.stringify({ok:true,body:c.event==='activate' ? ${JSON.stringify(body(true))} : ${JSON.stringify(body(false))}});
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1200,height:720,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    document.body.style.width='390px';
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,appDir:'apps/tl/mail',
      appId:'so.tilo.mail',client:{onChanges(){return ()=>{};}},onReady}));
    const find=selector=>document.querySelector(selector);
    find('.w-row-subtitle').click();
    const back=find('[data-a="back"]');
    const read=!find('section').offsetWidth && document.activeElement===back && back.offsetWidth>0;
    document.body.style.width='1050px';
    const split=find('section').offsetWidth>0 && document.querySelectorAll('header').length===1 &&
      !!find('.w-open-item[aria-current]') && !!find('section .w-sidebar-toggle');
    find('section .w-sidebar-toggle').click();
    const collapsed=!find('aside').offsetWidth;
    document.body.style.width='390px';
    back.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
    const restored=document.activeElement===find('.w-open-item') && !find('main').offsetWidth;
    pane.dispose();
    return {read,split,collapsed,restored,actions};
  })()`);
  assert.deepEqual(result,{read:true,split:true,collapsed:true,restored:true,
    actions:[{kind:'fire',key:'letters',event:'activate',row:'row'},{kind:'back'}]});
});

test('a pushed project shows one list, opens a task and returns focus to its overview row', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const title = 'Give notice to the electricity company';
  const rows = key => `<div class="w-vlist" data-k="${key}" data-opens-item>
    <div class="w-list-item" data-k="row" data-resource="task"><div class="w-list-row">
      <label class="w-row-check-target" data-stop-prop><input type="checkbox" class="w-row-check"></label>
      <div class="w-row-main"><div class="w-row-title-line"><span class="w-row-title">${title}</span></div></div>
      <span class="w-row-meta">Overdue since Jul 4</span><span class="w-row-icon">⚑</span>
      <span class="w-row-val">#8 · In progress</span>
    </div></div></div>`;
  const body = page => `<div class="w-nav-shell has-sidebar has-overview" style="height:520px">
    <div class="w-nav-columns"><aside class="w-nav-sidebar"></aside>
    <section class="w-nav-overview">
      <div class="w-nav-pane-head"><div class="w-nav-pane-title-wrap"><span class="w-nav-pane-title">Move flat</span></div></div>
      ${rows('overview')}
    </section>
    <main class="w-nav-main" ${page ? '' : 'data-empty="1"'}>${page ? `
      <header class="w-nav-head"><div class="w-nav-head-lead"><button class="w-sidebar-toggle" data-a="toggle_sidebar">Menu</button>
      <button class="w-list-back">Back</button><h1 class="w-nav-title">Move flat</h1></div></header>
      <div class="w-nav-content"><div class="w-nav-shell" data-record="${page}"><div class="w-nav-columns"><main class="w-nav-main">
        <header class="w-nav-head"><div class="w-nav-head-lead"><button data-a="back">Back</button>
        <h1 class="w-nav-title">${page==='task'?title:'Move flat'}</h1></div>
        ${page==='project' ? '<div class="w-nav-actions"><details class="w-overflow-menu"><summary>More</summary><div class="w-menu-popup"><div class="w-view-tabs w-seg-group"><button class="w-seg">Board</button></div><button>Rename</button></div></details></div>' : ''}
        </header>
        ${page==='task' ? `<div class="w-nav-content"><textarea class="w-input title">${title}</textarea></div>`
          : `<div class="w-nav-content" data-kind="list"><div class="w-docked"><div class="w-docked-content">${rows('project')}</div></div></div>`}
      </main></div></div></div>` : ''}</main></div></div>`;
  const tab = await fixture(t, `
    export default function init() {}
    window.calls=[];
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body('project'))}})}
    export function web_act(_,raw){
      const c=JSON.parse(raw);
      calls.push(c);
      return JSON.stringify({ok:true,body:c.event==='activate' ? ${JSON.stringify(body('task'))} : ${JSON.stringify(body(''))}});
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1280,height:720,deviceScaleFactor:1,mobile:false});
  const calls = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){}},onReady}));
    const visible = sel => [...document.querySelectorAll(sel)].filter(el=>el.offsetWidth);
    const box = sel => visible(sel)[0].getBoundingClientRect();
    for (const width of [1120,390,320]) {
      document.body.style.width=width+'px';
      if (visible('.w-open-item').length!==1 || !visible('.w-view-tabs button').length ||
          !visible('.w-sidebar-toggle').length || visible('header').length!==1) throw Error('Lost project at '+width);
      if (width>390) continue;
      const task=visible('.w-open-item')[0];
      if (task.scrollWidth>task.clientWidth || box('.w-row-meta').top<box('.w-open-item').bottom ||
          box('.w-row-val').right>width || box('.w-row-check-target').width<44) throw Error('Crowded row at '+width);
    }
    visible('.w-row-meta')[0].click();
    const back=visible('[data-a="back"]')[0];
    if (!back || back!==document.activeElement || !visible('textarea').length ||
        back.getAttribute('aria-label')!=='Move flat' || visible('.w-nav-title').length) throw Error('Lost task');
    back.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
    if (document.activeElement!==visible('section .w-open-item')[0]) throw Error('Lost overview focus');
    pane.dispose();
    return window.calls;
  })()`);
  assert.deepEqual(calls,[{kind:'fire',key:'project',event:'activate',row:'row'},{kind:'back'}]);
});

test('an overview opens its own row in a narrow pane and restores focus on Back', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = active => `<div class="w-nav-shell has-overview${active ? '' : ' overview-only'}" style="height:500px">
    <div class="w-nav-columns">
      <section class="w-nav-overview"><div class="w-vlist" data-k="tasks" data-opens-item ${active ? 'data-open-item="book"' : ''}>
        <h3 class="w-list-group-head"><time datetime="2026-06-30">Tuesday</time></h3>
        <div class="w-list-item" data-resource="book" data-k="row">
          <div class="w-list-row"><input type="checkbox" data-a="fire" data-stop-prop="true" data-ev="check" data-k="check">
            <div class="w-row-main"><div class="w-row-title-line"><span class="w-row-title">Return books</span></div></div>
          </div>
        </div>
      </div></section>
      <main class="w-nav-main" ${active ? '' : 'data-empty="1"'}>${active ? '<header class="w-nav-head"><div class="w-nav-head-lead"><button class="w-btn w-list-back">Inbox</button></div></header><div class="w-nav-content">Task</div>' : ''}</main>
    </div></div>`;
  const tab = await fixture(t, `
    export default function init(){}
    window.actions=[];
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body(false))}})}
    export function web_act(h,cmd){
      const c=JSON.parse(cmd);
      window.actions.push([c.key,c.event,c.row ?? null]);
      return JSON.stringify({ok:true,body:c.event==='opened' ? ${JSON.stringify(body(true))} : ${JSON.stringify(body(false))}});
    }
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1200,height:720,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    document.body.style.width='320px';
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,appDir:'apps/tl/tasks',
      appId:'so.tilo.tasks',client:{onChanges(){return ()=>{};}},onReady}));
    const find=selector=>document.querySelector(selector);
    find('input').click();
    find('.w-open-item').click();
    const pushed=!find('section').offsetWidth && document.activeElement===find('.w-list-back');
    document.body.style.width='1060px';
    const split=find('section').offsetWidth>0 && find('main').offsetWidth>0 && !find('.w-list-back').offsetWidth;
    document.body.style.width='320px';
    find('.w-list-back').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
    const restored=document.activeElement===find('.w-open-item') && !find('main').offsetWidth;
    return {pushed,split,restored,actions};
  })()`);
  assert.deepEqual(result,{pushed:true,split:true,restored:true,
    actions:[['check','check',null],['tasks','opened','row'],['tasks','closed',null]]});
});

test('a dialog keeps key entry reachable above the keyboard and returns to the chosen row', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    let editing = false, visits = 0;
    function view() {
      const choices = ['One','Two','Three','Four','Five','Six'];
      if (visits) choices.unshift('New');
      const rows = choices.map(name => '<div class="w-list-row interactive" role="button" tabindex="0" ' +
        'data-ev="activate" data-k="' + name + '" data-record="' + (visits > 1 ? 'changed' : 'original') + '">' +
        name + '</div>').join('');
      const form = '<h3 style="margin:0">Five</h3><div class="w-secret w-input-hint">' +
        '<input class="w-input" type="password" autofocus data-k="secret"></div>' +
        '<button class="w-btn primary" data-fill disabled>Use this key</button>' +
        '<button class="w-btn plain" data-fill data-ev="press" data-k="back">Choose another way</button>';
      return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},body:
        '<div class="w-modal-backdrop"><div class="w-modal" data-k="panel" role="dialog">' +
        '<h2 class="w-modal-title">Connect</h2><div class="w-modal-body">' +
        '<div class="w-swapped" data-k="steps" data-swap="' + (editing ? 'key' : 'providers') + '">' +
        '<div class="w-col">' + (editing ? form : rows) + '</div></div></div>' +
        '<div class="w-modal-actions"><button class="w-btn secondary">Close</button></div></div></div>'});
    }
    export function web_open_app() { return view(); }
    export function web_act(_, raw) {
      editing = JSON.parse(raw).key === 'Five';
      if (!editing) visits++;
      return view();
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:740,height:220,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/assistant',appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    window.openStep = key => pane.surface.querySelector('[data-k="' + key + '"]').click();
    window.visible = el => {
      const bounds = el.getBoundingClientRect(), body = el.closest('.w-modal-body').getBoundingClientRect();
      return bounds.height >= 44 && bounds.top >= body.top && bounds.bottom <= body.bottom;
    };
    openStep('Five');
  })()`);
  assert.equal(await tab.evaluate('document.activeElement.type'), 'password');
  assert.equal(await tab.evaluate("[...document.querySelectorAll('.w-modal-body input,.w-modal-body button')].every(visible)"), true);
  await tab.evaluate("openStep('back')");
  assert.equal(await tab.evaluate("document.activeElement.dataset.k"), 'Five');
  assert.equal(await tab.evaluate("visible(document.activeElement)"), true);
  // The same widget key can now refer to a different resource.
  await tab.evaluate("openStep('Five'); openStep('back')");
  assert.equal(await tab.evaluate("document.activeElement.className"), 'w-modal-title');
  assert.equal(await tab.evaluate("document.querySelector('.w-modal-body').scrollTop"), 0);
});

test('banner stacks respect their corner, motion settings and gaps between cards', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, 'export default function init() {}');
  await tab.evaluate(`(()=>{
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)} +
      '*{box-sizing:border-box}.w-col{display:flex;flex-direction:column;gap:10px}';
    document.body.innerHTML='<div class="w-layer" style="height:340px"><main></main></div>';
  })()`);
  for (const reduce of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:reduce?'reduce':'no-preference'}]});
    for (const compact of [false,true]) {
      const pose = await tab.evaluate(`(async()=>{
        const layer=document.querySelector('.w-layer'), compact=${compact};
        layer.style.width=compact?'390px':'720px';
        layer.querySelector(':scope > .w-col')?.remove();
        const panel='<div class="w-panel" style="height:68px;--panel-width:360px" '+(compact?'data-fill':'data-sized')+'>Message</div>';
        const slot=document.createElement('div');
        slot.className='w-col';
        slot.dataset.at=compact?'top':'top_trailing';
        if (!compact) slot.style.padding='10px';
        slot.innerHTML='<div class="w-col">'+panel+panel+'</div>';
        layer.append(slot);
        const first=slot.querySelector('.w-panel');
        const motion=first.getAnimations().filter(a=>a.transitionProperty==='translate');
        await Promise.all(motion.map(a=>a.finished));
        const box=first.getBoundingClientRect(), band=layer.getBoundingClientRect();
        return [box.width,box.top-band.top,band.right-box.right,motion.length,
          document.elementFromPoint(box.left+20,box.top+20)===first,
          document.elementFromPoint(box.left+20,box.bottom+5)===layer.firstElementChild];
      })()`);
      assert.deepEqual(pose,[compact?366:360,compact?12:10,compact?12:10,reduce?0:1,true,true]);
    }
  }
});

test('a utility panel opens above its trigger and dismisses without touching the window underneath', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    let open = false;
    function page() {
      const panel = '<div class="w-row" style="align-items:flex-end;justify-content:flex-end;padding:10px;width:100%">' +
        '<div class="w-panel" data-k="settings" data-panel-dismiss data-sized data-fill="1" style="--panel-width:360px" aria-label="Settings">' +
        '<div class="w-panel-head"><button>Sound</button></div>' +
        '<div class="w-panel-body"><div style="height:940px;flex:none">Devices</div></div></div></div>';
      return JSON.stringify({ok:true,handle:1,body:'<div class="w-root"><div class="w-layer" style="width:720px;height:480px">' +
        '<main><button data-ev="press" data-k="note">Note</button></main>' + (open ? panel : '') +
        '</div><button data-ev="press" data-k="tray">Volume</button></div>'});
    }
    export function web_open_app() { return page(); }
    export function web_act(_,raw) {
      const {key,event}=JSON.parse(raw);
      window.calls.push([key,event]);
      open=key==='tray';
      return page();
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    window.calls=[];
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)} +
      '.w-layer{position:relative}.w-row{box-sizing:border-box}.w-layer>.w-row{position:absolute}.w-panel{box-sizing:border-box}';
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,
      appDir:'apps/tl/shell',appId:'so.tilo.shell',client:{onChanges(){return ()=>{}}},onReady}));
    window.tray=pane.surface.querySelector('[data-k="tray"]');
    window.note=pane.surface.querySelector('[data-k="note"]');
  })()`);
  for (const reduce of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:reduce?'reduce':'no-preference'}]});
    const pose=await tab.evaluate(`(async()=>{
      tray.focus();tray.click();
      const panel=pane.surface.querySelector('.w-panel');
      const motion=panel.getAnimations().filter(a=>a.transitionProperty==='translate');
      await Promise.all(motion.map(a=>a.finished));
      const box=panel.getBoundingClientRect(), band=panel.closest('.w-layer').getBoundingClientRect();
      const body=panel.querySelector('.w-panel-body');
      body.scrollTop=120;
      return [box.width,band.bottom-box.bottom,band.right-box.right,body.scrollTop,motion.length,
        document.activeElement===panel,note.closest('main').inert];
    })()`);
    assert.deepEqual(pose,[360,10,10,120,reduce?0:1,true,true]);
    await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
    assert.equal(await tab.evaluate('document.activeElement.textContent'),'Sound');
    if (reduce) {
      await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
    } else {
      for (const type of ['mousePressed','mouseReleased']) {
        await tab.send('Input.dispatchMouseEvent',{type,x:28,y:24,button:'left',clickCount:1});
      }
    }
    assert.deepEqual(await tab.evaluate('[calls.at(-1),document.activeElement===tray,!note.closest("main").inert]'),
      [['settings','dismiss'],true,true]);
  }
  await tab.evaluate('pane.dispose()');
});

test('a modal takes Tab in both directions and returns focus to its own opener', async t => {
  const main = '<main><button data-k="help" data-ev="press">Keyboard shortcuts</button>' +
    '<button data-k="sync" data-ev="press">Sync calendars</button>' +
    '<button data-k="rename" data-ev="press">Rename</button></main>';
  const tab = await fixture(t, `
    export default function init() {}
    let open = '', revision = 0;
    function page() {
      const title = open === 'help' ? 'Keyboard shortcuts' : 'Rename';
      const content = open === 'help' ? '<div class="w-key-hints"><kbd>M</kbd> Month view</div>' :
        '<input autofocus value="Harbor"><button hidden>Hidden</button><button disabled>Disabled</button>';
      const dialog = '<div class="w-modal-backdrop"><div class="w-modal" role="dialog" aria-modal="true" data-k="' +
        open + '-panel" aria-label="' + title + '"><h2>' + title + '</h2>' + content +
        '<div class="w-modal-actions"><button data-ev="act_secondary" data-k="' + open +
        '-panel" class="w-btn secondary">Close</button><button tabindex="-1">Other</button></div></div></div>';
      return JSON.stringify({ok:true,handle:1,body:'<div class="w-root" data-rev="' + revision + '">' +
        ${JSON.stringify(main)} + (open ? dialog : '') + '</div>'});
    }
    export function web_open_app() { return page(); }
    export function web_set_locale() { revision++; return page(); }
    export function web_act(_, raw) {
      const {key,event} = JSON.parse(raw);
      window.calls.push([key,event]);
      if (event === 'press' && (key === 'help' || key === 'rename')) open = key;
      else if (event === 'act_secondary' && key === open + '-panel') open = '';
      return page();
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.calls = [];
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/calendar', appId:'so.tilo.calendar', client:{onChanges(){return ()=>{};}}, onReady}));
    window.openPanel = key => {
      const button = pane.surface.querySelector('button[data-k="' + key + '"]');
      button.focus();
      button.click();
    };
    openPanel('help');
  })()`);
  const key = (key, modifiers = 0) => tab.send('Input.dispatchKeyEvent', {
    type:'rawKeyDown', key, code:key, modifiers, windowsVirtualKeyCode:key === 'Tab' ? 9 : 27,
  });
  const focus = () => tab.evaluate('document.activeElement.dataset.k');
  assert.equal(await focus(), 'help-panel');
  await key('Tab');
  assert.equal(await focus(), 'help-panel');
  await key('Tab', 8);
  assert.equal(await focus(), 'help-panel');
  await key('Escape');
  assert.equal(await focus(), 'help');
  await tab.evaluate("openPanel('rename')");
  assert.equal(await tab.evaluate('document.activeElement.tagName'), 'INPUT');
  await tab.evaluate("document.activeElement.setSelectionRange(1,4); pane.setLocale('en')");
  assert.deepEqual(await tab.evaluate('[document.activeElement.selectionStart, document.activeElement.selectionEnd]'), [1,4]);
  await key('Tab', 8);
  assert.equal(await focus(), 'rename-panel');
  await key('Tab');
  assert.equal(await tab.evaluate('document.activeElement.tagName'), 'INPUT');
  await tab.evaluate("pane.surface.querySelector('.w-modal-actions .secondary').click()");
  assert.equal(await focus(), 'rename');
  assert.deepEqual(await tab.evaluate('window.calls'), [
    ['help','press'], ['help-panel','act_secondary'], ['rename','press'], ['rename-panel','act_secondary'],
  ]);
  await tab.evaluate('pane.dispose()');
});

test('stacked dialogs preserve existing inert state and never return to a repurposed opener', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let depth = 0, replaced = false;
    function page() {
      const dialog = (key, content) => '<div class="w-modal-backdrop"><div class="w-modal" role="dialog" aria-modal="true" data-k="' + key + '">' +
        content + '<div class="w-modal-actions"><button data-k="' + key + '" class="secondary" data-ev="act_secondary">Close</button></div></div></div>';
      return JSON.stringify({ok:true,handle:1,body:'<div class="w-root"><aside inert><button>Inactive</button></aside>' +
        '<main><button data-k="start" data-ev="press" data-val="' + (replaced ? 'other' : 'details') + '">' +
        (replaced ? 'Other' : 'Details') + '</button>' +
        '<details class="w-overflow-menu"><summary data-k="summary">Options</summary>' +
        '<button data-k="shortcuts" data-ev="press">Shortcuts</button></details></main>' +
        (depth ? dialog('outer', '<button data-k="more" data-ev="press">More</button>') : '') +
        (depth === 2 ? dialog('inner', '<button disabled>Disabled</button><button hidden>Hidden</button>') : '') + '</div>'});
    }
    export function web_open_app() { return page(); }
    export function web_set_locale() { replaced = true; return page(); }
    export function web_act(_, raw) {
      const {key,event} = JSON.parse(raw);
      window.calls.push(key);
      if (event === 'press') depth++;
      if (event === 'act_secondary') depth--;
      return page();
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.calls = [];
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/calendar', appId:'so.tilo.calendar', client:{onChanges(){return ()=>{};}}, onReady}));
    window.choose = key => {
      const el = pane.surface.querySelector('button[data-k="' + key + '"]');
      el.focus();
      el.click();
    };
    choose('start');
    choose('more');
  })()`);
  const escape = () => tab.send('Input.dispatchKeyEvent', {
    type:'rawKeyDown', key:'Escape', code:'Escape', windowsVirtualKeyCode:27,
  });
  const state = () => tab.evaluate(`[document.activeElement.dataset.k ?? '', pane.surface.querySelector('main').inert,
    pane.surface.querySelector('aside').inert, pane.surface.querySelectorAll('.w-modal').length]`);
  assert.deepEqual(await state(), ['inner',true,true,2]);
  await escape();
  assert.deepEqual(await state(), ['more',true,true,1]);
  await escape();
  assert.deepEqual(await state(), ['start',false,true,0]);
  await tab.evaluate("pane.surface.querySelector('summary').click(); choose('shortcuts')");
  await escape();
  assert.deepEqual(await state(), ['summary',false,true,0]);
  await tab.evaluate("choose('start'); pane.setLocale('en')");
  await escape();
  assert.deepEqual(await state(), ['',false,true,0]);
  assert.deepEqual(await tab.evaluate('calls'), ['start','more','inner','outer','shortcuts','outer','start','outer']);
  await tab.evaluate('pane.dispose()');
});

test('only the visible focused sidebar destination follows a shrinking scroll pane', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return web_set_reading(1, 'view', 'week'); }
    export function web_set_reading(_, id, key) {
      return JSON.stringify({ok:true, handle:1, body:
        '<aside class="w-nav-sidebar"><div class="w-scroll" style="height:420px;overflow:auto">' +
        '<div style="height:300px"></div><button class="w-nav-item" data-nav-key="' + key + '">View</button>' +
        '<div style="height:600px"></div></div></aside>'});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
    window.start = async () => {
      window.page?.dispose();
      window.selected = true;
      window.retired = new AbortController();
      const peer = {workspace:'studio',userPublicKey:'reader',actions:{retired:retired.signal},
        resourceScope:{workspace:'studio',origin:location.origin,hostDevice:'desk'}};
      const client = {peer, workspace:peer.workspace, onChanges(){}, async read(){return null;}};
      await new Promise(onReady => window.page = mountTilolangApp({container:document.body,
        appDir:'apps/tl/calendar',appId:'so.tilo.calendar',client,windowBar:{selected:()=>window.selected},onReady}));
      window.pane = page.surface.querySelector('.w-scroll');
      window.item = pane.querySelector('button');
      item.focus();
      await paint();
      return document.activeElement === item && !pane.scrollTop &&
        item.getBoundingClientRect().bottom <= pane.getBoundingClientRect().bottom;
    };
  })()`);
  for (const mode of ['visible', 'manual', 'blur', 'inactive', 'retired', 'replaced']) {
    assert.ok(await tab.evaluate('start()'), mode);
    if (mode === 'manual') await tab.evaluate('pane.scrollTop=400;paint()');
    if (mode === 'blur') assert.ok(await tab.evaluate('item.blur();document.activeElement===document.body'));
    if (mode === 'inactive') await tab.evaluate('window.selected=false');
    if (mode === 'retired') await tab.evaluate('retired.abort()');
    if (mode === 'replaced') {
      assert.ok(await tab.evaluate('page.setReading("view","month")'));
      assert.ok(await tab.evaluate('page.surface.querySelector("button").dataset.navKey==="month"'));
    }
    const result = await tab.evaluate(`(async () => {
      const focus = document.activeElement, before = pane.scrollTop;
      pane.style.height = '170px';
      await paint();
      const row = item.getBoundingClientRect(), box = pane.getBoundingClientRect();
      return [focus === document.activeElement, pane.scrollTop !== before,
        row.top >= box.top && row.bottom <= box.bottom, before];
    })()`);
    assert.deepEqual(result, [true, mode === 'visible', mode === 'visible', mode === 'manual' ? 400 : 0], mode);
  }
});

test('a narrow inspector uses its own sheet or trailing drawer without moving the file list', async t => {
  const {css,tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1024,height:720,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    await new Promise(onReady=>window.files=mountTilolangApp({container:document.body,appDir:'apps/tl/files',
      appId:'so.tilo.file-explorer',client:{onChanges(){}},onReady}));
    window.markup='<div class="w-nav-shell has-sidebar has-inspector" style="width:390px;height:600px">' +
      '<div class="w-drawer-backdrop" data-drawer-close="true"></div><div class="w-nav-columns">' +
      '<aside class="w-nav-sidebar"><button>Places</button></aside><main class="w-nav-main"><header class="w-nav-head">' +
      '<button class="w-btn w-inspector-toggle" data-a="toggle_inspector">Inspector</button></header>' +
      '<div class="w-scroll"><div style="height:1500px">Field notes</div></div></main>' +
      '<aside class="w-nav-inspector" data-placement="sheet"><div class="w-inspector-handle">' +
      '<button class="w-btn" data-drawer-close="true">Close</button></div><button>Open</button></aside></div></div>';
    files.setReading('thread',markup);
    window.shell=files.surface.querySelector('.w-nav-shell');
    window.toggle=shell.querySelector('.w-inspector-toggle');
    window.panel=shell.querySelector('.w-nav-inspector');
    window.list=shell.querySelector('.w-scroll');
    list.scrollTop=350;
    window.settle=()=>Promise.all(shell.getAnimations({subtree:true}).map(a=>a.finished));
  })()`);
  for (const [placement,rtl,reduced] of [['sheet',false,false],['drawer',true,true],['drawer',false,true]]) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion', value:reduced?'reduce':'no-preference'}]});
    const result=await tab.evaluate(`(async()=>{
      panel.dataset.placement='${placement}';
      shell.dir='${rtl?'rtl':'ltr'}';
      await settle();
      toggle.click();
      const moving=panel.getAnimations().some(a=>a.transitionProperty==='translate');
      await settle();
      const box=panel.getBoundingClientRect(), parent=shell.getBoundingClientRect();
      const edge=panel.dataset.placement==='sheet'?box.bottom===parent.bottom:
        (shell.dir==='rtl'?box.left===parent.left:box.right===parent.right);
      const focused=document.activeElement.textContent;
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab',shiftKey:true,bubbles:true,cancelable:true}));
      const wrapped=document.activeElement.textContent;
      const handle=panel.firstChild.getBoundingClientRect();
      return {moving,edge,focused,wrapped,x:handle.left+handle.width/2,y:handle.top+20};
    })()`);
    const {x,y,...state}=result;
    assert.deepEqual(state,{moving:!reduced,edge:true,focused:'Close',wrapped:'Open'});
    const swipe=async (type,n)=>tab.send('Input.dispatchTouchEvent',{type,touchPoints:type==='touchEnd'?[]:
      [{id:1,x:x+(placement==='sheet'?0:rtl?-n:n),y:y+(placement==='sheet'?n:0)}]});
    await swipe('touchStart',0);
    await swipe('touchMove',20);
    await swipe('touchMove',230);
    await swipe('touchEnd');
    await tab.waitFor("!shell.dataset.drawerOpen && document.activeElement===toggle",{timeout:3000});
    await tab.evaluate('settle()');
    assert.equal(await tab.evaluate('list.scrollTop'),350);
  }
  const opened=await tab.evaluate(`(()=>{
    window.requested=markup.replace('data-placement','data-inspector-requested data-placement')
      .replace('<button class="w-btn w-inspector-toggle"', '<div class="w-nav-actions"><button data-icon="panel-right">Hide panel</button></div><button class="w-btn w-inspector-toggle"');
    files.setReading('thread',requested);
    window.shell=files.surface.querySelector('.w-nav-shell');
    window.toggle=shell.querySelector('.w-inspector-toggle');
    window.panel=shell.querySelector('.w-nav-inspector');
    return [shell.dataset.drawerOpen,shell.querySelector('[data-icon]').offsetWidth];
  })()`);
  assert.deepEqual(opened,['inspector',0]);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  await tab.evaluate("files.setReading('thread',requested.replace('Field notes','New title'))");
  assert.ok(await tab.evaluate('!shell.dataset.drawerOpen && shell.isConnected'));
  await tab.evaluate("toggle.click();shell.style.width='980px'");
  await tab.waitFor("!shell.dataset.drawerOpen && getComputedStyle(panel).position!=='absolute'",{timeout:3000});
  assert.ok(await tab.evaluate('!toggle.offsetWidth && panel.offsetWidth > 0'));
  await tab.evaluate('files.dispose()');
});

test('a narrow pane opens its own sidebar, keeps focus inside and releases it on close', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = `<div class="w-nav-shell has-sidebar" style="width:390px;height:500px">
    <div class="w-drawer-backdrop" data-drawer-close="true"></div>
    <div class="w-nav-columns">
      <aside class="w-nav-sidebar"><button>Tasks</button><button class="w-nav-item selected">Chats</button></aside>
      <main class="w-nav-main"><button class="w-sidebar-toggle" data-a="toggle_sidebar">Open</button></main>
    </div></div>`;
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:1200,height:720,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    const style=document.createElement('style');
    style.textContent=${JSON.stringify(css)};
    document.head.append(style);
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    window.shell=document.querySelector('.w-nav-shell');
    window.toggle=shell.querySelector('.w-sidebar-toggle');
    window.panel=shell.querySelector('aside');
    window.settle=()=>Promise.all(shell.getAnimations({subtree:true}).map(a=>a.finished));
  })()`);
  for (const reduced of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:reduced?'reduce':'no-preference'}]});
    const result=await tab.evaluate(`(async()=>{
      const width=shell.querySelector('main').clientWidth;
      toggle.click();
      const moving=panel.getAnimations().some(a=>a.transitionProperty==='translate');
      await settle();
      const selected=document.activeElement.textContent;
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab',bubbles:true,cancelable:true}));
      const wrapped=document.activeElement.textContent;
      const fits=panel.getBoundingClientRect().width<=390 && shell.querySelector('main').clientWidth===width;
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
      await settle();
      return {moving,selected,wrapped,fits,closed:getComputedStyle(panel).visibility==='hidden',restored:document.activeElement===toggle};
    })()`);
    assert.deepEqual(result,{moving:!reduced,selected:'Chats',wrapped:'Tasks',fits:true,closed:true,restored:true});
  }
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.evaluate(`(()=>{
    const draft=document.createElement('textarea');
    draft.value='Finish this tomorrow';
    draft.setSelectionRange(7,11);
    shell.querySelector('main').append(draft);
    panel.innerHTML='<div class="w-nav-pane-body"><nav class="w-nav-list">'+
      '<button class="w-nav-item selected">Chats</button>'.repeat(24)+'</nav></div>';
    window.list=panel.firstChild;
    window.activations=0;
    panel.onclick=()=>activations++;
  })()`);
  for (const rtl of [false,true]) {
    const sign=rtl ? 1 : -1;
    const {x,y}=await tab.evaluate(`(async()=>{
      shell.dir='${rtl?'rtl':'ltr'}';
      list.scrollTop=0;
      toggle.click();
      await settle();
      const row=panel.querySelector('button').getBoundingClientRect();
      return {x:row.left+row.width*${rtl?0.2:0.8},y:row.top+20};
    })()`);
    const touch=(type,dx=0,dy=0)=>tab.send('Input.dispatchTouchEvent',{type,
      touchPoints:type==='touchStart'||type==='touchMove'?[{x:x+sign*dx,y:y+dy,id:1}]:[]});
    await touch('touchStart');
    await touch('touchMove',24);
    await touch('touchMove',90);
    await tab.waitFor(`Math.abs(panel.getBoundingClientRect().left -
      (shell.getBoundingClientRect().${rtl?'right - panel.getBoundingClientRect().width':'left'}) - ${90*sign}) < 2`);
    assert.ok(await tab.evaluate("Number(getComputedStyle(shell.firstElementChild).opacity) < 0.8"));
    await touch('touchMove',18);
    await touch('touchEnd');
    await tab.waitFor("shell.dataset.drawerOpen && !panel.style.translate");
    await touch('touchStart');
    await touch('touchMove',70);
    await touch('touchCancel');
    await tab.waitFor("shell.dataset.drawerOpen && !panel.style.translate");
    await touch('touchStart');
    await touch('touchMove',25);
    await touch('touchMove',170);
    await touch('touchEnd');
    await tab.waitFor("!shell.dataset.drawerOpen && document.activeElement===toggle");
    assert.deepEqual(await tab.evaluate(`(()=>{const draft=shell.querySelector('textarea');
      return [activations,draft.value,draft.selectionStart,draft.selectionEnd]})()`),[0,'Finish this tomorrow',7,11]);
  }
  await tab.evaluate("toggle.click()");
  const {x,y}=await tab.evaluate("list.getBoundingClientRect().toJSON()");
  for (const dy of [260,220,160,100]) await tab.send('Input.dispatchTouchEvent',{
    type:dy===260?'touchStart':'touchMove',touchPoints:[{x:x+80,y:y+dy,id:1}]});
  await tab.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
  await tab.waitFor("list.scrollTop>0 && shell.dataset.drawerOpen && !panel.style.translate");
  await tab.evaluate("shell.style.width='960px'");
  await tab.waitFor("!shell.dataset.drawerOpen && getComputedStyle(panel).position!=='absolute'");
  await tab.evaluate('pane.dispose()');
});

test('composer padding focuses its own draft without stealing tool clicks or losing selection', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const draft = '<textarea data-submit="1" class="w-input w-rich-input">Keep these words</textarea>';
    const tools = '<div class="w-row"><button id="model">Model</button><div class="w-spacer"></div><button>Effort</button></div>';
    app.setReading('thread','<div class="w-card"><div class="w-card-body">'+draft+'</div></div>' +
      '<div class="w-docked-foot"><div class="w-col" style="width:380px"><div class="w-row">'+draft+
      '<button class="w-btn icon-only">Send</button></div>'+tools+'</div></div>');
    window.field = document.querySelector('.w-docked-foot textarea');
    window.blurs = 0;
    field.onblur = () => blurs++;
  })()`);
  const click = async selector => {
    const point = await tab.evaluate(`(()=>{
      const box = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
      return {x:box.x+box.width/2, y:box.y+box.height/2};
    })()`);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent',{type,button:'left',clickCount:1,...point});
    }
  };
  assert.equal(await tab.evaluate("getComputedStyle(document.querySelector('.w-spacer')).cursor"),'text');
  await click('.w-spacer');
  assert.equal(await tab.evaluate('document.activeElement===field'),true);
  await tab.evaluate('field.setSelectionRange(5,10)');
  await click('.w-spacer');
  assert.deepEqual(await tab.evaluate('[blurs,field.selectionStart,field.selectionEnd]'),[0,5,10]);
  await click('#model');
  assert.equal(await tab.evaluate('document.activeElement.id'),'model');
  await tab.evaluate('field.readOnly=true');
  await click('.w-spacer');
  assert.equal(await tab.evaluate('document.activeElement===field'),false);
  await tab.evaluate('app.dispose()');
});

test('Send follows the local draft without moving the touch target or animating under reduced motion', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-docked-foot" style="--tilo-text:black;--tilo-raised:silver;--tilo-ground:white">' +
      '<div class="w-row"><textarea data-submit="1" class="w-input w-rich-input" placeholder="Ask"></textarea>' +
      '<button class="w-btn plain icon-only" data-icon="send"><svg class="tilo-glyph"></svg></button></div></div>';
    const field = document.querySelector('textarea'), send = document.querySelector('button');
    const face = () => getComputedStyle(send).backgroundColor;
    const idle = face(), box = send.getBoundingClientRect();
    field.focus();
    field.value = 'First question';
    const ready = face(), after = send.getBoundingClientRect();
    const stable = box.width >= 44 && box.height >= 44 && box.x === after.x && box.y === after.y;
    const still = !send.getAnimations({subtree:true}).length;
    field.value = '';
    return {stable, still, changed:ready !== idle, reset:face() === idle};
  })()`);
  assert.deepEqual(result, {stable:true, still:true, changed:true, reset:true});
});

test('draft choices clear the field and open from its edge as the available space changes', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:760, height:940, deviceScaleFactor:1, mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    await new Promise(onReady => window.app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant', client:{onChanges() {}}, onReady}));
    const options = ['Default','Low','Medium','High'].map(label =>
      '<div class="w-list-row interactive" tabindex="0" data-ev="activate"><div class="w-row-main">' +
      '<span class="w-row-title">' + label + '</span><span class="w-row-sub">Description</span></div></div>').join('');
    window.showPicker = (height, scale, open) => app.setReading('thread',
      '<main class="w-nav-main" style="flex:none;width:320px;height:' + height + 'px;transform-origin:top left;transform:scale(' + scale + ')">' +
      '<div class="w-docked" data-centre><div class="w-docked-content"><div class="w-col"><div class="w-col">' +
      '<div class="w-empty inline introduction"><div class="w-empty-icon"></div><div class="w-empty-title">Start here</div></div>' +
      '<div class="w-col"></div></div></div></div><div class="w-docked-foot"><div class="w-col">' +
      '<div class="w-row"><textarea class="w-input w-rich-input" data-submit rows="1">My draft</textarea></div>' +
      '<div class="w-row"><div class="w-menu-wrap' + (open?' open':'') + '"><button class="w-btn" data-a="menu_toggle">Effort</button>' +
      (open?'<div class="w-popover-body" data-side="above"><div class="w-col" style="gap:6px">' + options + '</div></div>':'') +
      '</div></div></div></div></div></main>');
  })()`);
  for (const reduced of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:reduced?'reduce':'no-preference'}]});
    for (const [height,scale,below] of [[515,1.2,false],[780,.75,true]]) {
      const result = await tab.evaluate(`(async()=>{
        showPicker(${height}, ${scale}, false);
        app.surface.getAnimations({subtree:true}).forEach(a => a.finish());
        const box = el => el.getBoundingClientRect();
        const button = () => app.surface.querySelector('.w-menu-wrap > button');
        const start = box(button()).top;
        showPicker(${height}, ${scale}, true);
        const panel = app.surface.querySelector('.w-popover-body');
        const field = app.surface.querySelector('textarea').closest('.w-col');
        const pane = app.surface.querySelector('main');
        const moves = panel.getAnimations();
        for (const a of moves) { a.pause(); a.currentTime = 0; }
        const first = box(panel);
        for (const a of moves) a.finish();
        const last = box(panel);
        const down = last.top > box(field).bottom;
        const enters = down ? first.top < last.top : first.bottom > last.bottom;
        const clear = down || last.bottom < box(field).top;
        const fits = last.top >= box(pane).top && last.bottom <= box(pane).bottom &&
          [...panel.querySelectorAll('.w-list-row')].every(row => row.offsetHeight >= 44 && box(row).bottom <= last.bottom);
        const stable = Math.abs(box(button()).top - start) < 1;
        pane.style.height = (${below} ? 515 : 740) + 'px';
        await new Promise(r => requestAnimationFrame(()=>requestAnimationFrame(r)));
        const switched = down ? box(panel).bottom < box(field).top : box(panel).top > box(field).bottom;
        return {down, clear, fits, stable, switched, enters, animated:moves.length > 0};
      })()`);
      assert.deepEqual(result, {down:below, clear:true, fits:true, stable:true, switched:true, enters:!reduced, animated:!reduced});
    }
  }
  await tab.evaluate('app.dispose()');
});

test('a long draft picker keeps the provider and keyboard choice visible above the phone keyboard', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await phoneKeyboard(tab);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant', client:{onChanges() {}}, onReady}));
    const provider = (name, selected) => '<div class="w-col"><div class="w-row">' + name + '</div>' +
      ['Core','Light','Long','Fast','Lite','Plus','Pro'].map(label =>
        '<div class="w-list-row interactive' + (selected === label ? ' selected' : '') + '" tabindex="0" data-ev="activate">' +
          '<span class="w-row-title">' + name + ' ' + label + '</span></div>').join('') + '</div>';
    app.setReading('thread','<main class="w-nav-main" style="flex:none;width:390px;height:620px">' +
      '<div class="w-docked"><div class="w-docked-content">Reply</div><div class="w-docked-foot"><div class="w-col">' +
      '<div class="w-row"><textarea class="w-input w-rich-input">My draft</textarea></div><div class="w-row">' +
      '<div class="w-menu-wrap open"><button class="w-btn" data-a="menu_toggle">East Plus</button>' +
      '<div class="w-popover-body" data-side="above"><div class="w-col"><div class="w-scroll">' +
      '<div class="w-col">' + provider('West') + provider('East','Plus') + '</div></div>' +
      '<hr class="w-rule"><div class="w-row"><button class="w-btn">Refresh</button></div>' +
      '</div></div></div></div></div></div></div></main>');
    await keyboard(780);
    const popup = app.surface.querySelector('.w-popover-body');
    const list = popup.querySelector('.w-scroll');
    const trigger = popup.parentElement.querySelector(':scope > button[data-a=menu_toggle]');
    const key = (key, options) => document.activeElement.dispatchEvent(
      new KeyboardEvent('keydown', {key,bubbles:true,cancelable:true,...options}));
    const visible = () => {
      const choice = document.activeElement;
      const heading = choice.parentElement.firstElementChild;
      const box = el => el.getBoundingClientRect();
      return box(heading).top >= box(list).top - 1 && box(heading).bottom <= box(choice).top + 1 &&
        box(choice).bottom <= box(list).bottom + 1 && box(popup).top >= visualViewport.offsetTop &&
        box(popup).bottom <= visualViewport.offsetTop + visualViewport.height;
    };
    const draft = app.surface.querySelector('.w-docked-foot > .w-col');
    const idle = getComputedStyle(draft).boxShadow;
    app.surface.querySelector('textarea').focus();
    if (getComputedStyle(draft).boxShadow === idle) throw Error('Composer focus did not move to the field');
    trigger.focus();
    key('ArrowDown');
    const selected = visible() && document.activeElement.textContent === 'East Plus' &&
      popup.getBoundingClientRect().bottom < draft.getBoundingClientRect().top;
    key('l');
    key('o');
    const jump = visible() && document.activeElement.textContent === 'West Long' &&
      getComputedStyle(draft).boxShadow === idle && parseFloat(getComputedStyle(document.activeElement).outlineOffset) < 0;
    const ignored = key('p',{ctrlKey:true}) && key('p',{isComposing:true}) && document.activeElement.textContent === 'West Long';
    await keyboard(330,300);
    const resized = visible();
    key('End');
    const end = visible() && document.activeElement.textContent === 'East Pro';
    await keyboard(330,310);
    const scrolled = visible();
    const unchanged = list.querySelector('.selected').textContent === 'East Plus' && app.surface.querySelector('textarea').value === 'My draft';
    app.dispose();
    return {selected,jump,ignored,resized,end,scrolled,unchanged};
  })()`);
  assert.deepEqual(result, {selected:true,jump:true,ignored:true,resized:true,end:true,scrolled:true,unchanged:true});
});

test('a draft picker opens at the chosen model and keeps its actions in reach', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:390, height:720, deviceScaleFactor:1, mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => app = mountTilolangApp({container:document.body, appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant', client:{onChanges() {}}, onReady}));
    const rows = Array.from({length:40}, (_, i) =>
      '<div tabindex="0" data-ev="activate" class="w-list-row interactive' + (i === 32 ? ' selected' : '') + '">Model ' + i + '</div>').join('');
    const body = '<main class="w-nav-main" style="width:320px;height:300px;flex:none"><div class="w-docked">' +
      '<div class="w-docked-content">Reply</div><div class="w-docked-foot"><div class="w-col">' +
      '<div class="w-row"><textarea class="w-input w-rich-input"></textarea></div><div class="w-row">' +
      '<div class="w-menu-wrap open"><button class="w-btn" data-a="menu_toggle">Model 32</button>' +
      '<div class="w-popover-body" data-side="above"><div class="w-col"><div class="w-scroll">' +
      '<div class="w-col">' + rows + '</div></div><hr class="w-rule"><div class="w-row" style="flex-wrap:wrap">' +
      '<button class="w-btn plain small">Refresh models</button><button class="w-btn plain small">Models &amp; API keys</button>' +
      '</div></div></div></div></div></div></div></div></main>';
    const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    app.setReading('thread', body);
    await frame();
    const popup = document.querySelector('.w-popover-body');
    const list = popup.querySelector('.w-scroll');
    const bounds = node => node.getBoundingClientRect();
    const current = bounds(list.querySelector('.selected'));
    const chosen = current.top >= bounds(list).top && current.bottom <= bounds(list).bottom;
    const reachable = () => popup.scrollHeight === popup.clientHeight && [...popup.querySelectorAll('button')].every(button => {
      const r = bounds(button);
      return r.height >= 44 && r.top >= bounds(list).bottom && r.bottom <= bounds(popup).bottom &&
        document.elementFromPoint(r.left + r.width/2, r.top + r.height/2)?.closest('button') === button;
    });
    const small = reachable();
    const pane = document.querySelector('.w-nav-main');
    const initial = bounds(popup).height;
    for (const height of [190,240,300]) {
      pane.style.height = height + 'px';
      await frame();
      if (bounds(popup).top < bounds(pane).top + 3 || bounds(popup).bottom > bounds(pane).bottom) {
        throw Error('Picker clipped on resize at ' + height);
      }
    }
    if (Math.abs(bounds(popup).height - initial) > 1 || !reachable()) throw Error('Catalogue stayed compressed');
    const trigger = popup.parentElement.querySelector('button[data-a=menu_toggle]');
    trigger.focus();
    const keys = ['ArrowDown', 'ArrowUp', 'End', 'ArrowDown', 'Home'].map(key => {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key, bubbles:true, cancelable:true}));
      return document.activeElement.textContent;
    });
    list.scrollTop = 0;
    document.querySelector('.w-nav-main').style.height = '560px';
    await frame();
    const held = list.scrollTop === 0 && reachable();
    app.dispose();
    return {chosen, small, held, keys};
  })()`);
  assert.deepEqual(result, {chosen:true, small:true, held:true,
    keys:['Model 32', 'Model 31', 'Model 39', 'Model 0', 'Model 0']});
});

test('long drafts and picker popovers fit a short Assistant split pane', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<main class="w-nav-main" style="width:320px;height:300px;flex:none">' +
      '<div class="w-docked"><div class="w-docked-content">Latest message</div>' +
      '<div class="w-docked-foot"><div class="w-col"><div class="w-row" style="align-items:center">' +
      '<textarea class="w-input w-rich-input" rows="1"></textarea>' +
      '<button class="w-btn primary icon-only" data-icon="square" aria-label="Stop"><svg class="tilo-glyph"></svg></button></div>' +
      '<div class="w-row" style="gap:6px;flex-wrap:wrap"><button class="w-btn icon-only small">+</button>' +
      ['local-'.repeat(12), 'Effort: Medium', 'Skills'].map(label =>
        '<div class="w-menu-wrap"><button class="w-btn secondary"><svg class="tilo-glyph" width="14" height="14"></svg><span>' +
        label + '</span></button></div>').join('') + '<div class="w-spacer"></div></div></div></div></div></main>';
    const field = document.querySelector('textarea');
    const bounds = el => el.getBoundingClientRect();
    const stop = field.parentElement.querySelector('[aria-label="Stop"]');
    const edge = bounds(stop).right;
    field.focus();
    field.value = 'A long draft '.repeat(120);
    stop.classList.replace('primary', 'secondary');
    stop.insertAdjacentHTML('beforebegin', '<button class="w-btn primary icon-only" aria-label="Send"></button>');
    const send = field.parentElement.querySelector('[aria-label="Send"]');
    const actions = bounds(stop).right === edge && bounds(send).right < bounds(stop).left &&
      bounds(field).right < bounds(send).left && [send, stop].every(button => {
        const r = bounds(button);
        return r.width >= 44 && r.height >= 44 &&
          document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2).closest('button') === button;
      });
    const pane = document.querySelector('.w-docked');
    const toolbar = pane.querySelector('.w-row + .w-row');
    const tools = [...toolbar.querySelectorAll('button')];
    const wrap = tools.at(-1).parentElement;
    wrap.classList.add('open');
    wrap.insertAdjacentHTML('beforeend', '<div class="w-popover-body" data-side="above"><div style="flex:none;height:480px">Options</div></div>');
    const popup = wrap.lastElementChild;
    const fits = () => bounds(popup).left >= bounds(pane).left && bounds(popup).right <= bounds(pane).right &&
      bounds(popup).top >= bounds(pane).top && bounds(popup).bottom <= bounds(toolbar).top;
    const compact = fits() && popup.scrollHeight > popup.clientHeight && pane.scrollWidth === pane.clientWidth;
    // Close the picker before reaching for the files it overlays.
    wrap.classList.remove('open');
    popup.remove();
    const queue = document.createElement('div');
    queue.className = 'w-scroll strip across';
    queue.innerHTML = '<div class="w-row">' + Array.from({length:8}, (_, index) =>
      '<span class="w-chip"><span>Project-' + 'long-name-'.repeat(12) + index +
      '.pdf</span><span class="w-chip-rm" role="button" tabindex="0">×</span></span>').join('') + '</div>';
    pane.lastElementChild.prepend(queue);
    const remove = [...queue.querySelectorAll('.w-chip-rm')];
    const fitsQueue = queue.scrollWidth > queue.clientWidth && pane.scrollWidth === pane.clientWidth &&
      remove.every(button => bounds(button).top === bounds(remove[0]).top && bounds(button).width >= 44);
    remove.at(-1).focus();
    const last = bounds(remove.at(-1));
    const reachable = queue.scrollLeft > 0 && last.right <= bounds(queue).right &&
      document.elementFromPoint(last.x + last.width/2, last.y + last.height/2) === remove.at(-1);
    field.focus();
    const readable = bounds(pane.firstElementChild).height >= 100 && field.scrollHeight > field.clientHeight;
    const touch = tools.every(tool => bounds(tool).height >= 44 && bounds(tool).top === bounds(toolbar).top);
    const bottom = bounds(field).bottom === bounds(field.parentElement.lastElementChild).bottom;
    wrap.classList.add('open');
    wrap.append(popup);
    const still = popup.getAnimations().length === 0;
    const model = tools[1].querySelector('span');
    const effort = tools[2].querySelector('span');
    const priority = bounds(model).width > 50 && bounds(effort).width <= 1 &&
      tools.every(tool => bounds(tool).width >= 44) && effort.textContent === 'Effort: Medium';
    pane.parentElement.style.width = '740px';
    pane.parentElement.style.height = '700px';
    return {compact, readable, touch, bottom, still, actions, fitsQueue, reachable, priority, wide:fits() && bounds(effort).width > 50, focused:document.activeElement === field};
  })()`);
  assert.deepEqual(result, {compact:true, readable:true, touch:true, bottom:true, still:true, actions:true, fitsQueue:true, reachable:true, priority:true, wide:true, focused:true});
});

test('the phone keyboard leaves room for answers, tools and expanded work without losing draft selection', async t => {
  const {tab, css} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const tool = name => '<div class="w-menu-wrap"><button class="w-btn plain" title="'+name+'">' +
      '<svg class="tilo-glyph"></svg><span>'+name+'</span></button></div>';
    document.body.innerHTML = '<main data-tl-app="so.tilo.assistant" class="w-nav-main" style="width:390px;height:275px;flex:none">' +
      '<div class="w-docked"><div class="w-conversation"><div class="w-docked-content">' +
      '<div class="w-vlist" data-page-column><div class="w-msg" data-agent>Friday works.' +
      '<div class="w-col"><details class="w-disclosure dense"><summary class="w-disclosure-header">14 steps</summary>' +
      '<div class="w-disclosure-body">Read the launch brief</div></details>' +
      '<div class="w-row"><span class="w-icon"></span><span class="role-caption fill">1 workspace change</span>' +
      '<button class="w-btn plain">Undo</button></div></div></div></div></div>' +
      '<div class="w-history-jump" data-show="unread"><button class="w-btn" data-jump="unread">Jump to unread</button></div></div>' +
      '<div class="w-docked-foot"><div class="w-col"><div class="w-row"><textarea class="w-input w-rich-input" rows="1"></textarea>' +
      '<button class="w-btn icon-only" aria-label="Send"><svg class="tilo-glyph"></svg></button></div><div class="w-row"><button class="w-btn icon-only">+</button>' +
      tool('Claude Sonnet 4') + tool('Effort: Default') + '<div class="w-spacer"></div></div></div></div></div></main>';
  })()`);
  for (const dir of ['ltr','rtl']) {
    const result = await tab.evaluate(`(() => {
      const main = document.querySelector('main');
      main.dir = '${dir}';
      main.style.width = '390px';
      main.style.height = '275px';
      const field = main.querySelector('textarea');
      field.value = 'Send the note to Mia';
      field.focus();
      field.setSelectionRange(5,13);
      const box = node => node.getBoundingClientRect();
      const steps = main.querySelector('details');
      const changes = main.querySelector('details + .w-row');
      const caption = changes.querySelector('.role-caption');
      const joined = box(changes).top < box(steps).bottom && box(steps).top < box(changes).bottom;
      steps.open = true;
      const expanded = box(changes).top >= box(steps).bottom;
      steps.open = false;
      const original = caption.textContent;
      caption.textContent = 'Änderungen am gemeinsamen Arbeitsbereich';
      const translated = box(changes).top >= box(steps).bottom && main.scrollWidth <= main.clientWidth;
      caption.textContent = original;
      main.style.width = '320px';
      const pane = main.querySelector('.w-docked-content');
      const tools = main.querySelector('.w-menu-wrap').parentElement;
      const compact = pane.clientHeight >= 135 && box(field).width >= 90 && box(tools).top < box(field).bottom;
      const touch = [...main.querySelectorAll('.w-docked-foot button')].every(button => {
        const r = box(button);
        return r.width >= 44 && r.height >= 44 &&
          document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)?.closest('button') === button;
      });
      const model = tools.querySelector('.w-menu-wrap');
      model.classList.add('open');
      model.insertAdjacentHTML('beforeend','<div class="w-popover-body" data-side="above"><div style="flex:none;height:480px">Models</div></div>');
      const menu = model.lastElementChild;
      const fits = box(menu).left >= box(main).left && box(menu).right <= box(main).right &&
        box(menu).top >= box(main).top && box(menu).bottom <= box(field).top && menu.clientWidth >= 250;
      menu.remove();
      model.classList.remove('open');
      main.style.height = '460px';
      const restored = box(tools).top >= box(field).bottom && box(model.querySelector("span")).width > 50;
      return {joined,expanded,translated,compact,touch,fits,restored,
        kept:document.activeElement === field && field.selectionStart === 5 && field.selectionEnd === 13};
    })()`);
    assert.deepEqual(result,{joined:true,expanded:true,translated:true,compact:true,touch:true,fits:true,restored:true,kept:true},dir);
  }
});

test('a landscape draft returns a line to the conversation without covering the picker or Send', async t => {
  const {tab, css} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<main class="w-nav-main" style="width:540px;height:300px;flex:none">' +
      '<div class="w-docked"><div class="w-docked-content">Latest reply</div>' +
      '<div class="w-docked-foot"><div class="w-col"><div class="w-row">' +
      '<textarea class="w-input w-rich-input" rows="1"></textarea>' +
      '<button class="w-btn primary icon-only">Send</button></div>' +
      '<div class="w-row" style="gap:6px;flex-wrap:wrap"><button class="w-btn icon-only">+</button>' +
      ['Provider-'.repeat(14),'Effort: Default'].map(label =>
        '<div class="w-menu-wrap"><button class="w-btn secondary"><span>'+label+'</span></button></div>').join('') +
      '<div class="w-spacer"></div></div></div></div></div></main>';
  })()`);
  for (const dir of ['ltr','rtl']) {
    const result = await tab.evaluate(`(() => {
      const main = document.querySelector('main');
      main.dir = '${dir}';
      main.style.width = '540px';
      const field = main.querySelector('textarea');
      const tools = main.querySelector('.w-row + .w-row');
      const box = el => el.getBoundingClientRect();
      field.value = '';
      field.focus();
      const reply = main.querySelector('.w-docked-content');
      const room = box(reply).height;
      const compact = box(field).width >= 150 && box(field).bottom <= box(tools).bottom + 1 &&
        box(field).bottom > box(tools).top && room >= 225;
      // A software keyboard can leave less than one control row of
      // spare height. Keep two complete lines at the caret, including
      // both insets, without giving those two lines their own scrollbar.
      main.style.height = '260px';
      field.value = 'First line\\nSecond line';
      const second = field.clientHeight;
      const fitsTwo = field.scrollHeight === second;
      field.value += '\\nThird line';
      field.scrollTop = field.scrollHeight;
      const style = getComputedStyle(field);
      const textHeight = field.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      const wholeLines = fitsTwo && field.scrollTop > 0 && field.clientHeight === second &&
        Math.abs(textHeight - 2 * parseFloat(style.lineHeight)) <= 1 && box(reply).height >= 170;
      main.style.height = '300px';
      field.value = 'More lines '.repeat(90);
      field.setSelectionRange(4, 8);
      const menu = tools.querySelector('.w-menu-wrap');
      menu.classList.add('open');
      menu.insertAdjacentHTML('beforeend', '<div class="w-popover-body" data-side="above"><div style="flex:none;height:600px">Choices</div></div>');
      const popup = menu.lastElementChild;
      const fits = box(popup).top >= box(main).top && box(popup).bottom <= box(field).top &&
        box(popup).left >= box(main).left && box(popup).right <= box(main).right &&
        popup.scrollHeight > popup.clientHeight;
      popup.remove();
      menu.classList.remove('open');
      const reachable = [...main.querySelectorAll('button')].every(button => {
        const r = box(button);
        return r.width >= 44 && r.height >= 44 &&
          document.elementFromPoint(r.x + r.width/2, r.y + r.height/2)?.closest('button') === button;
      });
      main.style.width = '360px';
      const narrow = box(tools).top >= box(field).bottom && main.scrollWidth === main.clientWidth;
      main.style.width = '320px';
      const labels = [...tools.querySelectorAll('.w-menu-wrap span')];
      labels[0].textContent = 'Claude Sonnet 4';
      for (const label of labels) label.insertAdjacentHTML('beforebegin', '<svg class="tilo-glyph" width="14" height="14"></svg>');
      tools.querySelector('.tilo-glyph').setAttribute('fill', 'currentColor');
      const legible = labels.every(label => label.scrollWidth <= label.clientWidth &&
        box(label.parentElement).height >= 44 && box(label).width > 50);
      const picker = labels[1].parentElement;
      picker.classList.add('icon-only');
      labels[1].remove();
      const touchPicker = box(picker).width >= 44 && box(picker).height >= 44 &&
        box(picker).top === box(labels[0].parentElement).top && tools.scrollWidth <= tools.clientWidth;
      picker.append(labels[1]);
      picker.classList.remove('icon-only');
      for (const icon of tools.querySelectorAll(".tilo-glyph")) icon.remove();
      labels[0].textContent = 'Provider-'.repeat(14);
      return {compact, wholeLines, fits, reachable, narrow, legible, touchPicker, kept:document.activeElement === field && field.selectionEnd === 8};
    })()`);
    assert.deepEqual(result, {compact:true, wholeLines:true, fits:true, reachable:true, narrow:true, legible:true, touchPicker:true, kept:true}, dir);
  }
});

test('a shorter Assistant pane keeps suggested actions above the focused composer', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-docked" style="width:600px;height:580px">' +
      '<div class="w-docked-content"><div class="w-col" style="align-items:center;padding:16px;gap:14px">' +
      '<div class="w-empty inline"><div class="w-empty-icon"></div><div class="w-empty-title">Welcome</div>' +
      '<div class="w-empty-msg">Choose a suggestion or start typing.</div></div>' +
      '<div class="w-col" style="width:100%;max-width:28rem;gap:6px">' +
      ['Plan my day', 'Draft a note', 'Catch me up', 'Summarize mail'].map(label =>
        '<button class="w-btn plain" data-fill>' + label + '</button>').join('') +
      '</div></div></div><div class="w-docked-foot"><textarea></textarea></div></div>';
    const pane = document.querySelector('.w-docked');
    const input = pane.querySelector('textarea');
    const actions = [...pane.querySelectorAll('button')];
    const single = actions[1].offsetTop > actions[0].offsetTop;
    pane.style.width = '790px';
    const paired = actions[0].offsetTop === actions[1].offsetTop &&
      actions[2].offsetTop > actions[0].offsetTop && actions[2].offsetLeft === actions[0].offsetLeft;
    pane.style.width = '600px';
    input.focus();
    pane.style.height = '250px';
    const bounds = pane.firstElementChild.getBoundingClientRect();
    const visible = actions.every(action => {
      const r = action.getBoundingClientRect();
      return r.top >= bounds.top && r.bottom <= bounds.bottom && r.height >= 44;
    });
    return {single, paired, visible, focused: document.activeElement === input};
  })()`);
  assert.deepEqual(result, {single:true, paired:true, visible:true, focused:true});
});

test('short touch panes keep wrapped Assistant starters clear of the draft in both orientations', async t => {
  const {css, tab} = await assistantReadingFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const prompts = ['Review ' + 'the release plan and installation notes '.repeat(6), 'Write a note with my ideas for this week',
      'What changed in the workspace lately?', 'Summarize my unread mail and messages'];
    document.body.innerHTML = '<main data-tl-app="so.tilo.assistant" class="w-nav-main" style="flex:none"><div class="w-docked">' +
      '<div class="w-docked-content"><div class="w-col"><div class="w-col" style="flex:1;gap:16px;padding:16px">' +
      '<div class="w-empty inline"><div class="w-empty-title">What can I do for you?</div></div>' +
      '<div class="w-col" style="gap:10px">' + prompts.map((label, i) =>
        '<button class="w-btn ' + (i ? 'plain' : 'secondary') + '" data-fill>' +
          '<svg class="tilo-glyph"></svg><span>' + label + '</span></button>'
      ).join('') + '</div></div></div></div>' +
      '<div class="w-docked-foot" style="height:134px"><textarea class="w-input w-rich-input"></textarea></div></div></main>';
    const main = document.querySelector('main'), field = main.querySelector('textarea');
    main.style.setProperty('--tilo-accent', '#4671dc');
    main.style.setProperty('--tilo-accent-ink', '#81a8ff');
    field.focus();
    return [[320,411],[568,271]].map(([width,height]) => {
      main.style.width = width + 'px';
      main.style.height = height + 'px';
      const pane = main.querySelector('.w-docked-content');
      const [review, prompt] = main.querySelectorAll('button');
      const ink = 'rgb(129, 168, 255)';
      return getComputedStyle(review.querySelector('svg')).color === ink &&
        getComputedStyle(review, '::after').color === ink &&
        getComputedStyle(review, '::after').content !== 'none' &&
        getComputedStyle(prompt, '::after').content === 'none' &&
        document.activeElement === field && pane.scrollHeight <= pane.clientHeight &&
        [...main.querySelectorAll('button')].every(button => {
          const r = button.getBoundingClientRect();
          return r.height >= 44 && r.bottom <= field.getBoundingClientRect().top &&
            button.contains(document.elementFromPoint(r.left + r.width / 2, r.bottom - 5));
        });
    });
  })()`);
  assert.deepEqual(result, [true, true]);
});

test('copying a Chat reply from Assistant writes only the addressed text in the click', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true,handle:1,css:${JSON.stringify(css)},body:
        '<div class="w-msg" data-resource="root/old"><article class="w-reading"><p>Earlier</p></article></div>'+
        '<div class="w-msg" data-resource="root/current"><blockquote>Question</blockquote>'+
        '<article class="w-reading"><p>Try this</p><div class="w-code-block"><button>Copy code</button>'+
        '<pre><code>  first&#10;  second</code></pre></div></article><div>Activity</div>'+
        '<button class="w-btn icon-only" data-icon="copy" aria-label="Copy text" data-k="copy" data-a="fire" data-ev="press"><svg class="tilo-glyph"></svg></button></div>'});
    }
    export function web_act() { return JSON.stringify({ok:true,pressed:[{
      call_id:'copy-1',app:'so.tilo.chat',resource:'tl:so.tilo.chat:root/'+window.key,action:'copy_text'
    }]}); }
    export function web_answer_call(h,id,result) {
      window.completed.push([id,JSON.parse(result).ok]);
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    window.completed=[];window.writes=[];window.key='current';window.requests=[];
    Object.defineProperty(navigator,'clipboard',{value:{writeText(value){
      if (window.refuse) throw Error('denied');
      writes.push(value);
      if (window.slow) return new Promise(resolve => window.confirmWrite = resolve);
    }}});
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appId:'so.tilo.assistant',
      appDir:'apps/tl/assistant',client:{onChanges(){return ()=>{};},invoke(...args){requests.push(args);}},onReady}));
    window.trigger = document.querySelector('[data-k="copy"]');
    window.copy = () => trigger.click();
    trigger.focus();
    window.width = trigger.offsetWidth;
    window.confirmed = () => trigger.hasAttribute('data-copied') &&
      !trigger.firstElementChild.getClientRects().length &&
      getComputedStyle(trigger,'::after').content !== 'none';
  })()`);
  assert.deepEqual(await tab.evaluate('window.copy(); writes'),['Try this\n\n  first\n  second']);
  await tab.waitFor('completed.length===1');
  assert.ok(await tab.evaluate('confirmed() && trigger === document.activeElement && width === trigger.offsetWidth'));
  await tab.evaluate("key='old';window.copy()");
  await tab.waitFor('completed.length===2');
  assert.ok(await tab.evaluate('!confirmed()'));
  await tab.evaluate("key='current';window.refuse=true;window.copy()");
  await tab.waitFor('completed.length===3');
  assert.deepEqual(await tab.evaluate('[completed,writes.length,requests.length]'),
    [[['copy-1',true],['copy-1',false],['copy-1',false]],1,0]);
  assert.ok(await tab.evaluate('!confirmed() && trigger.firstElementChild.getClientRects().length === 1'));
  await tab.evaluate('refuse=false;window.slow=true;window.copy()');
  await tab.waitFor('!!window.confirmWrite', {timeout:3000});
  assert.ok(await tab.evaluate('!confirmed()'));
  await tab.evaluate("trigger.closest('.w-msg').querySelector('p').textContent='Updated';confirmWrite()");
  await tab.waitFor('completed.length===4');
  assert.ok(await tab.evaluate('!confirmed()'));
  await tab.evaluate('app.dispose()');
});

test('a finished answer hands focus to its own draft and keeps touch actions reachable', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:window.page(false)}); }
    export function web_act(h,raw) {
      const cmd = JSON.parse(raw);
      return JSON.stringify({ok:true,body:window.page(cmd.key==='reply',cmd.kind==='menu_toggle')});
    }
    export function web_close_app() {}
  `);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setDeviceMetricsOverride',{width:320,height:600,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  await tab.send('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const draft = '<textarea class="w-input w-rich-input" data-submit="1" data-k="draft">Existing words</textarea>';
    const actions = open => ['copy','reply','refresh'].map(name=>
      '<button class="w-btn icon-only" data-k="'+name+'" data-icon="'+name+'" data-ev="press" data-a="fire"></button>').join('') +
      '<div class="w-menu-wrap'+(open?' open':'')+'"><button class="w-btn plain icon-only" data-a="menu_toggle" data-k="more" aria-label="More"></button>'+
      (open?'<div class="w-menu-popup" role="menu"><button class="w-menu-item">Fork from here</button></div>':'')+'</div>';
    const quote = '<blockquote class="w-quote"><div class="w-quote-lines"><span class="w-quote-cap">Replying to</span>'+
      '<span class="w-quote-body">'+'Release plan '.repeat(20)+'</span></div>'+
      '<button class="w-btn icon-only" data-k="stop" data-ev="dismiss" data-a="fire"></button></blockquote>';
    window.page = (replying, open) => '<div class="w-docked"><div class="w-docked-foot">'+draft+'</div></div>'+
      '<div class="w-docked" data-k="current"><div class="w-docked-content"><div class="w-vlist" data-page-column>'+
      '<div class="w-msg w-list-item" data-agent="1"><article class="w-reading"><p>First</p><p></p><p>Second</p></article>'+
      '<div class="w-row" style="gap:0;flex-wrap:wrap">'+actions(open)+'</div></div></div></div>'+
      '<div class="w-docked-foot">'+(replying?quote:'')+draft+'</div></div>';
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appId:'so.tilo.assistant',
      appDir:'apps/tl/assistant',client:{onChanges(){return ()=>{};}},onReady}));
  })()`);
  const ready = await tab.evaluate(`(()=>{
    const buttons = [...document.querySelectorAll('.w-msg button')];
    const line = buttons[0].getBoundingClientRect().top;
    return !document.querySelector('p:empty').getClientRects().length && buttons.every(b=>{
      const r=b.getBoundingClientRect();
      return r.top===line && r.width>=44 && r.height>=44 && document.elementFromPoint(r.x+22,r.y+22)===b;
    });
  })()`);
  assert.equal(ready,true);
  const bounds = await tab.evaluate(`(()=>{
    document.querySelector('[data-k="more"]').click();
    const item = document.querySelector('.w-menu-item');
    const r = item.parentElement.getBoundingClientRect();
    const visible = item.offsetHeight>=44 && r.left>=8 && r.right<=innerWidth-8 && r.top>=8 && r.bottom<=innerHeight-8;
    item.focus();
    item.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
    return [visible, !item.isConnected, document.activeElement.dataset.k];
  })()`);
  assert.deepEqual(bounds,[true,true,'more']);
  for (const key of ['reply','stop']) {
    const state = await tab.evaluate(`(()=>{
      const button = document.querySelector('[data-k="${key}"]');
      button.focus();
      button.click();
      const foot = document.querySelector('[data-k="current"] .w-docked-foot');
      return [document.activeElement===foot.querySelector('textarea'),document.activeElement.value,
        !!foot.querySelector('.w-quote'),foot.scrollWidth<=foot.clientWidth];
    })()`);
    assert.deepEqual(state,[true,'Existing words',key==='reply',true]);
  }
  await tab.evaluate('app.dispose()');
});

test('earlier Assistant actions appear in place on hover and keyboard focus', async t => {
  const tab = await fixture(t, null, {}, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const point = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const reply = '<div class="w-list-item w-msg" data-agent="1"><article class="w-reading">An answer</article>' +
      '<div class="w-row"><button class="w-btn icon-only" data-icon="copy">Copy</button>' +
      '<button class="w-btn icon-only" data-icon="reply">Reply</button></div></div>';
    document.body.innerHTML = '<div data-tl-app="so.tilo.assistant"><div class="w-vlist" data-page-column data-dialogue>' +
      reply + '<div class="w-msg">Another question</div>' + reply + '</div></div>';
    const [old, latest] = document.querySelectorAll('.w-row');
    const top = latest.getBoundingClientRect().top;
    window.tools = () => [getComputedStyle(old).opacity, getComputedStyle(latest).opacity,
      latest.getBoundingClientRect().top === top];
    const rect = document.querySelector('article').getBoundingClientRect();
    return {x:rect.left+5,y:rect.top+5};
  })()`);
  assert.deepEqual(await tab.evaluate('tools()'), ['0','1',true]);
  await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
  await tab.evaluate("Promise.all(document.getAnimations().map(a => a.finished)).then(() => true)");
  assert.deepEqual(await tab.evaluate('tools()'), ['1','1',true]);
  await tab.send('Input.dispatchMouseEvent',{type:'mouseMoved',x:0,y:0});
  await tab.evaluate("Promise.all(document.getAnimations().map(a => a.finished)).then(() => true)");
  assert.deepEqual(await tab.evaluate('document.querySelector("button").focus(); tools()'), ['1','1',true]);
  await tab.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  assert.deepEqual(await tab.evaluate('document.activeElement.blur(); tools().slice(0,2)'), ['1','1']);
});

test('Assistant keeps message actions clear of both authors when a mouse pane narrows', async t => {
  const tab = await fixture(t, null, {}, {
    args: ['--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4'],
  });
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div data-tl-app="so.tilo.assistant"><div class="w-vlist" data-page-column>' +
      ['Ada','Assistant','Assistant','Ada'].map((name, i) =>
        (i >= 2 ? '<div class="w-list-item w-msg grouped"' + (i === 2 ? ' data-agent="1"' : '') + '>' +
          '<time class="w-msg-time grouped-time">11:59 PM</time><button class="w-btn icon-only w-msg-more">…</button>' :
          '<div class="w-list-item w-msg"' + (i ? ' data-agent="1"' : '') + '>' +
          '<div class="w-msg-head"><span class="w-msg-avatar">A</span>' +
          '<span class="w-msg-author">' + name + '</span><time class="w-msg-time">11:58 PM</time>' +
          '<button class="w-btn icon-only w-msg-more">…</button></div>') +
        '<div class="w-reading">A message</div><div class="w-hover-toolbar">' +
        '<button class="w-btn secondary icon-only"></button>'.repeat(6) + '</div></div>'
      ).join('') + '</div></div>';
    const list = document.querySelector('.w-vlist');
    list.style.width = '620px';
    const clear = [...list.children].every(row => {
      row.querySelector('.w-hover-toolbar button').focus();
      const box = sel => row.querySelector(sel).getBoundingClientRect();
      const tools = box('.w-hover-toolbar'), author = box('.w-msg-author, .grouped-time');
      return tools.width > 0 && tools.bottom <= box('.w-reading').top &&
        (tools.right <= author.left || tools.left >= author.right);
    });
    list.style.width = '300px';
    const compact = [...list.children].every(row =>
      row.querySelector('.w-msg-more').offsetWidth >= 44 && !row.querySelector('.w-hover-toolbar').offsetHeight &&
      row.querySelector('time').getBoundingClientRect().bottom <= row.querySelector('.w-reading').getBoundingClientRect().top);
    const aligned = ['ltr', 'rtl'].every(dir => {
      list.dir = dir;
      const [prompt, answer, continuation, followup] = [...list.querySelectorAll('.w-reading')]
        .map(el => el.getBoundingClientRect());
      return answer.width === continuation.width && prompt.left === followup.left &&
        [...list.querySelectorAll('.grouped-time')].every(time => {
          const stamp = time.getBoundingClientRect();
          const menu = time.parentElement.querySelector('.w-msg-more').getBoundingClientRect();
          return stamp.right <= menu.left || stamp.left >= menu.right;
        });
    });
    return {mouse:matchMedia('(hover:hover)').matches, clear, compact, aligned};
  })()`);
  assert.deepEqual(result, {mouse:true, clear:true, compact:true, aligned:true});
});

test('activity details follow the reader, trailing actions and explicit app toggles independently', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const body = `<details class="w-disclosure dense" data-k="activity">
    <summary class="w-disclosure-header"><span class="w-disclosure-main"><span class="w-disclosure-title">Checking the new release date against the team calendar</span></span><span class="w-disclosure-trail" data-stop-prop="true">
      <button data-ev="press" data-k="undo">Undo</button></span></summary>
    <div class="w-disclosure-body">Reading tasks</div></details>
    <details class="w-disclosure" data-k="panel" data-expanded>
      <summary class="w-disclosure-header" data-ev="toggle" data-k="panel">Directions</summary>
    </details>`;
  const tab = await fixture(t, `
    export default function init() {}
    const body = ${JSON.stringify(body)};
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body})}
    export function web_set_reading(handle,key,body){return JSON.stringify({ok:true,body})}
    export function web_act(handle,raw){
      const cmd=JSON.parse(raw);
      window.calls.push([cmd.key, cmd.event, cmd.value ?? null]);
      return JSON.stringify({ok:true,body:cmd.value ? body.replace('data-expanded','data-expanded open') : body});
    }
    export function web_close_app(){}
  `);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    window.calls=[];
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    const [activity, panel]=app.surface.querySelectorAll('details');
    activity.style.width='230px';
    const title=activity.querySelector('.w-disclosure-title');
    const readable=title.scrollWidth<=title.clientWidth && title.clientHeight>24 &&
      title.getBoundingClientRect().right<=activity.querySelector('button').getBoundingClientRect().left;
    activity.querySelector('summary').click();
    app.setReading('thread', ${JSON.stringify(body.replace('Reading tasks','Read three tasks'))});
    const updated=activity.open && activity.textContent.includes('Read three tasks');
    activity.querySelector('button').click();
    const stillOpen=activity.open;
    panel.querySelector('summary').click();
    const expanded=panel.open;
    panel.querySelector('summary').click();
    const collapsed=!panel.open;
    app.setReading('thread', ${JSON.stringify(body.replace('data-k="activity"','data-k="activity" data-expanded'))});
    return {readable,updated,stillOpen,expanded,collapsed,reset:!activity.open,calls:window.calls};
  })()`);
  assert.deepEqual(result, {readable:true,updated:true,stillOpen:true,expanded:true,collapsed:true,reset:true,
    calls:[['undo','press',null],['panel','toggle',true],['panel','toggle',false]]});
});

test('focused composer keeps typed draft across stale empty renders and clears on app reset', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:'<textarea data-k="draft" data-a="edit"></textarea>'});
    }
    export function web_set_reading(handle, key, body) {
      return JSON.stringify({ok:true, body});
    }
    export function web_close_app() {}
  `);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    const ta = document.querySelector('textarea[data-k="draft"]');
    ta.focus();
    ta.value = 'Draft in progress';
    // Background reading arrives while server snapshot is still empty: must NOT wipe local input
    app.setReading('tick', '<textarea data-k="draft" data-a="edit"></textarea>');
    const keptAfterStaleEmpty = ta.value;
    // Server acknowledges non-empty draft, then explicitly clears it on submit
    app.setReading('ack', '<textarea data-k="draft" data-a="edit">Draft in progress</textarea>');
    app.setReading('submit', '<textarea data-k="draft" data-a="edit"></textarea>');
    const clearedAfterSubmit = ta.value;
    app.dispose();
    return {keptAfterStaleEmpty, clearedAfterSubmit};
  })()`);
  assert.deepEqual(result, {keptAfterStaleEmpty: 'Draft in progress', clearedAfterSubmit: ''});
});

test('a refresh reconciles live controls even when the card markup is unchanged', async t => {
  const tab = await fixture(t);
  const state = await tab.evaluate(`(async()=>{
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const root = document.body;
    root.innerHTML = '<section class="w-card"><input type="checkbox"><input value="Plan"></section>';
    const [box, title] = root.querySelectorAll('input');
    const next = root.cloneNode(true);
    box.checked = true;
    title.focus();
    title.value = 'Draft';
    morphChildren(root,next,document.activeElement,false);
    return [box.checked,document.activeElement === title,title.value];
  })()`);
  assert.deepEqual(state,[false,true,'Draft']);
});

test('a job moving into history keeps keyboard access without pulling a reader back', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:window.jobs(false)}); }
    export function web_set_reading(h,key,body) { return JSON.stringify({ok:true,body}); }
    export function web_act(h,raw) {
      const cmd = JSON.parse(raw);
      window.calls.push([cmd.kind,cmd.key]);
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    window.calls = [];
    const card = (id, group) => '<section class="w-card interactive" tabindex="0" data-resource="'+id+
      '" data-k="'+group+id+'" data-ev="activate" style="height:72px;flex:none">'+id+
      (group === 'active' ? '<button data-k="menu'+id+'" data-a="menu_toggle">Actions</button>' : '')+'</section>';
    window.jobs = done => '<div class="w-scroll" style="height:280px;flex:none"><div class="w-col">'+
      '<div class="w-col" data-k="active">'+(done ? '' : card('A','active'))+card('B','active')+'</div>'+
      '<h4>History</h4><div class="w-col" data-k="history">'+(done ? card('A','history') : '')+
      Array.from('CDEFGHIJ', id=>card(id,'history')).join('')+'</div></div></div>';
    await new Promise(onReady=>window.app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client:{onChanges(){return ()=>{};}},onReady}));
    document.querySelector('[data-k="menuA"]').focus();
  })()`);
  const enter = async () => {
    for (const type of ['keyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent', {type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:type === 'keyDown' ? '\r' : ''});
    }
  };
  await enter();
  assert.deepEqual(await tab.evaluate('calls'), [['menu_toggle','menuA']]);
  const replying = await tab.evaluate(`(()=>{
    const edit = jobs(false).replace('height:72px', 'height:144px').replace(
      '<button data-k="menuA" data-a="menu_toggle">Actions</button>',
      '<textarea class="w-rich-input" data-submit="1" data-a="edit" data-k="draft">Saved</textarea>');
    app.setReading('jobs', edit);
    const field = document.activeElement;
    const other = document.querySelector('[data-k="activeB"]');
    const animated = other.getAnimations().some(a=>a.id==='card-settle');
    if (field.tagName !== 'TEXTAREA') return [field.tagName];
    const caret = field.selectionStart;
    field.setSelectionRange(1, 3);
    app.setReading('jobs', edit.replace('History', 'Earlier jobs'));
    return [caret, animated, document.activeElement===field, field.selectionStart, field.selectionEnd];
  })()`);
  assert.deepEqual(replying, [5,true,true,1,3]);
  const moved = await tab.evaluate(`(()=>{
    app.setReading('jobs',jobs(true));
    const job = document.activeElement;
    return [job.dataset.k,job.getAnimations().some(a=>a.effect.getKeyframes().some(k=>k.translate))];
  })()`);
  assert.deepEqual(moved, ['historyA',true]);
  await enter();
  assert.deepEqual(await tab.evaluate('calls.at(-1)'), ['fire','historyA']);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:'reduce'}]});
  const quiet = await tab.evaluate(`(()=>{
    const pane = document.querySelector('.w-scroll');
    pane.scrollTop = 350;
    app.setReading('jobs',jobs(false));
    const job = document.activeElement;
    const result = [job.dataset.k,job.getAnimations().length, pane.scrollTop > 250];
    app.dispose();
    return result;
  })()`);
  assert.deepEqual(quiet, ['activeA',0,true]);
});

test('right-click opens a cursor-anchored context menu, autofocuses inline rename, and dismisses cleanly', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const tab = await fixture(t, `
    export default function init() {}
    let openMenu = '';
    let renaming = false;
    function render() {
      const popup = openMenu === 'thread-1'
        ? '<div class="w-menu-popup w-ctx-popup" role="menu" data-menu-for="thread-1">' +
          '<button type="button" class="w-menu-item" data-ev="choose" data-k="rename-1">Rename</button>' +
          '<button type="button" class="w-menu-item destructive" data-ev="choose" data-k="delete-1">Delete</button>' +
          '</div>'
        : '';
      const renameBox = renaming
        ? '<input class="w-input" data-k="rename-input" data-a="edit" value="Weekly plan" autofocus>'
        : '';
      return '<div class="w-nav-item-wrap" data-ctx-menu="thread-1">' +
        '<button type="button" class="w-nav-item" data-k="thread-1">' +
        '<span class="w-nav-item-text"><span class="w-nav-item-label">Weekly plan</span>' +
        '<span class="w-nav-item-sub">Waiting for the entire planning group to review</span></span></button>' +
        '<button type="button" class="w-nav-item-more" data-menu-toggle="thread-1" aria-label="More">…</button>' +
        popup + '</div>' + renameBox;
    }
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:render()});
    }
    export function web_act(handle, raw) {
      const cmd = JSON.parse(raw);
      window.cmds = window.cmds || [];
      window.cmds.push(cmd);
      if (cmd.kind === 'menu_open') openMenu = cmd.key;
      else if (cmd.kind === 'menu_close') openMenu = '';
      else if (cmd.kind === 'fire' && cmd.key === 'rename-1') { openMenu = ''; renaming = true; }
      return JSON.stringify({ok:true, body:render()});
    }
    export function web_close_app() {}
  `);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    let app;
    await new Promise(onReady => {
      app = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    const item = document.querySelector('[data-k="thread-1"]');
    item.parentElement.style.width = '190px';
    const label = item.querySelector('.w-nav-item-label');
    const detail = item.querySelector('.w-nav-item-sub');
    if (detail.getBoundingClientRect().top < label.getBoundingClientRect().bottom ||
        detail.clientWidth === 0 || detail.scrollWidth <= detail.clientWidth ||
        item.scrollWidth > item.clientWidth) throw Error('Status must fit below the title beside More');
    item.dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, cancelable:true, clientX:140, clientY:90}));
    const popup = document.querySelector('.w-ctx-popup[data-menu-for="thread-1"]');
    const positioned = Boolean(popup) && parseInt(popup.style.left, 10) === 140 && parseInt(popup.style.top, 10) === 90;
    // Escape closes the context menu cleanly
    document.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true, cancelable:true}));
    const closedOnEsc = !document.querySelector('.w-ctx-popup');
    // Re-open via right-click and choose Rename -> inline input autofocuses and selects text
    item.dispatchEvent(new MouseEvent('contextmenu', {bubbles:true, cancelable:true, clientX:140, clientY:90}));
    document.querySelector('[data-k="rename-1"]').click();
    const input = document.querySelector('[data-k="rename-input"]');
    const renameFocused = document.activeElement === input && input.selectionStart === 0 && input.selectionEnd === 'Weekly plan'.length;
    app.dispose();
    return {positioned, closedOnEsc, renameFocused};
  })()`);
  assert.deepEqual(result, {positioned: true, closedOnEsc: true, renameFocused: true});
});

test('live activity follows steps, preserves a draft and discards late reads after access loss', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let turn, step;
    const body = () => '<input data-k="draft" value=""><span id="activity">'+
      (turn?.status ?? '')+(step?.title ?? '')+'</span>';
    export function web_open_app(){ return JSON.stringify({ok:true,handle:1,body:body()}); }
    export function web_invocation_reads(){
      return JSON.stringify({ok:true,reads:{turn:'a',alias:'a',...(turn ? {step:'b'} : {})}});
    }
    export function web_set_invocations(handle,workspace,raw){
      const batch=JSON.parse(raw);
      if (!batch) { turn=null; step=null; }
      else {
        if ('a' in batch) turn=batch.a;
        if ('b' in batch) step=batch.b;
      }
      window.applied.push([workspace,raw]);
      return JSON.stringify({ok:true,body:body()});
    }
    export function web_close_app(){}
  `);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
    async function until(done) {
      for(let i=0;i<250;i++) {if(done()) return;await sleep(10);}
      throw Error('Timed out '+JSON.stringify(window.applied));
    }
    let notify, release, status='running', app;
    const reads=[];
    window.applied=[];
    const client={workspace:'w1',onChanges(fn){notify=fn;return ()=>{};},
      async read(provider,id,opts){
        reads.push([provider,id,opts.throwOnError]);
        if(status==='hold') await new Promise(resolve=>release=resolve);
        return {records:[{value:id==='a'?{status}:{status:'ended',title:'Reading notes'}}]};
      }};
    await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
      appId:'so.tilo.assistant',client,onReady}));
    const draft=document.querySelector('input');
    draft.focus(); draft.value='Continue'; draft.setSelectionRange(1,4);
    const text=()=>document.querySelector('#activity').textContent;
    await until(()=>text()==='runningReading notes');
    status='ended';
    await until(()=>text()==='endedReading notes');
    const intact=document.activeElement===draft && draft.value==='Continue' && draft.selectionStart===1 && draft.selectionEnd===4;
    await sleep(1100);
    const settled=reads.slice();
    status='hold';
    notify([{app:'tilo.invocations',record:'a'}]);
    await until(()=>release);
    notify([{app:'workspace/access',reason:'refused'}]);
    release(); await sleep(40);
    const cleared=text()==='' && window.applied.at(-1)[1]==='null';
    app.dispose();
    return {intact,settled,cleared};
  })()`);
  assert.deepEqual(result, {intact:true,settled:['a','b','a'].map(id=>['tilo.invocations',id,true]),cleared:true});
});

test('Undo targets the exact invocation and late reads cannot follow a workspace switch or disposal', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,
      body:'<button data-ev="press" data-k="undo">Undo</button>'});}
    export function web_invocation_reads(){return JSON.stringify({ok:true,reads:{id:'turn'}});}
    export function web_set_invocations(h,w,raw){window.batches.push(JSON.parse(raw));return '{"ok":true}';}
    export function web_act(){return JSON.stringify({ok:true,pressed:[{app:'tilo.host',
      workspace:'studio',provider:'tilo.invocations',action:'undo',resource:'turn',argument:{}}]});}
    export function web_close_app(){}
  `);
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
    window.batches=[];
    const calls=[];
    for (const dispose of [false,true]) {
      let app, release, times=0;
      const client={workspace:'studio',onChanges(){return ()=>{};},
        async invoke(...args){calls.push(args);return {};},
        async read(){
          if (++times>1) await new Promise(resolve=>release=resolve);
          return {records:[{value:{status:times===1?'ended':'undone'}}]};
        }};
      await new Promise(onReady=>app=mountTilolangApp({container:document.body,appDir:'apps/tl/assistant',
        appId:'so.tilo.assistant',client,onReady}));
      for(let i=0; !times && i<100; i++) await sleep(10);
      document.querySelector('[data-k=undo]').click();
      for(let i=0; !release && i<100; i++) await sleep(10);
      if(dispose) app.dispose();
      else client.workspace='other';
      release();
      await sleep(30);
      if(!dispose) app.dispose();
    }
    return {calls,batches:window.batches};
  })()`);
  const call = [{provider:'tilo.invocations',address:{resource:'turn',action:'undo'}},{}];
  assert.deepEqual(result, {calls:[call,call],batches:[{turn:{status:'ended'}},null,{turn:{status:'ended'}}]});
});

test('Browser keeps the trusted focused address through submit dispatch', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const field = '<input data-submit="1" data-k="url" class="entry" type="text" data-record="browser" value="' + location.origin + '/index.html">';
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:field}); }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.event !== 'submit') return '{"ok":true}';
      window.submissions++;
      const frame = '<div class="w-webview"><iframe class="w-webview-frame" sandbox src="' + cmd.value + '"></iframe></div>';
      return JSON.stringify({ok:true, body:field + frame, pressed:[]});
    }
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.submissions = 0;
    window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/browser', appId:'so.tilo.browser',
      client:{onChanges() { return () => {}; }},
    });
  })()`);
  await tab.waitFor('!!document.querySelector("input.entry")');
  await tab.evaluate(`(() => {
    const field = document.querySelector('input.entry');
    field.focus();
    field.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', bubbles:true}));
  })()`);
  assert.deepEqual(await tab.evaluate('[submissions, document.querySelectorAll("iframe").length]'), [1, 0]);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter'});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter'});
  await tab.waitFor('!!document.querySelector("iframe[src]")');
  assert.deepEqual(await tab.evaluate('[submissions, document.querySelector("iframe").src === location.origin + "/index.html"]'), [2, true]);
});


async function browserShell(t, recovery = false) {
  const tab = await fixture(t, `
    let id = 0;
    const address = '<input class="w-input" data-record="page" data-k="start" data-submit="1" data-a="edit">';
    const field = ${recovery} ? '<header class="w-nav-head">' + address + '</header>' : address;
    export default function init() {}
    export function web_open_app(_, path) {
      return JSON.stringify({ok:true,handle:++id,body:path.endsWith('/browser') ?
        field : ${recovery} && path.endsWith('/notes') ?
          '<div class="w-col" style="flex:1"><main class="w-nav-main"><button class="w-btn">Notes</button></main></div>' : '<nav></nav>'});
    }
    export function web_act(_,raw) {
      const cmd = JSON.parse(raw);
      if (${recovery} && cmd.key === 'start' && cmd.event === 'submit') {
        (window.sent ??= []).push(cmd.value);
        const help = '<details class="w-disclosure dense"><summary class="w-disclosure-header">Startadresse</summary>'
          + '<dl class="w-prop-row"><dt>Adresse</dt><dd>' + cmd.value + '</dd></dl>'
          + '<button data-copy-text="' + cmd.value + '">Kopieren</button></details>';
        const page = '<div class="w-webview"><iframe class="w-webview-frame" sandbox src="' + cmd.value + '"></iframe></div>';
        return JSON.stringify({ok:true,body:field + '<div class="w-col" style="flex:1;gap:0">' + help + page + '</div>'});
      }
      if (cmd.key !== 'restore') return '{"ok":true}';
      return JSON.stringify({ok:true,pressed:[{app:'so.tilo.session',action:'focus',
        workspace:window.scope, resource:'desktop:tab:' + window.want}]});
    }
    export function web_set_reading(_,name,raw) {
      if (name === 'session:windows') window.rows = JSON.parse(raw).all;
      if (name === 'desktop:overlays' && JSON.parse(raw).here === 'launcher')
        return JSON.stringify({ok:true,body:'<button data-ev="press" data-k="restore">Restore</button>'});
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `, {'apps/tl/browser/app.tl':'app so.tilo.browser "Browser" ()',
      'apps/tl/shell/app.tl':'app so.tilo.shell "Shell" ()',
      'apps/tl/notes/app.tl':'app so.tilo.notes "Notes" ()'});
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const workspace = 'meadow';
    const peer = {workspace,userPublicKey:'reader',resourceScope:{workspace,hostDevice:'host',origin:location.origin},
      getSnapshot:()=>({deviceId:'here',phase:'ready',health:{transport:{phase:'connected',authenticated:true}}}),
      actions:{catalogue:async()=>({rows:[]}),read:async(app,key)=>key==='workspace/members' ?
        {value:{people:[{actor:{member:{person:'reader'}},removed:false,role:'owner'}]}} : {records:[]}}};
    window.shell = mountWebShell({peer,route:{app:'browser'}});
  })()`);
  await tab.waitFor('window.rows?.some(row=>row.opens_tabs)',{timeout:5000});
  return tab;
}

test('short Browser windows keep a usable document and require confirmation for a fresh visit', async t => {
  const requests = [];
  const site = createServer((req,res) => {
    requests.push(req.url);
    res.writeHead(200, {'Content-Type':'text/html','Cache-Control':'no-store'});
    res.end('<form><input aria-label="Ferry"></form><p style="height:1200px">Island</p>');
  });
  await new Promise(resolve => site.listen(0,'127.0.0.1',resolve));
  t.after(() => new Promise(resolve => site.close(resolve)));
  const path = '/island?' + 'ferry'.repeat(50);
  const url = 'http://127.0.0.1:' + site.address().port + path;
  const tab = await browserShell(t, true);
  const resize = (width,height) => tab.send('Emulation.setDeviceMetricsOverride',
    {width,height,deviceScaleFactor:1,mobile:false});
  const enter = async selector => {
    await tab.evaluate(selector + '.focus()');
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
    await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  };
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await resize(320,240);
  await tab.evaluate(`document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    window.el = s => document.querySelector(s);
    window.address = el('.w-window-panel input');
    window.hit = node => {
      const r = node.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && node.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
    };
    shell.setLocale('de-DE')`);
  await tab.waitFor("el('.w-window-bar > button.w-window-icon').title === 'Neuer Tab'");
  await tab.evaluate("window.address = el('.w-window-panel input'); address.focus()");
  await tab.send('Input.insertText',{text:url});
  await enter('address');
  await tab.waitFor('!!el(".w-webview-frame")',{timeout:5000});
  await t.waitFor(() => assert.deepEqual(requests,[path]));
  await tab.evaluate(`window.address = el('.w-window-panel input'); window.live = el('.w-webview-frame');
    window.again = el('.w-window-again');
    window.helpRow = el('.w-window-panel details.w-disclosure');
    address.focus()`);
  const samples = [];
  for (const [width,height,open] of [[320,240,false],[420,740,false],[980,260,false],[420,240,true],[320,240,false]]) {
    await resize(width,height);
    const sample = await tab.evaluate(`(async () => {
      helpRow.open = ${open};
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const h = node => node.getBoundingClientRect().height;
      return {width:innerWidth,height:innerHeight,visual:visualViewport.height,
        rail:h(el('.tilo-web-rail')),bar:h(el('.w-window-bar')),header:h(address.closest('.w-nav-head')),
        disclosure:h(helpRow),page:h(live),label:again.getAttribute('aria-label'),tooltip:again.title,
        text:again.innerText.trim(),same:live === el('.w-webview-frame'),focused:document.activeElement === address,
        reachable:[live,address,again,el('.w-window-bar > button.w-window-icon'),
          el('[role=tab][aria-selected=true]'),helpRow.querySelector('summary')].every(hit)};
    })()`);
    t.diagnostic(JSON.stringify(sample));
    assert.deepEqual([sample.width,sample.height],[width,height]);
    samples.push(sample);
  }
  assert.deepEqual(requests,[path]);
  assert.deepEqual(await tab.evaluate('sent'),[url]);
  // Gather stock and candidate measurements before enforcing the new layout.
  for (const row of samples) {
    assert.equal(row.visual,row.height);
    assert.ok(row.same && row.focused && row.reachable, JSON.stringify(row));
    if (row.width <= 420) assert.equal(row.rail,56);
    assert.ok(row.page >= (row.height > 320 ? 440 : 36), JSON.stringify(row));
    assert.equal(row.label,'Startadresse in neuem Tab öffnen…');
    assert.equal(row.tooltip,row.label);
    assert.equal(row.text,row.height > 320 || row.width > 768 ? row.label : '');
  }
  const english = 'Open starting address in a new tab…';
  // Resolve the active bar on each observation. untilTruthy has its own
  // "again" flag, so a bare global of that name never reads the button.
  const repeat = "document.querySelector('.w-window-group:not([hidden]) > .w-window-bar > .w-window-again')";
  try {
    await tab.evaluate("shell.setLocale('en-US')");
    await tab.waitFor(`${repeat}?.title === ${JSON.stringify(english)}`, {timeout:5000});
    assert.deepEqual(await tab.evaluate(`(() => {
      const button = ${repeat};
      return [button.getAttribute('aria-label'),button.textContent,button === window.again,
        hit(button),button.disabled,document.activeElement === address];
    })()`), [english,english,true,true,false,true]);
  } catch (error) {
    t.diagnostic(JSON.stringify(await tab.evaluate(`(() => {
      const button = ${repeat};
      return {requested:'en-US',lang:document.documentElement.lang,newTab:el('.w-window-bar > button.w-window-icon')?.title,
        same:button === window.again,originalConnected:window.again.isConnected,connected:button?.isConnected,
        name:button?.getAttribute('aria-label'),tooltip:button?.title,text:button?.textContent,
        hidden:button?.hidden,disabled:button?.disabled,reachable:!!button && hit(button)};
    })()`)));
    throw error;
  }
  await tab.evaluate(repeat + '.click()');
  assert.equal(await tab.evaluate('rows.length'),1);
  await enter(repeat);
  await tab.waitFor("rows.length === 2 && el('.w-window-resume:enabled')",{timeout:5000});
  assert.ok(await tab.evaluate("hit(el('.w-window-resume')) && !hit(live)"));
  assert.deepEqual(requests,[path]);
  assert.deepEqual(await tab.evaluate('sent'),[url]);
  await enter("el('.w-window-resume')");
  await t.waitFor(() => assert.deepEqual(requests,[path,path]));
  await enter("el('.w-window-tab [role=tab]')");
  await tab.waitFor('hit(live)');
  assert.deepEqual(await tab.evaluate('sent'),[url,url]);
  await tab.evaluate('shell.openApp("notes")');
  await tab.waitFor('rows.length === 1 && rows[0].origin_app === "notes"');
  assert.ok(await tab.evaluate("!hit(live) && hit(el('.w-split-primary .w-nav-main .w-btn'))"));
  assert.deepEqual(requests,[path,path]);
  await tab.evaluate('shell.dispose()');
});

test('mounted shell searches Browser from Notes and restores exact tab focus', async t => {
  const tab = await browserShell(t);
  await tab.evaluate('window.want=rows[0].key; document.querySelector(".w-window-bar > button.w-window-icon").focus()');
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
  await tab.waitFor('rows.length===2',{timeout:5000});
  await tab.evaluate('shell.openApp("notes")');
  await tab.waitFor('rows.length===1 && rows[0].origin_app==="notes"',{timeout:5000});
  await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'k',modifiers:2});
  await tab.waitFor('document.querySelector("[data-k=restore]")',{timeout:5000});
  assert.deepEqual(await tab.evaluate('rows.map(r=>[r.origin_app,r.focused])'),[['notes',true],['browser',false],['browser',false]]);
  await tab.evaluate('window.scope="retired"; document.querySelector("[data-k=restore]").click()');
  await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
  assert.equal(await tab.evaluate('rows.find(r=>r.focused)?.origin_app'), 'notes');
  await tab.evaluate('window.scope="meadow"; window.live=want; window.want="closed"; document.querySelector("[data-k=restore]").click()');
  await tab.waitFor('document.body.innerText.includes("This window is unavailable.")',{timeout:5000});
  assert.equal(await tab.evaluate('rows.find(r=>r.focused)?.origin_app'), 'notes');
  await tab.evaluate('window.want=live; document.querySelector("[data-k=restore]").click()');
  await tab.waitFor('document.activeElement.id===want && document.activeElement.ariaSelected==="true"',{timeout:5000});
  assert.equal(await tab.evaluate('rows.find(r=>r.focused)?.key===want'),true);
  await tab.evaluate('shell.dispose()');
});

async function browserTabs(t, sandbox = '', {barWithoutNotice = false} = {}) {
  const tab = await fixture(t, `
    let id = 0;
    const field = '<input class="w-input" data-record="page" data-k="start" data-submit="1" data-a="edit">';
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:++id, body:field}); }
    export function web_close_app() {}
    export function web_resize() { return JSON.stringify({ok:true, body:window.withdraw ? field : undefined}); }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit' && window.rebind) return JSON.stringify({ok:true, body:field.replace('record="page"', 'record="other"')});
      if (cmd.event === 'cancel' && window.cancelDraft) return JSON.stringify(cancelDraft(cmd));
      if (cmd.event !== 'submit') return '{"ok":true}';
      (window.sent ??= []).push(cmd.value);
      if (cmd.key !== 'start') return '{"ok":true}';
      const page = '<div class="w-webview"><iframe class="w-webview-frame" sandbox="${sandbox}" src="' + (window.destination ?? cmd.value) + '"></iframe></div>';
      return JSON.stringify({ok:true, body:field + page});
    }
  `);
  const start = `(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const {mountWindowGroup, takeWindowGroup, WINDOW_TABS_CSS} = await import('/shell/window-tabs.mjs');
    document.head.appendChild(document.createElement('style')).textContent = WINDOW_TABS_CSS;
    document.body.style.height = '680px';
    const scope = {workspace:'meadow', origin:location.origin, hostDevice:'keeping'};
    const peer = {actions:{}, workspace:scope.workspace, userPublicKey:'reader', resourceScope:scope,
      getSnapshot:() => ({deviceId:'here', phase:window.phase || 'ready',
        health:{transport:{authenticated:true, phase:'connected'}}}),
      subscribe(fn) { window.update = fn; }};
    const client = {peer, onChanges(fn) { window.access = fn; }};
    window.peer = peer;
    window.recheck = () => {
      window.membership = new Promise(done => { window.answer = allowed => { window.membership = null; done(allowed); }; });
      access([{app:'tilo.workspace', record:'workspace/members'}]);
    };
    window.views = mountWindowGroup({
      container:document.body, client, app:'so.tilo.browser', locale:'en-US', saved:takeWindowGroup(window),
      mount:(container,windowBar) => mountTilolangApp({container, appDir:'apps/tl/browser',
        windowBar:${barWithoutNotice ? '{...windowBar,invalidAddress:undefined}' : 'windowBar'},
        onToast(text) { window.notice = text; return {close() { window.notice = null; }}; },
        client:{peer, onChanges() {}}}),
      dispatch:(press, event) => views.session(press,event), mayOpen:async () => window.membership ?? true, changed() {},
    });
    window.input = () => document.querySelector('[role="tabpanel"]:not([hidden]) input');
    window.frame = () => document.querySelector('[role="tabpanel"]:not([hidden]) iframe');
    window.newTab = () => document.querySelector('.w-window-bar > button.w-window-icon');
  })()`;
  const key = async key => {
    const down = key === 'Enter' ? {type:'keyDown', key, code:key, windowsVirtualKeyCode:13, text:'\r'}
      : {type:'rawKeyDown', key, code:key};
    await tab.send('Input.dispatchKeyEvent', down);
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key, code:key});
  };
  const submit = async suffix => {
    await tab.evaluate(`input().focus(); input().value = location.origin + '/index.html?' + '${suffix}'`);
    await key('Enter');
    await tab.waitFor(`frame()?.src.endsWith('?${suffix}')`, {timeout:5000});
  };
  await tab.evaluate(start);
  await tab.waitFor('views.readings().length === 1 && !!input()', {timeout:5000});
  const type = async text => {
    await tab.evaluate('input().focus(); input().select()');
    await tab.send('Input.insertText', {text});
  };
  return {tab, key, submit, type, start};
}

test('a pending keyboard launch cannot follow the Browser into another view or owner', async t => {
  const {tab} = await browserTabs(t);
  await tab.evaluate(`window.focuses = 0;
    document.addEventListener('focusin', event => { if (event.target === input()) focuses++; });
    views.focusEntry()`);
  assert.equal(await tab.evaluate('document.activeElement === input() && focuses'), 1);
  await tab.evaluate(`input().blur();
    recheck(); views.focusEntry(); views.setVisible(false); views.setVisible(true); answer(true)`);
  await tab.waitFor('!newTab().disabled');
  assert.equal(await tab.evaluate('focuses'), 1);
  await tab.evaluate(`recheck(); views.focusEntry(); window.old = answer; recheck(); old(true); answer(true)`);
  await tab.waitFor('!newTab().disabled');
  assert.equal(await tab.evaluate('focuses'), 1, 'another access check retires the original request');
  await tab.evaluate(`recheck(); views.focusEntry();
    peer.userPublicKey = 'other'; update(); answer(true)`);
  await tab.waitFor('!input()');
  assert.deepEqual(await tab.evaluate('[focuses, views.readings().length, !!window.sent]'), [1, 0, false]);
});

test('Browser rejects a malformed port before submitting and keeps the live document', async t => {
  const {tab, key, submit, type} = await browserTabs(t);
  await tab.evaluate("views.setLocale('de-DE')");
  await tab.waitFor("newTab().title === 'Neuer Tab'", {timeout:5000});
  await submit('garden');
  const bad = await tab.evaluate(`(() => {
    window.original = frame();
    return location.origin + 'garden';
  })()`);
  await type(bad);
  await key('Enter');
  assert.deepEqual(await tab.evaluate(`[sent.length, frame() === original, original.isConnected,
    input().value, document.activeElement === input(), input().getAttribute('aria-invalid'), !!window.notice]`),
    [1, true, true, bad, true, 'true', true]);
  assert.match(await tab.evaluate('window.notice'), /Webadresse/);
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[sent.length, frame() === original, input().hasAttribute("aria-invalid"), !!window.notice]'),
    [1, true, false, false]);
  await type(await tab.evaluate("location.origin + '/index.html?next'"));
  await key('Enter');
  await tab.waitFor("frame()?.src.endsWith('?next')", {timeout:5000});
  assert.deepEqual(await tab.evaluate('[sent.length, original.isConnected]'), [2, false]);
});

test('a malformed Browser draft cannot consume a composition, survive session replacement or block a search', async t => {
  const {tab,key,submit,type} = await browserTabs(t,'',{barWithoutNotice:true});
  await submit('herbs');
  await tab.evaluate(`window.first = frame();
    window.errors = []; addEventListener('error', e => errors.push(e.message));
    input().focus(); input().select(); input().addEventListener('keydown', e => { window.ime = e.isComposing; }, {once:true})`);
  const bad = 'https://[';
  await tab.send('Input.imeSetComposition',{text:bad,selectionStart:bad.length,selectionEnd:bad.length});
  await tab.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  assert.ok(await tab.evaluate('ime && first === frame() && sent.length === 1 && !window.notice'));
  await tab.send('Input.imeSetComposition',{text:'',selectionStart:0,selectionEnd:0});
  await type(bad);
  await tab.evaluate('input().dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
  assert.ok(await tab.evaluate('first === frame() && sent.length === 1 && !window.notice'));
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[window.notice,errors,first===frame(),sent.length]'),
    ['Check the web address and try again.',[],true,1]);
  await tab.evaluate('recheck()');
  await key('Enter');
  assert.match(await tab.evaluate('window.notice'),/Press Enter/);
  await tab.evaluate('answer(true)');
  await tab.waitFor('!newTab().disabled');
  assert.ok(await tab.evaluate('first===frame() && sent.length===1'));
  await key('Enter');
  assert.ok(await tab.evaluate('input().getAttribute("aria-invalid")==="true" && first===frame() && sent.length===1'));
  await tab.evaluate('peer.actions = {}; update()');
  await tab.waitFor('!newTab().disabled && !!input()');
  assert.deepEqual(await tab.evaluate('[first.isConnected,!!frame(),input().value,!!window.notice,sent.length]'),
    [false,false,'',false,1]);
  // Observe only the argument. The fixture never contacts a search engine.
  await tab.evaluate('window.destination = location.origin + "/index.html?local"');
  for (const text of ['https://[ syntax guide','apple pie','http://[::1]:8080/path%20name']) {
    await type(text);
    await key('Enter');
    assert.deepEqual(await tab.evaluate('[sent.at(-1),!!window.notice,errors]'),[text,false,[]]);
  }
  assert.equal(await tab.evaluate('sent.length'),4);
});

test('Browser keeps a trusted address through a membership check and waits for a new Return', async t => {
  const {tab, key, type} = await browserTabs(t);
  const ready = async () => {
    await tab.evaluate('answer(true)');
    await tab.waitFor('!newTab().disabled');
  };
  await tab.evaluate('recheck()');
  await type('example.com/first');
  await ready();
  assert.equal(await tab.evaluate('!frame() && !window.sent'), true);
  await key('Enter');
  assert.deepEqual(await tab.evaluate('window.sent'), ['https://example.com/first']);
  await tab.evaluate('window.first = frame(); window.sent = []; recheck()');
  await type('example.org/next');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[newTab().disabled, document.activeElement === input(), input().value, frame() === first, sent]'),
    [true, true, 'example.org/next', true, []]);
  assert.match(await tab.evaluate('window.notice'), /Enter/);
  await ready();
  assert.equal(await tab.evaluate('frame() === first && !sent.length'), true);
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[sent, !window.notice]'), [['https://example.org/next'], true]);
  await tab.evaluate('newTab().focus()');
  await key('Enter');
  await tab.waitFor('views.readings().length === 2 && document.activeElement === input()');
  await tab.evaluate('window.sent = []; recheck()');
  await type('https://example.org/full');
  await key('Enter');
  await ready();
  assert.equal(await tab.evaluate('!frame() && !sent.length && input().value === "https://example.org/full"'), true);
  await key('Enter');
  assert.deepEqual(await tab.evaluate('sent'), ['https://example.org/full']);
  await tab.evaluate('window.sent = []; recheck()');
  await key('Enter');
  await ready();
  assert.deepEqual(await tab.evaluate('sent'), []);
  await tab.evaluate('window.phase = "admitting"; update()');
  await type('example.com/reconnected');
  await key('Enter');
  await tab.evaluate('window.phase = "ready"; update()');
  await tab.waitFor('!newTab().disabled');
  assert.deepEqual(await tab.evaluate('sent'), []);
  await key('Enter');
  assert.deepEqual(await tab.evaluate('sent'), ['https://example.com/reconnected']);
});

test('Browser refuses stale drafts and late grants while the tab is being checked', async t => {
  const {tab, key, type} = await browserTabs(t);
  await tab.evaluate('recheck()');
  await type('example.org/stale');
  await key('Enter');
  await tab.evaluate('input().value = "https://other.example.org/"; answer(true)');
  await tab.waitFor('!newTab().disabled');
  await key('Enter');
  assert.equal(await tab.evaluate('!window.sent && !frame()'), true);
  await tab.evaluate('recheck()');
  await type('example.com/session');
  await tab.evaluate('peer.actions = {}; answer(true); recheck(); answer(true)');
  await tab.waitFor('!newTab().disabled');
  await key('Enter');
  assert.equal(await tab.evaluate('!window.sent && !frame()'), true);
  await type('example.com/corrected');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('window.sent'), ['https://example.com/corrected']);
  await tab.evaluate('recheck()');
  await type('example.org/superseded');
  await tab.evaluate('window.superseded = answer; recheck(); superseded(true)');
  await key('Enter');
  assert.equal(await tab.evaluate('newTab().disabled && sent.length === 1'), true);
  await tab.evaluate('answer(true)');
  await tab.waitFor('!newTab().disabled');
  assert.equal(await tab.evaluate('sent.length'), 1);
  await tab.evaluate('recheck()');
  await type('example.org/refused');
  await key('Enter');
  await tab.evaluate('window.late = answer; access([{app:"workspace/access",reason:"refused"}]); late(true)');
  await tab.evaluate('new Promise(done => requestAnimationFrame(() => done(true)))');
  assert.deepEqual(await tab.evaluate('[input() == null, frame() == null, !window.notice, sent]'),
    [true, true, true, ['https://example.com/corrected']]);
});

test('Browser completes a typed site on Return in its own tab and remembers just the origin', async t => {
  const {tab, key, type, start} = await browserTabs(t);
  const site = 'example.com/guide?q=seeds&n=2#spring';
  const full = 'https://' + site;
  await type('example.com');
  await tab.evaluate('input().select()');
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter', autoRepeat:true});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter'});
  assert.deepEqual(await tab.evaluate('[input().selectionStart, input().selectionEnd, !frame(), !window.sent]'), [0, 11, true, true]);
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[input().value, frame()?.src, window.sent]'),
    ['https://example.com', 'https://example.com/', ['https://example.com']]);
  await tab.evaluate('window.first = frame(); window.sent = []');
  await type('example.org');
  await type(site);
  await tab.evaluate('input().blur()');
  assert.equal(await tab.evaluate('frame() === first && !sent.length'), true);
  await tab.evaluate('input().focus()');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[input().value, frame()?.getAttribute("src"), window.sent]'), [full, full, [full]]);
  await tab.evaluate('window.first = frame(); newTab().focus()');
  await key('Enter');
  await tab.waitFor('views.readings().length === 2 && document.activeElement === input()');
  assert.equal(await tab.evaluate('!frame() && !input().value'), true);
  await type('www.example.org');
  await key('Enter');
  assert.equal(await tab.evaluate('frame()?.src'), 'https://www.example.org/');
  await tab.evaluate('document.querySelector("[aria-selected=true]").focus()');
  await key('Home');
  assert.equal(await tab.evaluate('frame() === first && input().value === first.src'), true);
  const saved = await tab.evaluate('sessionStorage.getItem("tilo-window-group")');
  assert.deepEqual(JSON.parse(saved).tabs.map(row => row.origin), ['https://example.com', 'https://www.example.org']);
  assert.doesNotMatch(saved, /guide|seeds|spring/);
  const before = await tab.evaluate('performance.timeOrigin');
  await tab.reload();
  await tab.waitFor(`performance.timeOrigin !== ${before} && !!document.body`);
  await tab.evaluate(start);
  await tab.waitFor('!!input() && !document.querySelector(".w-window-resume").disabled');
  assert.equal(await tab.evaluate('!document.querySelector("iframe") && !window.sent'), true);
  await tab.evaluate('document.querySelector(".w-window-resume").focus()');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('window.sent'), ['https://example.com/']);
});

test('Browser leaves composition, app replacements and withdrawn edits unsubmitted', async t => {
  const {tab, type, key} = await browserTabs(t);
  await tab.evaluate(`input().focus(); input().addEventListener('keydown', e => { window.composing = e.isComposing; }, {once:true})`);
  await tab.send('Input.imeSetComposition', {text:'example.com', selectionStart:11, selectionEnd:11});
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', code:'Enter', windowsVirtualKeyCode:13});
  assert.equal(await tab.evaluate('composing && !window.sent && !frame()'), true);
  await tab.send('Input.imeSetComposition', {text:'', selectionStart:0, selectionEnd:0});
  for (const event of [false, true]) {
    await type('example.com');
    await tab.evaluate(`input().value = "https://other.example.org/";
      if (${event}) input().dispatchEvent(new InputEvent("input", {bubbles:true}))`);
    await key('Enter');
    assert.equal(await tab.evaluate('!window.sent && !frame()'), true);
  }
  await type('example.com');
  await tab.evaluate('window.phase = "admitting"; update()');
  await key('Enter');
  assert.equal(await tab.evaluate('!window.sent && !frame()'), true);
  await tab.evaluate('window.phase = "ready"; update()');
  await tab.waitFor('views.readings().length === 1');
  await type('example.org/corrected');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('window.sent'), ['https://example.org/corrected']);
});

test('only the live Browser editor can cancel a draft and it never takes focus back from another control', async t => {
  const {tab, type, key} = await browserTabs(t);
  await tab.evaluate(`window.cancels = [];
    window.cancelDraft = cmd => {
      cancels.push(cmd.key);
      if (window.refuse) return {ok:false};
      if (window.moveAway) newTab().focus();
      return {ok:true, body:input().outerHTML};
    };
    input().setAttribute('value','Garden'); true`);
  await type('Unsaved');
  await tab.evaluate('window.refuse = true');
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[cancels, input().value, document.activeElement === input()]'), [['start'],'Unsaved',true]);
  await tab.evaluate('window.refuse = false; window.moveAway = true');
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[cancels, input().value, document.activeElement === newTab()]'),
    [['start','start'],'Garden',true]);
  await type('Different');
  await tab.evaluate('window.moveAway = false; recheck()');
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[cancels.length, input().value, !window.sent, !frame()]'), [2,'Different',true,true]);
  await tab.evaluate('answer(true)');
  await tab.waitFor('!newTab().disabled');
  await tab.evaluate('newTab().focus()');
  await key('Enter');
  await tab.waitFor('views.readings().length === 2 && document.activeElement === input()');
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[cancels.length, input().value, document.activeElement === input(), !window.sent]'),
    [2,'',true,true]);
});

test('Browser address completion leaves other fields and apps alone', async t => {
  const {tab, key} = await browserTabs(t);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const other = input().cloneNode();
    other.dataset.k = 'find';
    input().after(other);
    const container = document.body.appendChild(document.createElement('main'));
    mountTilolangApp({container, appDir:'apps/tl/tasks', client:{onChanges() {}}});
  })()`);
  await tab.waitFor('!!document.querySelector("main input")');
  for (const selector of ['input[data-k="find"]', 'main input']) {
    await tab.evaluate(`document.querySelector('${selector}').focus()`);
    await tab.send('Input.insertText', {text:'example.com'});
    await key('Enter');
  }
  assert.deepEqual(await tab.evaluate('window.sent'), ['example.com', 'example.com']);
  assert.equal(await tab.evaluate('!!frame()'), false);
});

test('Browser never guesses a site from an app update, local name, search or stale submission', async t => {
  const {tab, type, key} = await browserTabs(t);
  for (const value of ['example.com search', 'printer', 'localhost', 'shop.local', 'host.lan', 'printer.home.arpa',
    '127.0.0.1', '127.1', '[::1]', 'mailto:a@example.com', 'a@example.com', '//example.com', 'file:///example.com',
    'docs/file.txt', 'docs?q=example.com', 'host#example.com', 'broken..com', '-host.com', 'site.com:bad', 'site.com\\other']) {
    await type(value);
    await key('Enter');
    assert.deepEqual(await tab.evaluate('[sent.at(-1), !!frame()]'), [value, false], value);
  }
  await type('example.com');
  await tab.evaluate('input().dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
  assert.deepEqual(await tab.evaluate('[sent.at(-1), !!frame()]'), ['example.com', false]);
  await type('example.org');
  await tab.evaluate('input().value = "other.com"');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[sent.at(-1), !!frame()]'), ['example.com', false]);
  await type('example.com');
  await tab.evaluate('window.destination = "https://other.com/"');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[sent.at(-1), !!frame()]'), ['https://example.com', false]);
  await tab.evaluate('delete window.destination');
  await type('example.org/corrected');
  await key('Enter');
  assert.equal(await tab.evaluate('frame()?.src'), 'https://example.org/corrected');
  await type('example.com');
  await tab.evaluate('window.rebind = true; window.sent = []');
  await key('Enter');
  assert.deepEqual(await tab.evaluate('[input().dataset.record, sent, !!frame()]'), ['other', [], false]);
});

test('a parked Browser tab keeps the embedded scroll and form without receiving input', {timeout:15000}, async t => {
  const requests = [];
  const site = createServer((request, response) => {
    requests.push(request.url);
    response.writeHead(200, {'Content-Type':'text/html', 'Cache-Control':'no-store'});
    // Only this synthetic page observes its own viewport and form.
    response.end(`<!doctype html><body style="margin:0;height:3500px">
      <input style="position:fixed;top:20px">
      <script>
        addEventListener('message', event => {
          if (event.source !== parent) return;
          parent.postMessage([event.data, scrollY, innerHeight,
            document.querySelector('input').value], '*');
        });
        parent.postMessage('ready', '*');
      </script>`);
  });
  await new Promise(resolve => site.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => site.close(resolve)));
  const {tab, type, key} = await browserTabs(t, 'allow-scripts allow-forms allow-popups');
  await tab.evaluate(`document.body.style.cssText = 'display:flex;height:620px';
    document.head.appendChild(document.createElement('style')).textContent =
      '.w-webview-frame {height:450px;width:100%}';
    window.onmessage = event => {
      if (event.data === 'ready' && event.source === frame()?.contentWindow) window.original = frame();
    }; true`);
  await type('http://127.0.0.1:' + site.address().port + '/garden');
  await key('Enter');
  await t.waitFor(async () => assert.equal(await tab.evaluate('!!window.original'), true));
  const read = () => tab.evaluate(`new Promise(resolve => {
    function receive(event) {
      if (event.source !== original.contentWindow) return;
      removeEventListener('message', receive);
      resolve(event.data.slice(1));
    }
    addEventListener('message', receive);
    original.contentWindow.postMessage('read', '*');
  })`);
  assert.deepEqual(await read(), [0,450,'']);
  const click = async selector => {
    const point = await tab.evaluate(`(() => {
      const r = ${selector}.getBoundingClientRect();
      return {x:r.x + Math.min(30,r.width/2), y:r.y + Math.min(27,r.height/2)};
    })()`);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1,
        buttons:type === 'mousePressed' ? 1 : 0});
    }
    return point;
  };
  await tab.send('Page.captureScreenshot', {format:'png'});
  const point = await click('frame()');
  await tab.send('Input.insertText', {text:'Garden'});
  await tab.send('Input.dispatchMouseEvent', {type:'mouseWheel', ...point, deltaX:0, deltaY:5000});
  const bottom = [3050,450,'Garden'];
  await t.waitFor(async () => assert.deepEqual(await read(), bottom));
  await click('newTab()');
  await tab.waitFor('!frame() && document.activeElement === input()');
  await tab.send('Input.insertText', {text:'Local draft'});
  assert.equal(await tab.evaluate(`original.isConnected && !original.matches(':focus')
    && !document.elementFromPoint(${point.x},${point.y})?.isSameNode(original)`), true);
  await click('document.querySelector("[role=tab]")');
  await tab.waitFor('frame() === original');
  await tab.send('Page.captureScreenshot', {format:'png'});
  assert.deepEqual(await read(), bottom);
  assert.equal(await tab.evaluate('scrollY'), 0);
  assert.deepEqual(requests, ['/garden']);
});

test('the web desktop keeps each submitted page with its own tab and forgets withdrawn sources', async t => {
  const {tab, key, submit} = await browserTabs(t);
  await submit('first');
  await submit('second');
  await tab.evaluate('window.original = frame(); newTab().click(); newTab().focus()');
  assert.equal(await tab.evaluate('views.readings().length'), 1);
  await key('Enter');
  await tab.waitFor('views.readings().length === 2 && document.activeElement === input()', {timeout:5000});
  assert.equal(await tab.evaluate('input().value'), '');
  await submit('third');
  await tab.evaluate('document.querySelector("[aria-selected=true]").focus()');
  await key('Home');
  assert.equal(await tab.evaluate('original === frame() && frame().src.endsWith("?second")'), true);
  await tab.evaluate('document.querySelector(".w-window-step button").focus()');
  await key('Enter');
  await tab.waitFor('frame()?.src.endsWith("?first")', {timeout:5000});
  const names = await tab.evaluate('views.readings().map(tab => tab.title)');
  assert.equal(new Set(names).size, 2);
  assert.doesNotMatch(names.join(' '), /first|second|third/);
  assert.equal(await tab.evaluate('Object.values(sessionStorage).some(value => /index.html|first|second|third/.test(value))'), false);
  await tab.evaluate('window.phase = "admitting"; update()');
  assert.equal(await tab.evaluate('newTab().disabled && !views.readings().length'), true);
  await tab.evaluate('window.phase = "ready"; update()');
  await tab.waitFor('views.readings().length === 2', {timeout:5000});
  await tab.evaluate('window.withdraw = true; views.setVisible(false); views.setVisible(true)');
  assert.equal(await tab.evaluate('!frame() && document.querySelector(".w-window-step button").disabled'), true);
  await tab.evaluate('access([{app:"workspace/access",reason:"refused"}])');
  assert.deepEqual(await tab.evaluate('[views.readings().length, document.querySelectorAll("iframe").length, sessionStorage.length]'), [0,0,0]);
});

test('revoking membership discards a parked page even while a different app is in front', async t => {
  const {tab, key, submit} = await browserTabs(t);
  await submit('garden');
  await tab.evaluate('window.parked = frame(); newTab().focus()');
  await key('Enter');
  await tab.waitFor('!frame() && document.activeElement === input()');
  await tab.evaluate('views.setVisible(false); recheck(); answer(false)');
  await tab.waitFor('!parked.isConnected');
  await tab.evaluate('views.setVisible(true)');
  assert.deepEqual(await tab.evaluate('[views.readings().length, document.querySelectorAll("iframe").length, sessionStorage.length, sent.length]'),
    [0,0,0,1]);
});

test('Browser tabs stay in reach across a resize without taking focus or undoing a scroll', async t => {
  const {tab, key, submit} = await browserTabs(t);
  const settle = () => tab.evaluate('new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))');
  const resize = async width => {
    await tab.send('Emulation.setDeviceMetricsOverride', {width, height:640, deviceScaleFactor:1, mobile:false});
    await settle();
  };
  await resize(1500);
  await tab.evaluate(`(() => {
    window.strip = document.querySelector('.w-window-tabs');
    window.selected = () => strip.querySelector('[aria-selected=true]');
    window.inReach = () => [...selected().parentElement.children].every(button => {
      const box = button.getBoundingClientRect();
      return button.contains(document.elementFromPoint(box.x + box.width/2, box.y + box.height/2));
    });
  })()`);
  for (let count = 2; count <= 5; count++) {
    await tab.evaluate('newTab().focus()');
    await key('Enter');
    await tab.waitFor('views.readings().length === ' + count + ' && document.activeElement === input()', {timeout:5000});
  }
  await submit('fifth');
  await tab.evaluate('window.page = frame(); input().focus(); input().setSelectionRange(2, 5)');
  await resize(390);
  assert.deepEqual(await tab.evaluate('[inReach(), document.activeElement === input(), input().selectionStart, input().selectionEnd, page === frame()]'),
    [true, true, 2, 5, true]);
  await tab.evaluate('strip.scrollLeft = 0');
  await settle();
  await resize(360);
  assert.deepEqual(await tab.evaluate('[strip.scrollLeft, inReach()]'), [0, false]);
  await tab.evaluate('selected().focus({preventScroll:true})');
  await key('Delete');
  await settle();
  assert.deepEqual(await tab.evaluate('[views.readings().length, document.activeElement === selected(), inReach(), page.isConnected]'),
    [4, true, true, false]);
});

test('a reloaded tab group requires the same device, person, host, workspace and live permission', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const field = '<input class="w-input" data-record="page" data-k="start" data-submit="1" data-a="edit">';
    export function web_open_app(_, dir) {
      return JSON.stringify({ok:true, handle:1, body:dir === 'apps/tl/browser' ? field : ''});
    }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.event !== 'submit') return '{"ok":true}';
      const page = '<div class="w-webview"><iframe class="w-webview-frame" sandbox src="' + cmd.value + '"></iframe></div>';
      return JSON.stringify({ok:true, body:field + page});
    }
  `);
  const mount = variant => tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    const change = ${JSON.stringify(variant)};
    const workspace = change === 'workspace' ? 'other' : 'garden';
    const person = change === 'person' ? 'other' : 'member';
    const retired = new AbortController();
    window.signOut = () => retired.abort();
    const peer = {
      userPublicKey:person, workspace, resourceScope:{workspace, origin:location.origin,
        hostDevice:change === 'host' ? 'other' : 'host'},
      getSnapshot:() => ({phase:'ready',deviceId:change === 'device' ? 'other' : 'device',
        health:{transport:{authenticated:true,phase:'connected'}}}),
      actions:{retired:retired.signal, async read(app, record) {
        if (app !== 'tilo.workspace' || record !== 'workspace/members') return null;
        if (change === 'denied') throw new Error('refused');
        return {records:[{value:{people:[
          {actor:{member:{person:'someone'}},role:'owner',removed:false},
          {actor:{member:{person}},role:change === 'viewer' ? 'viewer' : 'editor',removed:change === 'removed'},
        ]}}]};
      }},
    };
    sessionStorage.setItem('tilo-active-app','browser');
    mountWebShell({peer});
  })()`);
  const bar = 'document.querySelector(".w-window-bar")';
  const resume = 'document.querySelector(".w-window-resume")';
  await mount('');
  await tab.waitFor('!!document.querySelector(".w-window-panel input") && !' + bar + '.hidden', {timeout:5000});
  await tab.evaluate(`(() => {
    const field = document.querySelector('.w-window-panel input');
    field.focus();
    field.value = location.origin + '/index.html?marker#section';
  })()`);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Enter'});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter'});
  await tab.waitFor('!!document.querySelector("iframe[src]")', {timeout:5000});
  const kept = await tab.evaluate('sessionStorage.getItem("tilo-window-group")');
  assert(kept && !kept.includes('marker') && !kept.includes('section'));
  for (const change of ['', 'person', 'host', 'device', 'workspace', 'denied', 'viewer', 'removed']) {
    const before = await tab.evaluate(`sessionStorage.setItem('tilo-window-group', ${JSON.stringify(kept)}); performance.timeOrigin`);
    await tab.send('Page.reload', {ignoreCache:true});
    await tab.waitFor(`performance.timeOrigin !== ${before} && !!document.body`, {timeout:5000});
    await mount(change);
    await tab.waitFor('!!document.querySelector(".w-window-panel input")', {timeout:5000});
    const result = await tab.evaluate(`[!${bar}.hidden, !${resume}.hidden, !!document.querySelector("iframe[src]")]`);
    assert.deepEqual(result, [!['denied','viewer','removed'].includes(change), !change, false], change);
    if (!change) {
      await tab.evaluate(`${resume}.click()`);
      assert.equal(await tab.evaluate('!!document.querySelector("iframe[src]")'), false);
      await tab.evaluate('signOut()');
      assert.equal(await tab.evaluate('sessionStorage.getItem("tilo-window-group")'), null);
    }
  }
});

test('hour grid tracks local midnight and keeps the reader at the same hour during zoom', async t => {
  const tab = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const result = await tab.evaluate(`(async()=>{
    const {refreshTimeWidgets} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div class="w-timeline-grid" data-now-zone="America/New_York" data-period="2026-06-30" ' +
      'data-offset="480" style="--hour-h:60px;--days:2;height:360px">' +
      '<div class="w-timeline-head"><div></div>' + ['2026-06-30','2026-07-01'].map(day =>
        '<div class="w-timeline-date"><time datetime="'+day+'"></time></div>').join('') + '</div>' +
      '<div class="w-timeline-body"><div>' + '<div class="w-timeline-hour"></div>'.repeat(24) + '</div>' +
      ['2026-06-30','2026-07-01'].map(day =>
        '<div class="w-timeline-col" data-day="'+day+'"><div class="w-timeline-now" hidden></div></div>').join('') +
      '</div></div>';
    const grid = document.querySelector('.w-timeline-grid');
    const tick = time => refreshTimeWidgets(document.body, 'en-US', Date.parse(time));
    const read = () => {
      const line = document.querySelector('.w-timeline-now:not([hidden])');
      return [line.parentElement.dataset.day, document.querySelector('time[aria-current]').dateTime,
        Math.round(line.getBoundingClientRect().top-line.parentElement.getBoundingClientRect().top),grid.scrollTop];
    };
    const wait = tick('2026-07-01T03:59:59.900Z');
    const before = read();
    grid.scrollTop = 600;
    tick('2026-07-01T04:00:00Z');
    const after = read();
    grid.style.setProperty('--hour-h','90px');
    tick('2026-07-01T05:30:00Z');
    const zoom = read();
    tick('2026-07-03T05:30:00Z');
    return [wait,before,after,zoom,document.querySelectorAll('.w-timeline-now:not([hidden]),time[aria-current]').length];
  })()`);
  assert.deepEqual(result, [100,['2026-06-30','2026-06-30',1439,480],
    ['2026-07-01','2026-07-01',0,600],['2026-07-01','2026-07-01',135,900],0]);
});

test('resource drops use the live source and the highlighted target in this app', async t => {
  const tab = await fixture(t, `
    export default function init() { window.ops = []; }
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-drag-source" draggable="true" data-k="track" data-resource="tl:music:1">Song</div>' +
        '<div class="w-drop-target" data-drop-ev="drop" data-k="playlist"><span>Playlist</span></div>'});
    }
    export function web_act(_, raw) { window.ops.push(JSON.parse(raw)); return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/music',appId:'so.tilo.music',client:{onChanges(){return ()=>{};}},onReady}));
    const song = document.querySelector('.w-drag-source');
    const list = document.querySelector('.w-drop-target');
    window.tryDrag = mode => {
      const dataTransfer = new DataTransfer();
      const box = list.getBoundingClientRect();
      const fire = (node, type) => node.dispatchEvent(new DragEvent(type, {bubbles:true, cancelable:true,
        dataTransfer, clientX:box.left + 12, clientY:box.top + 7}));
      fire(song, 'dragstart');
      fire(list.firstChild, 'dragover');
      const lit = list.hasAttribute('data-over');
      if (mode === 'cancel') fire(song, 'dragend');
      if (mode === 'external') dataTransfer.clearData();
      if (mode === 'changed') song.dataset.resource = 'tl:music:2';
      if (mode === 'retargeted') list.dataset.k = 'other';
      fire(list.firstChild, 'drop');
      fire(song, 'dragend');
      list.dataset.k = 'playlist';
      song.dataset.resource = 'tl:music:1';
      return [lit, list.hasAttribute('data-over')];
    };
  })()`);
  for (const mode of ['cancel','external','changed','retargeted','valid']) {
    assert.deepEqual(await tab.evaluate(`tryDrag('${mode}')`), [true,false]);
  }
  await tab.waitFor('ops.length > 0');
  assert.deepEqual(await tab.evaluate('ops.map(o => [o.event,o.source,o.key,o.value])'),
    [['drop','track','playlist',[12,7]]]);
});

test('a split drag follows the workspace and cancels when a pane closes', async t => {
  const tab = await fixture(t, `
    export default function init() { window.ops = []; window.opened = []; }
    export function web_open_app(_, root, options) {
      const handle = opened.push(JSON.parse(options).dragWorkspace);
      const body = handle === 1
        ? '<div class="w-drag-source" draggable="true" data-k="song" data-resource="tl:music:1">Song</div>'
        : '<div class="w-drop-target" data-drop-ev="drop" data-k="queue">Queue</div>';
      return JSON.stringify({ok:true,handle,body});
    }
    export function web_act(handle, raw) { ops.push([handle, JSON.parse(raw)]); return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const client = {workspace:'studio',peer:{userPublicKey:'ada'},onChanges(){return ()=>{};}};
    async function pane(client) {
      const container = document.body.appendChild(document.createElement('section'));
      return new Promise(resolve => {
        const app = mountTilolangApp({client,container,appDir:'apps/tl/music',appId:'so.tilo.music',
          onReady(){resolve(app);}});
      });
    }
    const left = await pane(client), right = await pane(client), separate = await pane({...client});
    const song = left.surface.querySelector('.w-drag-source');
    window.transfer = mode => {
      const queue = (mode === 'separate' ? separate : right).surface.querySelector('.w-drop-target');
      const dataTransfer = new DataTransfer();
      const fire = (node, type) => node.dispatchEvent(new DragEvent(type, {bubbles:true,cancelable:true,dataTransfer}));
      fire(song,'dragstart');
      fire(queue,'dragover');
      const lit = queue.hasAttribute('data-over');
      if (mode === 'switch') client.workspace = 'home';
      if (mode === 'cancel') fire(song,'dragend');
      if (mode === 'close') left.dispose();
      fire(queue,'drop');
      fire(song,'dragend');
      client.workspace = 'studio';
      return [lit,queue.hasAttribute('data-over'),song.hasAttribute('data-dragging')];
    };
  })()`);
  assert.deepEqual(await tab.evaluate('opened'), ['studio','studio','studio']);
  for (const mode of ['separate','switch','cancel','valid','close']) {
    assert.deepEqual(await tab.evaluate(`transfer('${mode}')`), [mode !== 'separate',false,false]);
  }
  assert.deepEqual(await tab.evaluate('ops.map(([h,c])=>[h,c.sourceHandle,c.source,c.key,c.event])'),
    [[2,1,'song','queue','drop']]);
});

test('a channel keeps both activity reviews in one layout when the workspace drawer opens', async t => {
  const review = key => `<div class="w-menu-wrap w-catch-up">
    <button class="w-change-mark" data-a="menu_toggle" data-k="${key}">${key}</button></div>`;
  const header = (lead, key) => `<header class="w-nav-head"><div class="w-nav-head-lead">${lead}</div>
    <div class="w-nav-actions">${review(key)}<details class="w-overflow-menu"><summary>More</summary>
    <div class="w-menu-popup"><button>${key} actions</button></div></details></div></header>`;
  const body = `<div class="w-nav-shell has-sidebar"><div class="w-nav-columns">
    <aside class="w-nav-sidebar"><div class="w-nav-pane-body">Channels</div></aside>
    <main class="w-nav-main">${header('<button data-a="toggle_sidebar" class="w-sidebar-toggle">Channels</button>', 'Workspace')}
    <div class="w-nav-content"><div class="w-nav-shell"><div class="w-nav-columns"><main class="w-nav-main">
      ${header('<button data-a="back" aria-label="Back"><span>Back</span></button><h1 class="w-nav-title">Design</h1>', 'Channel')}
      <div class="w-nav-content">Messages</div>
    </main></div></div></div></main></div></div>`;
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_act(_, raw){const {kind,key}=JSON.parse(raw);window.commands.push([kind,key]);return web_open_app()}
    export function web_close_app(){}
  `);
  await tab.send('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    window.commands=[];
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/chat',
      appId:'so.tilo.chat',client:{onChanges(){return ()=>{};}},onReady}));
    document.querySelector('.w-nav-head .w-change-mark').click();
    document.querySelector('.w-sidebar-toggle').click();
    document.querySelector('.w-nav-sidebar .w-change-mark').click();
    return [document.querySelectorAll('.w-nav-head').length,document.querySelector('.has-sidebar').dataset.drawerOpen,
      window.commands,[...document.querySelectorAll('.w-menu-popup button')].map(b=>b.textContent)];
  })()`);
  assert.deepEqual(result,[1,'true',[['menu_toggle','Channel'],['menu_toggle','Workspace']],['Channel actions','Workspace actions']]);
});

test('an opened playlist has one header with Back, search and both menus', async t => {
  const menu = name => `<details class="w-overflow-menu"><summary>More</summary>
    <div class="w-menu-popup"><button data-ev="press" data-k="${name}">${name}</button></div></details>`;
  const body = `<div class="w-nav-shell has-sidebar"><div class="w-nav-columns"><main class="w-nav-main">
    <header class="w-nav-head"><div class="w-nav-head-lead"><button class="w-sidebar-toggle"></button>
      <h1 class="w-nav-title">Mixtapes</h1></div><div class="w-nav-actions">
      <button data-a="search"></button>${menu('Source')}</div></header>
    <div class="w-nav-content"><div class="w-nav-shell"><div class="w-nav-columns"><main class="w-nav-main">
      <header class="w-nav-head"><div class="w-nav-head-lead"><button data-a="back"><span>Back</span></button>
        <h1 class="w-nav-title">Sunday</h1></div><div class="w-nav-actions">${menu('Cover')}</div></header>
      <div class="w-nav-content"><h2 class="w-text role-title">Sunday</h2></div>
    </main></div></div></div></main></div></div>`;
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:${JSON.stringify(body)}})}
    export function web_act(_, raw){window.action=JSON.parse(raw).kind;return web_open_app()}
    export function web_close_app(){}
  `);
  const state = await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    await new Promise(onReady=>mountTilolangApp({container:document.body,appDir:'apps/tl/music',
      appId:'so.tilo.music',client:{onChanges(){return ()=>{};}},onReady}));
    document.querySelector('[data-a="back"]').click();
    const head = document.querySelector('.w-nav-head');
    return [window.action,document.querySelectorAll('.w-nav-head').length,
      head.querySelector('[data-a="back"]').textContent,!!head.querySelector('[data-a="search"]'),
      [...head.querySelectorAll('.w-menu-popup button')].map(b=>b.textContent)];
  })()`);
  assert.deepEqual(state,['back',1,'Mixtapes',true,['Cover','Source']]);
});

test('wrapped headings commit a single line and outline folds survive a task update', async t => {
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  const html = `<div class="w-page" style="width:280px">
    <textarea class="w-input title" rows="1" data-single-line data-autogrow data-k="name" data-a="edit"></textarea>
    <textarea class="w-block-editor"></textarea>
    <div class="w-tree" data-k="tree">
      <div class="w-tree-node" tabindex="0" data-k="a" aria-expanded="true" aria-level="1">
        <span class="w-tree-fold"></span>Outline</div>
      <div class="w-tree-node" tabindex="0" data-k="b" data-depth="1" aria-level="2">Quotes</div>
      <div class="w-tree-node" tabindex="0" data-k="c" aria-level="1">
        <input type="checkbox" class="w-row-check" data-a="fire" data-ev="check" data-k="c" data-stop-prop="true">Draft</div>
    </div></div>`;
  const tab = await fixture(t, `
    const body = ${JSON.stringify(html)};
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body, css:${JSON.stringify(css)}});
    }
    export function web_act(h, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.event === 'check') return JSON.stringify({ok:true, body:body.replace('Draft','Revised')});
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/tasks', appId:'so.tilo.tasks', onReady}));
    window.titleField = pane.surface.querySelector('.title');
    titleField.focus();
  })()`);
  const text = 'Release notes\n' + 'testing the editor '.repeat(5);
  await tab.send('Input.insertText', {text});
  assert.equal(await tab.evaluate('titleField.value'), text.replace('\n', ' '));
  assert.equal(await tab.evaluate('titleField.clientHeight > 50 && titleField.scrollWidth <= titleField.clientWidth'), true);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Enter',code:'Enter'});
  assert.equal(await tab.evaluate("document.activeElement.matches('.w-block-editor')"), true);
  await tab.evaluate(`pane.surface.querySelector('.w-tree-fold').click()`);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'ArrowDown'});
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:' ',code:'Space'});
  await tab.waitFor("pane.surface.textContent.includes('Revised')");
  assert.equal(await tab.evaluate("pane.surface.querySelector('[data-k=b]').getClientRects().length"), 0);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'ArrowUp'});
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'ArrowRight'});
  assert.equal(await tab.evaluate("pane.surface.querySelector('[data-k=b]').getClientRects().length"), 1);
});

test('preview motion follows selection and leaves live updates and reduced motion alone', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() { return JSON.stringify({ok:true, handle:1, body:'<div></div>'}); }
    export function web_set_reading(handle, key, body) { return JSON.stringify({ok:true, body}); }
    export function web_close_app() {}
  `);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    let app;
    await new Promise(onReady => { app = mountTilolangApp({container:document.body,
      appDir:'apps/tl/files', appId:'so.tilo.file-explorer',onReady}); });
    window.showFile = (path, text = path) => app.setReading('files',
      '<div class="w-swapped" data-k="preview" data-swap="' + path + '" data-swap-ms="210">' +
      '<div class="w-scroll" style="height:60px;overflow:auto"><div style="height:800px">' + text + '</div></div></div>');
    showFile('a');
    window.preview = app.surface.querySelector('.w-swapped');
    showFile('b');
    const quiet = !preview.getAnimations().length;
    const pane = preview.firstElementChild;
    pane.scrollTop = 170;
    preview.click();
    showFile('b', 'Updated text');
    const held = pane.scrollTop === 170 && !preview.getAnimations().length;
    showFile('c');
    const first = preview.getAnimations()[0];
    const reset = pane.scrollTop === 0 && first?.effect.getTiming().duration === 210;
    showFile('c', 'More');
    const continued = preview.getAnimations()[0] === first;
    showFile('d');
    return {quiet,held,reset,continued,interrupted:first?.playState === 'idle' &&
      preview.getAnimations().length === 1 && preview.textContent === 'd'};
  })()`);
  assert.deepEqual(result, {quiet:true,held:true,reset:true,continued:true,interrupted:true});
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  assert.equal(await tab.evaluate(`(() => {
    preview.click();
    showFile('e');
    return preview.getAnimations().length === 0 && preview.textContent === 'e';
  })()`), true);
});

test('a list tells the rows on screen once a frame, and nothing for rows added above them', async t => {
  const tab = await fixture(t, `
    window.actions = [];
    const rows = (prefix, count) => Array.from({length: count}, (_, at) =>
      '<div class="w-list-item" data-k="list/' + prefix + at + '" data-row="' + prefix + at + '" style="height:20px">' + at + '</div>').join('');
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-scroll" data-k="body" style="height:200px;overflow-y:auto">' +
        '<div class="w-vlist" role="list" data-k="list" data-in-view style="display:block">' + rows('r', 10000) + '</div></div>'});
    }
    export function web_act(handle, raw) {
      const {event,key,value} = JSON.parse(raw);
      window.actions.push([event,key,value ?? null]);
      return JSON.stringify({ok:true});
    }
    export function web_close_app() {}
  `);
  assert.deepEqual(await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => {
      window.pane = mountTilolangApp({
        container: document.body, appDir: 'apps/tl/files', appId: 'so.tilo.files',
        client: {onChanges() { return () => {}; }}, onReady,
      });
    });
    const frames = count => new Promise(done => {
      const step = left => left ? requestAnimationFrame(() => step(left - 1)) : done();
      step(count);
    });
    await frames(3);
    const opened = actions.splice(0);
    const scroller = document.querySelector('.w-scroll');
    // Two steps of the wheel before a frame are one frame: told once, of where it landed.
    scroller.scrollTop = 4000 * 20;
    scroller.scrollTop = 5000 * 20;
    await frames(3);
    const reading = actions.splice(0);
    // Someone else adds fifty rows above: the page keeps the rows read where they stand.
    const added = Array.from({length: 50}, (_, at) =>
      '<div class="w-list-item" data-k="list/a' + at + '" data-row="a' + at + '" style="height:20px">a</div>').join('');
    document.querySelector('.w-vlist').insertAdjacentHTML('afterbegin', added);
    scroller.dispatchEvent(new Event('scroll'));
    await frames(3);
    const above = actions.splice(0);
    const kept = scroller.scrollTop;
    pane.dispose();
    return {opened, reading, above, kept};
  })()`), {
    opened: [['in_view', 'list', ['r0', 'r9']]],
    reading: [['in_view', 'list', ['r5000', 'r5009']]],
    above: [],
    kept: 5050 * 20,
  });
});

test('dock and switcher share a local layout picture and clear on revocation without a rerender', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      const picture = '<canvas data-window-picture="note" width="320" height="200"></canvas>';
      return JSON.stringify({ok:true, handle:1, body:'<div>'+picture+'</div><span>'+picture+'</span>'});
    }
    export function web_set_reading() { return JSON.stringify({ok:true}); }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const source = document.body.appendChild(document.createElement('section'));
    source.style.cssText = 'width:320px;height:200px;--tilo-ground:white;--tilo-text:black';
    source.innerHTML = '<div style="display:contents"><p>Notes</p></div><input value="private">';
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/shell', appId:'so.tilo.shell', onReady,
      client:{workspace:'home',onChanges(){return ()=>{}}},
      windowSource:key => key === 'note' ? source : null,
    }));
    const canvases = [...pane.surface.querySelectorAll('canvas')];
    window.pixels = () => canvases.map(c => c.toDataURL());
    window.blank = pixels()[0];
    // Canvas pixels change without a DOM mutation.
    window.painted = (previous = blank) => new Promise(resolve => {
      const start = performance.now();
      function inspect() {
        if (pixels().every(value => value !== previous && value !== blank)) resolve(true);
        else if (performance.now() - start > 3000) resolve(false);
        else requestAnimationFrame(inspect);
      }
      inspect();
    });
    window.authorize = override => pane.setReading('session:windows', {all:[
      {key:'note',workspace_key:'home',preview:'live',elsewhere:false,...override}
    ]});
    window.change = () => source.querySelector('p').textContent += ' and reminders';
    authorize();
  })()`);
  assert.equal(await tab.evaluate('painted()'), true);
  assert.equal(await tab.evaluate('new Set(pixels()).size'), 1);
  await tab.evaluate('window.before = pixels()[0]; change()');
  assert.equal(await tab.evaluate('painted(before)'), true);
  for (const denied of [{preview:'withheld'}, {elsewhere:true}, {workspace_key:'away'}, {key:'unknown'}]) {
    assert.equal(await tab.evaluate(`authorize(${JSON.stringify(denied)}) && pixels().every(value => value === blank)`), true);
    await tab.evaluate('authorize()');
    assert.equal(await tab.evaluate('painted()'), true);
  }
  assert.equal(await tab.evaluate('pane.dispose(); pixels().every(value => value === blank)'), true);
});

test('hosted Assistant holds selected words across a rich reply patch until Latest', async t => {
  const tab = await hostedConversationFixture(t);
  for (const reduced of [true, false]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'},
    ]});
    const result = await tab.evaluate(`(async () => {
      const {followConversations, replacePageElement} = await import(window.hostedURL);
      const page = document.body;
      const update = window.updateConversation ??= followConversations(page);
      const paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
      page.innerHTML = '<div class="tilo-view" style="height:300px"><section data-w="Docked">' +
        '<main><div data-follow-end="true"><div style="height:720px"></div>' +
        '<p>The North inlet</p></div></main><footer style="height:40px"></footer>' +
        '<button class="tilo-jump-latest" inert>Latest</button></section></div>';
      const pane = page.querySelector('main'), jump = page.querySelector('button');
      const refresh = () => update('/thread/' + ${reduced});
      refresh();
      await paint();
      const start = pane.scrollTop;
      const selection = getSelection();
      const old = pane.querySelector('p');
      selection.setBaseAndExtent(old.firstChild, 15, old.firstChild, 4);
      const template = document.createElement('template');
      template.innerHTML = '<p>The <strong>North</strong> inlet<br>Second line<br>Third line</p>';
      replacePageElement(old, template.content.firstChild);
      refresh();
      await paint();
      const held = [selection.toString(), selection.focusNode.parentNode.tagName,
        start > 0 && pane.scrollTop === start, !jump.inert];
      jump.click();
      await paint();
      for (let i = 0; i < 40 && pane.scrollHeight - pane.clientHeight > pane.scrollTop + 1; i++) await paint();
      const returned = jump.inert && selection.isCollapsed && pane.scrollHeight - pane.clientHeight <= pane.scrollTop + 1;
      // Select from the previous paragraph into this one as the next words
      // appear, then change the words themselves. Never select the correction.
      const reply = pane.querySelector('p');
      const earlier = pane.querySelector("[data-follow-end] > div");
      earlier.textContent = 'Question';
      selection.setBaseAndExtent(earlier.firstChild, 3, reply.querySelector('strong').firstChild, 5);
      template.innerHTML = '<p>The North inlet<br>Second line<br>Third line continued</p>';
      replacePageElement(reply, template.content.firstChild);
      const crossed = selection.anchorNode === earlier.firstChild && selection.anchorOffset === 3 &&
        selection.focusNode === pane.querySelector('p').firstChild && selection.focusOffset === 9;
      template.innerHTML = '<p>The South inlet</p>';
      replacePageElement(pane.querySelector('p'), template.content.firstChild);
      return [...held, returned, crossed, selection.isCollapsed];
    })()`);
    assert.deepEqual(result, ['North inlet','P',true,true,true,true,true]);
  }
});

test('hosted readers can return to a moving reply above the draft and interrupt the trip', async t => {
  const tab = await hostedConversationFixture(t);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'},
    ]});
    await tab.send('Emulation.setDeviceMetricsOverride', {
      width:reduced ? 320 : 960,height:480,deviceScaleFactor:1,mobile:reduced,
    });
    const result = await tab.evaluate(`(async () => {
      const {followConversations} = await import(window.hostedURL);
      const page = document.body;
      const update = window.updateConversation ??= followConversations(page);
      const paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())));
      page.innerHTML = '<div class="tilo-view"><section data-w="Docked">' +
        '<main><div data-follow-end="true" style="height:3200px"></div></main>' +
        '<footer style="height:60px"><textarea></textarea></footer>' +
        '<button type="button" class="tilo-jump-latest" inert><svg class="tilo-glyph"></svg><span>Jump to latest</span></button>' +
        '</section></div>';
      const pane = page.querySelector('main'), jump = page.querySelector('button');
      const draft = page.querySelector('textarea');
      const atEnd = () => pane.scrollHeight - pane.clientHeight === pane.scrollTop;
      update('/thread/' + innerWidth);
      await paint();
      const opened = atEnd() && jump.inert;
      pane.scrollTop = 180;
      await paint();
      draft.parentElement.style.height = '122px';
      await paint();
      const box = jump.getBoundingClientRect();
      const fits = !jump.inert && box.bottom <= draft.getBoundingClientRect().top &&
        box.left >= 0 && box.right <= innerWidth && document.elementFromPoint(box.x+10,box.y+10).closest('button') === jump;
      jump.focus();
      jump.click();
      const keyboard = document.activeElement === pane && jump.inert;
      const instant = atEnd();
      await paint();
      pane.scrollTop = 143;
      await paint();
      const paused = pane.scrollTop === 143 && !jump.inert;
      draft.focus();
      jump.click();
      pane.firstChild.style.height = '3264px';
      update('/thread/' + innerWidth);
      const start = performance.now();
      while (!atEnd() && performance.now()-start < 1800) await paint();
      return {opened,fits,keyboard,instant,paused,landed:atEnd() && jump.inert && document.activeElement === draft};
    })()`);
    assert.deepEqual(result, {opened:true,fits:true,keyboard:true,instant:reduced,paused:true,landed:true});
  }
});

test('a captured dock grip shows the shell scale in the editor until release or cancellation', async t => {
  const tab = await dockFixture(t, '<div data-edge-handle></div><div class="w-drawing" data-k="size" ' +
    'data-drag-start data-drag data-drag-end data-drag-cancel data-hover aria-label="Resize dock" ' +
    'style="flex:none;width:16px;height:40px;touch-action:none"><svg width="16" height="40"></svg></div>');
  const mouse = (type, x, y) => tab.send('Input.dispatchMouseEvent', {
    type,x,y,button:'left',buttons:type==='mouseReleased'?0:1,clickCount:1,
  });
  const [x,y] = await tab.evaluate(`(() => {
    const b = document.querySelector('[data-k=size]').getBoundingClientRect();
    return [b.x+8,b.y+20];
  })()`);
  for (const cancel of [false,true]) {
    await mouse('mousePressed',x,y);
    await tab.waitFor("document.querySelector('.w-dock-label[data-sizing]')?.textContent === '125%'", {timeout:3000});
    await mouse('mouseMoved',x,y-36);
    await tab.waitFor("document.querySelector('.w-dock-label')?.textContent === '175%'", {timeout:3000});
    assert.ok(await tab.evaluate(`document.querySelector('.w-dock-label').getBoundingClientRect().bottom <
      document.querySelector('[data-k=size]').getBoundingClientRect().top`));
    if (cancel) await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
    await mouse('mouseReleased',x,y-36);
    assert.deepEqual(await tab.evaluate('window.gripEvents.splice(0)'),['drag_start','drag',cancel?'drag_cancel':'drag_end']);
    assert.equal(await tab.evaluate("!!document.querySelector('.w-dock-label[data-sizing]')"),false);
  }
});

test('Assistant reveals the first view of the current result, including refusals', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:
    '<!doctype html><div id="tilo-page" data-state="opening"><div class="tilo-state-wait">Opening Writer…</div></div>'});
  await tab.evaluate(`(async () => {
    const {conversationResults, resourceLinks} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    page.id = 'tilo-page';
    page.innerHTML = '<div class="tilo-view"><a data-resource="tl:so.tilo.word-processor:root/plan.html">Plan</a>' +
      '<a data-resource="tl:so.tilo.word-processor:root/notes.html">Notes</a></div>';
    resourceLinks(page, 'home');
    const results = conversationResults(page,{workspace:'home',app:'assistant'});
    addEventListener('popstate', results.restore);
    window.links = page.querySelectorAll('a');
    window.panel = () => document.querySelector('.tilo-result:not([inert])');
    window.frame = () => panel().querySelector('iframe');
    window.root = () => frame().contentDocument.getElementById('tilo-page');
    window.paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
  })()`);
  for (const reduced of [false, true]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width:reduced ? 390 : 1200,height:640,deviceScaleFactor:1,mobile:false});
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'},
    ]});
    const opening = () => tab.waitFor("panel()?.querySelector('[role=status]').textContent === 'Opening Writer…'", {timeout:5000});
    await tab.evaluate('links[0].click()');
    await opening();
    await tab.evaluate(`(() => {
      window.oldRoot = root();
      oldRoot.dataset.state = 'loading';
      oldRoot.firstChild.textContent = 'Loading workspace keys…';
    })()`);
    await tab.waitFor("panel().querySelector('[role=status]').textContent === 'Loading workspace keys…'");
    if (reduced) await tab.evaluate("panel().querySelector('.show-chat').click()");
    await tab.evaluate('links[1].click()');
    await opening();
    assert.equal(await tab.evaluate(`(async () => {
      oldRoot.removeAttribute('data-state');
      await paint();
      return panel().ariaBusy === 'true' && getComputedStyle(frame()).opacity === '0';
    })()`), true);
    const reveal = await tab.evaluate(`(async () => {
      const current = root();
      current.removeAttribute('data-state');
      current.innerHTML = '<textarea>Notes</textarea>';
      current.firstChild.focus();
      await Promise.resolve();
      const motion = frame().getAnimations();
      const moving = motion.some(a => a.transitionProperty === 'opacity');
      await Promise.allSettled(motion.map(a => a.finished));
      return [moving, getComputedStyle(frame()).opacity, panel().ariaBusy,
        frame().contentDocument.activeElement === current.firstChild];
    })()`);
    assert.deepEqual(reveal, [!reduced, '1', null, true]);
    if (reduced) await tab.evaluate("panel().querySelector('.show-chat').click()");
    await tab.evaluate('links[0].click()');
    await opening();
    if (reduced) await tab.evaluate("panel().querySelector('.show-chat').click()");
    await tab.evaluate(`(() => {
      root().dataset.state = 'refused';
      root().innerHTML = '<button>Try again</button>';
    })()`);
    await tab.waitFor("!panel().ariaBusy", {timeout:5000});
    if (reduced) {
      assert.equal(await tab.evaluate("getComputedStyle(frame()).visibility"), 'hidden');
      await tab.evaluate("panel().querySelector('.show-work').click()");
    }
    await tab.evaluate('Promise.allSettled(frame().getAnimations().map(a => a.finished)).then(() => true)');
    assert.equal(await tab.evaluate("!frame().inert && getComputedStyle(frame()).opacity === '1' && root().firstChild.offsetHeight > 0"), true);
    await tab.evaluate('history.back()');
    await tab.waitFor("!document.querySelector('.tilo-result')");
  }
});

test('Assistant follows the open document and keeps the split when switching results', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:'<!doctype html><textarea>Plan</textarea>'});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:1200,height:700,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {conversationResults, resourceLinks} = await import(window.hostedURL);
    history.replaceState({}, '', '/w/home/assistant/thread');
    const page = document.createElement('div');
    page.id = 'tilo-page';
    document.body.append(page);
    page.innerHTML = '<div class="tilo-view"><a data-resource="tl:so.tilo.word-processor:root/plan.html">Project</a>' +
      '<a data-resource="tl:so.tilo.word-processor:root/notes.html">Meeting</a></div>';
    resourceLinks(page, 'home');
    const results = conversationResults(page,{workspace:'home',app:'assistant'});
    window.refresh = results.refresh;
    addEventListener('popstate', results.restore);
    page.querySelector('a').click();
  })()`);
  const loaded = () => tab.waitFor("!!document.querySelector('.tilo-result:not([aria-busy]) iframe')");
  await loaded();
  assert.equal(await tab.evaluate(`(() => {
    window.panel = document.querySelector('.tilo-result');
    window.divider = panel.querySelector('[role=separator]');
    window.frame = panel.querySelector('iframe');
    const [plan, notes] = document.querySelectorAll('#tilo-page a');
    const open = panel.querySelector('a');
    if (!plan.hasAttribute('data-preview')) return false;
    frame.contentWindow.history.replaceState(null, '', '/w/another/writer/other');
    frame.dispatchEvent(new CustomEvent('tilo-view-change', {detail:'Other'}));
    if (open.href !== plan.href || frame.title !== 'Project') return false;
    frame.contentWindow.history.replaceState(null, '', notes.href);
    frame.dispatchEvent(new CustomEvent('tilo-view-change', {detail:'Team notes'}));
    if (plan.hasAttribute('data-preview') || open.href !== notes.href ||
        history.state.result.href !== notes.href || panel.querySelector('strong').textContent !== 'Team notes' ||
        panel.querySelector('.show-work').title !== 'Team notes') return false;
    notes.click();
    if (panel.querySelector('iframe') !== frame || history.state.result.label !== 'Team notes') return false;
    plan.click();
    return panel.isConnected && divider.isConnected && !frame.isConnected && plan.hasAttribute('data-preview');
  })()`), true);
  await loaded();
  assert.equal(await tab.evaluate(`(() => {
    const link = document.querySelector('#tilo-page a');
    const replacement = document.createElement('a');
    replacement.href = link.href;
    replacement.textContent = 'Plan';
    link.replaceWith(replacement);
    refresh();
    return replacement.hasAttribute('data-preview') && panel.querySelector('a').href === replacement.href;
  })()`), true);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:600,deviceScaleFactor:1,mobile:false});
  await tab.waitFor("document.querySelector('#tilo-page').inert && panel.offsetWidth === 320");
  for (const reduced of [false,true]) {
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-reduced-motion',value:reduced ? 'reduce' : 'no-preference'},
    ]});
    const motion = await tab.evaluate(`(async () => {
      const frame = panel.querySelector('iframe');
      const header = panel.querySelector('header');
      const settled = () => Promise.allSettled(frame.getAnimations().map(a => a.finished));
      await settled();
      const switchTo = async selector => {
        panel.querySelector(selector).click();
        const moving = frame.getAnimations().some(a => a.transitionProperty === 'opacity');
        await settled();
        return [moving, getComputedStyle(frame).visibility, header.offsetHeight];
      };
      return [await switchTo('.show-chat'),await switchTo('.show-work')];
    })()`);
    assert.deepEqual(motion, [[!reduced,'hidden',57],[!reduced,'visible',57]]);
  }
  await tab.evaluate('history.back()');
  await tab.waitFor("!document.querySelector('.tilo-result')");
  assert.equal(await tab.evaluate("document.activeElement.textContent === 'Plan' && !document.querySelector('[data-preview]')"), true);
});

test('hosted Assistant keeps a reference in view while the conversation rewraps beside a document', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:'<!doctype html><p>Survey</p>'});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:1120,height:640,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {conversationResults, followConversations} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    page.id = 'tilo-page';
    const paragraph = '<p>We compared the estimates for each week. The biggest change was in the second week, ' +
      'when most of the work moved from the survey into the final maps.</p>';
    page.innerHTML = '<div class="tilo-view"><section data-w="Docked"><main>' +
      '<div data-follow-end style="padding:20px;line-height:1.6">' + paragraph.repeat(24) +
      '<a href="/w/home/writer/plan.html">Survey</a>' + paragraph.repeat(28) +
      '</div></main><textarea>Unsent</textarea></section></div>';
    const results = conversationResults(page, {workspace:'home',app:'assistant'});
    addEventListener('popstate', () => results.restore());
    followConversations(page)(location.pathname);
    window.reference = page.querySelector('a');
    window.pane = page.querySelector('main');
    window.line = () => reference.getBoundingClientRect().top;
    reference.scrollIntoView({block:'center'});
  })()`);
  const paint = () => tab.evaluate('new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))');
  await paint();
  const start = await tab.evaluate('line()');
  assert.ok(start > 200 && start < 400);
  await tab.evaluate('reference.click()');
  await tab.waitFor("!!document.querySelector('.tilo-result:not([aria-busy]) iframe')");
  const resize = async key => {
    await tab.evaluate('document.querySelector(".tilo-result-divider").focus()');
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key,code:key});
    await paint();
  };
  for (const key of ['End','Home']) {
    assert.ok(Math.abs(await tab.evaluate('line()') - start) <= 1);
    const width = await tab.evaluate('pane.clientWidth');
    await resize(key);
    assert.notEqual(await tab.evaluate('pane.clientWidth'), width);
  }
  assert.ok(Math.abs(await tab.evaluate('line()') - start) <= 1);
  await tab.evaluate('history.back()');
  await tab.waitFor("!document.querySelector('#tilo-page[data-beside]')");
  await paint();
  assert.ok(Math.abs(await tab.evaluate('line()') - start) <= 1);
  await tab.evaluate('reference.click(); pane.scrollTop = 0');
  await paint();
  await resize('End');
  assert.equal(await tab.evaluate('pane.scrollTop'), 0);
  await tab.evaluate('pane.scrollTop = pane.scrollHeight');
  await paint();
  await resize('Home');
  assert.ok(await tab.evaluate('pane.scrollHeight - pane.clientHeight - pane.scrollTop <= 1'));
});

test('hosted Assistant returns to the chosen mention after a streaming reply replaces duplicate links', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:'<!doctype html><textarea>Survey</textarea>'});
  const size = width => tab.send('Emulation.setDeviceMetricsOverride',{width,height:620,deviceScaleFactor:1,mobile:false});
  await size(1120);
  await tab.evaluate(`(async () => {
    const {conversationResults, followConversations} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    page.id = 'tilo-page';
    const link = '<a href="/w/home/word-processor/tl%3Aso.tilo.word-processor%3Aroot%2Fplan.html">Survey</a>';
    const gap = '<p style="height:950px">More details</p>';
    page.innerHTML = '<div class="tilo-view"><section data-w="Docked"><main><div data-follow-end>' +
      link + gap + link + gap + '</div></main><textarea>Unsent</textarea></section></div>';
    const results = conversationResults(page, {workspace:'home',app:'assistant'});
    followConversations(page)(location.pathname);
    window.pane = page.querySelector('main');
    pane.querySelectorAll('a')[1].click();
    pane.firstChild.innerHTML = link + gap + link + gap + 'Still streaming';
    results.refresh();
    window.chosen = pane.querySelectorAll('a')[1];
    window.visible = () => document.activeElement === chosen && chosen.getBoundingClientRect().top >
      pane.getBoundingClientRect().top && chosen.getBoundingClientRect().bottom < pane.getBoundingClientRect().bottom;
  })()`);
  await tab.waitFor("!!document.querySelector('.tilo-result:not([aria-busy]) iframe')");
  assert.equal(await tab.evaluate(`(() => {
    window.editor = document.querySelector('iframe').contentDocument.querySelector('textarea');
    editor.value = 'Revised survey';
    document.querySelector('.expand-work').click();
    pane.scrollTop = 0;
    document.querySelector('.show-reference').click();
    return pane.querySelector('[data-preview]') === chosen;
  })()`), true);
  assert.equal(await tab.evaluate(`new Promise(resolve => {
    const start = performance.now();
    function check() {
      if (visible() || performance.now() - start > 3000) resolve(visible());
      else requestAnimationFrame(check);
    }
    check();
  })`), true);
  await size(390);
  await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await tab.waitFor("!!document.querySelector('.show-chat').offsetWidth");
  assert.equal(await tab.evaluate(`(() => {
    document.querySelector('.show-work').click();
    pane.scrollTop = 0;
    const chat = document.querySelector('.show-chat');
    chat.click();
    if (pane.scrollTop !== 0) return false;
    chat.click();
    return visible() && editor.isConnected && editor.value === 'Revised survey' &&
      document.querySelector('#tilo-page textarea').value === 'Unsent';
  })()`), true);
});

test('long Assistant result titles leave the document actions reachable at the narrowest split', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:'<!doctype html><p>Field notes</p>'});
  await tab.send('Emulation.setDeviceMetricsOverride',{width:930,height:640,deviceScaleFactor:1,mobile:false});
  await tab.evaluate(`(async () => {
    const {conversationResults} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    page.id = 'tilo-page';
    page.innerHTML = '<a href="/w/home/writer/plan.html">Estuary restoration survey — observations, estimates and field notes for the next year</a>';
    const results = conversationResults(page, {workspace:'home',app:'assistant'});
    addEventListener('popstate', results.restore);
    page.querySelector('a').click();
    window.preview = document.querySelector('.tilo-result');
  })()`);
  await tab.waitFor('!preview.hasAttribute("aria-busy")');
  assert.equal(await tab.evaluate('document.activeElement === preview'), true);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  await tab.evaluate("preview.querySelector('[role=separator]').focus()");
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'End',code:'End'});
  await tab.evaluate('Promise.all(preview.getAnimations().map(a=>a.finished)).then(()=>true)');
  for (const dir of ['ltr','rtl']) {
    assert.equal(await tab.evaluate(`(() => {
      document.documentElement.dir = '${dir}';
      const title = preview.querySelector('strong');
      const actions = [...preview.querySelectorAll('header > :is(a,button)')];
      return title.scrollWidth > title.clientWidth && title.clientWidth > 0 &&
        actions.length === 4 && actions.every(button => {
          const r = button.getBoundingClientRect();
          return r.left >= 0 && r.right <= innerWidth &&
            button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
        });
    })()`), true, dir);
  }
});

test('hosted Assistant keeps a live conversation and its draft while inspecting a workspace result', async t => {
  const tab = await hostedConversationFixture(t, {hostedResult:'<!doctype html><textarea>Project plan</textarea>'});
  const size = width => tab.send('Emulation.setDeviceMetricsOverride', {width,height:720,deviceScaleFactor:1,mobile:false});
  await size(1280);
  const opened = await tab.evaluate(`(async () => {
    const {conversationResults, followConversations, resourceLinks} = await import(window.hostedURL);
    history.replaceState({}, '', '/w/home/assistant/thread');
    const page = document.createElement('div');
    page.id = 'tilo-page';
    document.body.append(page);
    page.innerHTML = '<div class="tilo-view"><section data-w="Docked"><main><div data-follow-end>' +
      '<p style="height:270px">Earlier</p><a data-a="activate" aria-label="Project plan" ' +
      'data-resource="tl:so.tilo.word-processor:root/plan.html"><span>Budget and milestones</span></a>' +
      '<p style="height:1300px">More</p></div></main><textarea></textarea></section></div>';
    const results = conversationResults(page,{workspace:'home',app:'assistant'});
    window.reopens = 0;
    addEventListener('popstate', () => { if (!results.restore()) reopens++; });
    const follow = followConversations(page);
    follow(location.pathname);
    const link = page.querySelector('a'), draft = page.querySelector('textarea'), pane = page.querySelector('main');
    draft.value = 'Unsent follow-up';
    draft.setSelectionRange(2, 7);
    pane.scrollTop = 171;
    pane.dispatchEvent(new Event('scroll'));
    const click = (href, options = {}) => {
      link.href = href;
      let intercepted;
      document.addEventListener('click', event => {
        intercepted = event.defaultPrevented;
        event.preventDefault();
      }, {once:true});
      link.firstChild.dispatchEvent(new MouseEvent('click', {bubbles:true,cancelable:true,...options}));
      return intercepted;
    };
    const normal = ['/w/other/writer/plan.html','https://example.org/w/home/writer/plan.html',
      '/w/home/assistant/other','/w/home/writer','/w/home/writer/plan.html?pair=secret']
      .every(url => !click(url)) && !click('/w/home/writer/plan.html',{ctrlKey:true});
    window.kept = () => draft.isConnected && draft.value === 'Unsent follow-up' && draft.selectionStart === 2 &&
      draft.selectionEnd === 7 && pane.scrollTop === 171 && !reopens;
    window.reply = () => {
      page.querySelector('[data-follow-end]').append('Still streaming');
      follow(location.pathname);
    };
    resourceLinks(page, 'home');
    return normal && link.pathname === '/w/home/word-processor/tl%3Aso.tilo.word-processor%3Aroot%2Fplan.html' &&
      click(link.href) && document.querySelector('.tilo-result strong').textContent === 'Project plan';
  })()`);
  assert.equal(opened, true);
  const loaded = () => tab.waitFor("!!document.querySelector('.tilo-result:not([aria-busy]) iframe')");
  await loaded();
  assert.equal(await tab.evaluate("document.querySelector('iframe').contentDocument.querySelector('textarea').value"), 'Project plan');
  await tab.evaluate("Promise.all(document.querySelector('.tilo-result').getAnimations().map(a => a.finished)).then(() => true)");
  assert.equal(await tab.evaluate(`(() => {
    const page = document.querySelector('#tilo-page'), frame = document.querySelector('iframe');
    reply();
    frame.contentDocument.querySelector('textarea').value = 'Editing the plan';
    return kept() && !page.inert && page.clientWidth > 400 && frame.clientWidth > 600 &&
      Math.abs(page.getBoundingClientRect().right - frame.getBoundingClientRect().left) <= 1;
  })()`), true);
  const grip = await tab.evaluate(`(() => {
    window.split = document.querySelector('.tilo-result [role=separator]');
    window.plan = document.querySelector('iframe').contentDocument.querySelector('textarea');
    plan.setSelectionRange(2, 9);
    const r = split.getBoundingClientRect();
    return {x:r.x+r.width/2,y:r.y+r.height/2};
  })()`);
  const mouse = (type, dx) => tab.send('Input.dispatchMouseEvent', {
    type, x:grip.x+dx, y:grip.y, button:'left', buttons:type === 'mouseReleased' ? 0 : 1, clickCount:1,
  });
  await mouse('mousePressed',0);
  await mouse('mouseMoved',180);
  await tab.waitFor("document.querySelector('#tilo-page').clientWidth > 730");
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await mouse('mouseReleased',180);
  assert.equal(await tab.evaluate("split.getAttribute('aria-valuenow')"), '44');
  await mouse('mousePressed',0);
  await mouse('mouseReleased',-240);
  assert.equal(await tab.evaluate("document.querySelector('#tilo-page').clientWidth"), 400);
  await tab.evaluate('split.focus()');
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter'});
  assert.equal(await tab.evaluate("document.querySelector('#tilo-page').clientWidth"), 640);
  await tab.evaluate("document.querySelector('#tilo-page a').click()");
  assert.deepEqual(await tab.evaluate(`({
    sameEditor:plan === document.querySelector('iframe').contentDocument.querySelector('textarea'),
    selection:[plan.selectionStart,plan.selectionEnd], conversation:kept(),
  })`), {sameEditor:true,selection:[2,9],conversation:true});
  assert.equal(await tab.evaluate(`(() => {
    const expand = document.querySelector('.expand-work');
    expand.click();
    return document.querySelector('#tilo-page').inert && !split.offsetWidth &&
      document.querySelector('iframe').clientWidth === 1280 && expand.title === 'Show conversation';
  })()`), true);
  await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});
  await tab.waitFor("document.querySelector('#tilo-page').clientWidth === 640 && split.offsetWidth > 0");
  await size(390);
  await tab.waitFor("document.querySelector('#tilo-page').inert && document.querySelector('iframe').clientWidth === 390", {timeout:4000});
  assert.equal(await tab.evaluate(`document.querySelector('iframe').contentDocument.querySelector('textarea').value === 'Editing the plan' && kept()`), true);
  assert.equal(await tab.evaluate('split.getClientRects().length'), 0);
  assert.equal(await tab.evaluate(`(() => {
    const chat = document.querySelector('.show-chat'), work = document.querySelector('.show-work');
    const page = document.querySelector('#tilo-page'), frame = document.querySelector('iframe');
    chat.click();
    reply();
    const visible = !page.inert && frame.inert && chat.getAttribute('aria-pressed') === 'true' &&
      document.elementFromPoint(150,200).closest('#tilo-page') === page &&
      page.getBoundingClientRect().top === chat.parentElement.parentElement.getBoundingClientRect().bottom &&
      page.querySelector('textarea').getBoundingClientRect().bottom <= innerHeight;
    work.click();
    const editing = page.inert && !frame.inert && plan === frame.contentDocument.querySelector('textarea') &&
      plan.value === 'Editing the plan' && plan.selectionStart === 2 && plan.selectionEnd === 9;
    chat.click();
    page.querySelector('a').click();
    return visible && editing && page.inert && !frame.inert && kept();
  })()`), true);
  await size(1280);
  await tab.waitFor("document.querySelector('#tilo-page').clientWidth === 640 && split.offsetWidth > 0");
  await size(390);
  await tab.waitFor("document.querySelector('#tilo-page').inert");
  await tab.evaluate('history.back()');
  await tab.waitFor("!document.querySelector('iframe') && !document.querySelector('#tilo-page').inert", {timeout:4000});
  assert.equal(await tab.evaluate("kept() && document.activeElement.tagName === 'A'"), true);
  await tab.evaluate('history.forward()');
  await loaded();
  await tab.evaluate(`document.querySelector('iframe').contentDocument.body.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape', bubbles:true}))`);
  // Reopen in the same frame Back started the exit animation.
  await tab.waitFor("!document.querySelector('#tilo-page').inert", {timeout:4000});
  await tab.evaluate("document.querySelector('#tilo-page a').click()");
  await loaded();
  assert.equal(await tab.evaluate("document.querySelectorAll('iframe').length"), 1);
  await tab.evaluate(`document.querySelector('.tilo-result [aria-label="Close preview"]').click()`);
  await tab.waitFor("!document.querySelector('iframe')", {timeout:4000});
  await tab.send('Emulation.setEmulatedMedia', {
    features:[{name:'prefers-reduced-motion',value:'reduce'}],
  });
  await tab.evaluate("document.querySelector('#tilo-page a').click()");
  await loaded();
  assert.equal(await tab.evaluate(`(() => {
    const aside = document.querySelector('.tilo-result');
    const still = !aside.getAnimations().length && document.querySelectorAll('iframe').length === 1;
    aside.querySelector('[aria-label="Close preview"]').click();
    return still;
  })()`), true);
  await tab.waitFor("!document.querySelector('iframe')", {timeout:4000});
  assert.equal(await tab.evaluate('kept()'), true);
});

test('hosted document headings and hanging list markers survive narrow previews', async t => {
  const tab = await hostedConversationFixture(t);
  const result = await tab.evaluate(`(() => {
    const view = document.createElement('div');
    view.className = 'tilo-view';
    view.style.cssText = 'width:320px;height:200px;--tilo-body-size:16px';
    const doc = document.createElement('article');
    doc.dataset.root = '';
    doc.style.padding = '0 0 0 22px';
    view.append(doc);
    document.body.append(view);
    const row = (face, text, marker) => {
      const item = document.createElement('div');
      item.role = 'listitem';
      item.dataset.paragraph = face;
      if (marker) item.dataset.marker = marker;
      const line = document.createElement('div');
      line.className = 'tilo-block';
      line.textContent = text;
      item.append(line);
      doc.append(item);
      return line;
    };
    const sizes = ['h1','h2','h3'].map(face => parseFloat(getComputedStyle(row(face,'Plan')).fontSize));
    const step = row('numbered','Prepare the new release','12.');
    const sub = row('numbered','Review all the files with the team before publishing the final report.','(a)');
    sub.parentElement.style.setProperty('--tilo-depth','1');
    const range = document.createRange();
    range.selectNodeContents(sub.parentElement);
    doc.scrollTop = doc.scrollHeight;
    const textRange = document.createRange();
    textRange.selectNodeContents(sub.firstChild);
    // Pre-wrap can give trailing whitespace a separate rectangle on the same line.
    const lines = [...textRange.getClientRects()].filter((r,i,all) => !i || all[i-1].top !== r.top);
    return {
      hierarchy:sizes[0] > sizes[1] && sizes[1] > sizes[2],
      marker:getComputedStyle(sub.parentElement,'::before').content,
      indented:sub.getBoundingClientRect().left > step.getBoundingClientRect().left,
      fits:doc.scrollWidth <= doc.clientWidth && sub.getBoundingClientRect().right < doc.getBoundingClientRect().right,
      reachesEnd:doc.scrollTop > 0 && sub.getBoundingClientRect().bottom <= doc.getBoundingClientRect().bottom,
      hangs:lines.length > 1 && lines.every(r => Math.abs(r.left - lines[0].left) < 1),
      copied:range.toString()
    };
  })()`);
  assert.deepEqual(result, {
    hierarchy:true, marker:'"(a)"', indented:true, fits:true, reachesEnd:true, hangs:true,
    copied:'Review all the files with the team before publishing the final report.'
  });
});

test('hosted reply links remain in the text and reachable with keyboard and touch', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:480,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  const position = await tab.evaluate(`(() => {
    const view = document.createElement('div');
    view.className = 'tilo-view';
    view.innerHTML = '<article data-root><div role="listitem"><div class="tilo-block">' +
      'Open <a href="https://example.test"><strong>plan</strong></a> or ' +
      '<button type="button" data-a="activate" data-t="notes.resource-link:tilo://open#/me/so.tilo.word-processor/-/document:42">' +
      '<em>plan</em></button> for details.</div></div></article>';
    document.body.append(view);
    window.chosen = [];
    view.addEventListener('click', event => {
      event.preventDefault();
      chosen.push(event.target.closest('button,a').dataset.t);
    });
    const link = view.querySelector('a'), action = view.querySelector('button');
    link.focus();
    const rect = action.getBoundingClientRect();
    const other = link.getBoundingClientRect();
    const y = rect.y + rect.height/2;
    return {x:rect.x + rect.width/2, y,
      aligned:rect.height >= 18 && Math.abs(y - (other.y + other.height/2)) < 2};
  })()`);
  assert.ok(position.aligned);
  const key = async (key, code, text = '') => {
    for (const type of ['keyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode:code,text:type === 'keyDown' ? text : ''});
    }
  };
  await key('Tab',9);
  assert.equal(await tab.evaluate('document.activeElement.tagName'), 'BUTTON');
  await key('Enter',13,'\r');
  const {x,y} = position;
  await tab.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x,y}]});
  await tab.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
  await tab.waitFor('chosen.length >= 2');
  const target = 'notes.resource-link:tilo://open#/me/so.tilo.word-processor/-/document:42';
  assert.deepEqual(await tab.evaluate('chosen'), [target,target]);
});

test('hosted code scrolls as one sample and copies only the current fence', async t => {
  const tab = await hostedConversationFixture(t);
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.send('Emulation.setDeviceMetricsOverride', {width:320,height:650,deviceScaleFactor:1,mobile:false});
  const result = await tab.evaluate(`(async () => {
    const {readingCopies} = await import(window.hostedURL);
    const page = document.createElement('div');
    page.className = 'tilo-view';
    document.body.append(page);
    const row = text => '<div role="listitem" data-paragraph="code"><div class="tilo-block">' + text + '</div></div>';
    const listing = lines => '<div class="w-code-block"><div class="w-code-head">' +
      '<span class="w-code-lang">An-unusually-long-language-label</span>' +
      '<button type="button" class="w-code-wrap" aria-pressed="false">↩</button>' +
      '<button type="button" class="w-code-copy" data-copy-code="1" data-copy-done="Copied" data-copy-failure="Denied">' +
      '<svg></svg><svg></svg><span role="status">Copy</span></button></div>' +
      '<div class="tilo-code-body">' + lines.map(row).join('') + '</div></div>';
    const long = '    ' + 'abcdefghijklmnopqrstuvwxyz'.repeat(4);
    page.innerHTML = '<article data-root>' + listing(['if a &lt; b:',long,'','    return "☕"']) +
      listing(['separate']) + '</article>';
    const body = page.querySelector('.tilo-code-body');
    const button = page.querySelector('.w-code-copy');
    const rect = button.getBoundingClientRect();
    body.scrollLeft = 68;
    const fits = body.scrollLeft > 0 && button.getBoundingClientRect().x === rect.x &&
      rect.right <= 320 && rect.height >= 44 && page.scrollWidth <= 320;
    const writes = [], errors = [];
    let finish;
    Object.defineProperty(navigator, 'clipboard', {value:{writeText(value) {
      writes.push(value);
      return new Promise((resolve,reject) => { finish = ok => ok ? resolve() : reject(new Error()); });
    }}});
    const copies = readingCopies(page, message => errors.push(message));
    page.addEventListener('click', event => copies.handle(event));
    const wrap = page.querySelector('.w-code-wrap');
    wrap.click();
    const wrapped = body.scrollWidth === body.clientWidth && body.scrollLeft === 0 && wrap.offsetWidth >= 44 &&
      body.children[1].offsetHeight > body.children[0].offsetHeight && !page.querySelectorAll('.w-code-wrap')[1].matches('[aria-pressed=true]');
    button.focus();
    button.querySelector('svg').dispatchEvent(new MouseEvent('click',{bubbles:true}));
    const pending = writes.length === 1 && button.textContent === 'Copy';
    finish(true);
    await Promise.resolve();
    const confirmed = button.textContent === 'Copied' && button === document.activeElement;
    body.querySelector('.tilo-block').textContent = 'if a > b:';
    copies.reconcile();
    const cleared = button.textContent === 'Copy';
    const second = page.querySelectorAll('.w-code-copy')[1];
    second.click();
    second.closest('.w-code-block').querySelector('.tilo-block').textContent = 'updated';
    finish(true);
    await Promise.resolve();
    const stale = second.hasAttribute('data-copied');
    second.click();
    finish(false);
    await Promise.resolve();
    copies.dispose();
    return {fits,wrapped,pending,confirmed,cleared,stale,writes,errors};
  })()`);
  const long = '    ' + 'abcdefghijklmnopqrstuvwxyz'.repeat(4);
  assert.deepEqual(result, {
    fits:true,wrapped:true,pending:true,confirmed:true,cleared:true,stale:false,
    writes:['if a < b:\n' + long + '\n\n    return "☕"','separate','updated'],errors:['Denied'],
  });
});

test('a table preview stays read-only beside an editable sheet', async t => {
  const tab = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    let pane;
    await new Promise(onReady => {
      pane = mountTilolangApp({container:document.body, appDir:'apps/tl/files',
        appId:'so.tilo.file-explorer', client:{onChanges(){return ()=>{}}}, onReady});
    });
    try {
      pane.surface.innerHTML = ['true','false'].map(readonly =>
        '<div class="w-sheet" aria-readonly="'+readonly+'"><table><tr><td class="w-sheet-cell">Pier</td></tr></table></div>').join('');
      return [...pane.surface.querySelectorAll('td')].map(cell => {
        cell.dispatchEvent(new MouseEvent('dblclick', {bubbles:true}));
        return cell.querySelector('input')?.value ?? cell.textContent + ' (static)';
      });
    } finally { pane.dispose(); }
  })()`);
  assert.deepEqual(result, ['Pier (static)', 'Pier']);
});

test('a style choice follows the selected note line between plain and styled editing', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    const resource = 'tl:so.tilo.notes:root-book/one';
    function body(level) {
      return '<div class="w-toolbar"><div class="w-menu-popup"><button data-k="style" data-ev="choose" data-a="fire">Style</button></div></div>'
        + '<div class="w-prose-field"><textarea class="w-block-editor" data-k="words" data-field="body" data-record="' + resource + '">Oak\\nGreen lake</textarea>'
        + (level ? '<div class="w-block-prose" hidden><div>Oak</div><div role="heading"><strong>Green</strong> lake</div></div>' : '') + '</div>';
    }
    export function web_open_app() { return JSON.stringify({ok:true,handle:1,body:body(0)}); }
    export function web_act(_, raw) {
      const {paragraph} = JSON.parse(raw);
      if (!paragraph) return '{"ok":true}';
      const heading = window.calls.length ? 0 : 1;
      return JSON.stringify({ok:true, formatted:true, body:body(heading),
        pressed:[{action:'edit-block', resource, argument:{block:paragraph.field+'.'+paragraph.place,
          before:paragraph.before,text:paragraph.before,heading}}]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.calls = [];
    const client = {workspace:'garden',peer:{workspace:'garden',resourceScope:{workspace:'garden'},userPublicKey:'editor'},
      onChanges(){return ()=>{};},resolveTarget(provider,action,{resource}){return {provider,address:{resource,action}}},
      invoke(target, args){calls.push(args);return {};}};
    await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
    window.chooseStyle = () => {
      const tool = pane.surface.querySelector('button');
      tool.focus();
      tool.click();
    };
    const field = pane.surface.querySelector('textarea');
    field.focus();
    field.setSelectionRange(6,12);
    chooseStyle();
  })()`);
  await tab.waitFor('calls.length === 1', {timeout:3000});
  assert.equal(await tab.evaluate('document.getSelection().toString()'), 'een la');
  await tab.evaluate('chooseStyle()');
  await tab.waitFor('calls.length === 2', {timeout:3000});
  assert.deepEqual(await tab.evaluate('calls'), [1,0].map(heading => ({
    block:'tl:so.tilo.notes:root-book/one#body.1',before:'Green lake',text:'Green lake',heading,
  })));
  assert.deepEqual(await tab.evaluate('[document.activeElement.selectionStart,document.activeElement.selectionEnd]'), [6,12]);
});

test('hosted Assistant takes an early multiline draft once, after composition finishes', async t => {
  const tab = await hostedConversationFixture(t);
  const css = readFileSync(new URL('../../../tilo-runtime/src/device/keep/web/page/questions.css', import.meta.url), 'utf8');
  await tab.send('Emulation.setDeviceMetricsOverride', {width:360,height:560,deviceScaleFactor:1,mobile:true});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const {openingDraft} = await import(window.hostedURL);
    window.page = document.body.appendChild(document.createElement('div'));
    window.calls = [];
    window.draft = openingDraft(page, {app:'assistant'}, field => calls.push([field.dataset.p,field.value]));
    draft.waiting('opening');
    window.input = document.querySelector('.tilo-opening textarea');
    input.focus();
  })()`);
  await tab.send('Input.insertText', {text:'Check the plan\nand the dates'});
  assert.deepEqual(await tab.evaluate(`(() => {
    draft.waiting('loading');
    input.setSelectionRange(6,14,'backward');
    input.dispatchEvent(new CompositionEvent('compositionstart'));
    page.innerHTML = '<section data-w="Docked"><main><textarea data-p="11" data-a="value" data-w="RichInput">Earlier</textarea></main>' +
      '<footer><textarea data-p="12" data-a="value" data-w="RichInput"></textarea></footer></section>';
    draft.shown('so.tilo.assistant');
    return [draft.pending, input === document.activeElement, calls.length, document.body.scrollWidth <= innerWidth];
  })()`), [true,true,0,true]);
  await tab.evaluate("input.dispatchEvent(new CompositionEvent('compositionend'))");
  assert.deepEqual(await tab.evaluate(`(() => {
    draft.shown('so.tilo.assistant');
    const field = document.activeElement;
    return [calls, draft.pending, input.isConnected, field.dataset.p, field.selectionDirection,
      field.value.slice(field.selectionStart,field.selectionEnd),page.querySelector('main textarea').value];
  })()`), [[['12','Check the plan\nand the dates']],false,false,'12','backward','the plan','Earlier']);
});

test('hosted Assistant keeps early words local across refusal, conflicting drafts and navigation', async t => {
  const tab = await hostedConversationFixture(t);
  const cases = await tab.evaluate(`(async () => {
    const {openingDraft} = await import(window.hostedURL);
    const page = document.body.appendChild(document.createElement('div'));
    const calls = [];
    const results = [];
    for (const reason of ['failed','other app','changed chat','already started','archived','ambiguous']) {
      const draft = openingDraft(page,{app:'so.tilo.assistant'}, field => calls.push(field.value));
      draft.waiting('opening');
      const local = document.querySelector('.tilo-opening textarea');
      local.value = 'My question';
      const field = '<textarea data-w="RichInput" data-a="value" data-p="12"></textarea>';
      page.innerHTML = '<section data-w="Docked"><main></main><footer>' + field +
        (reason === 'ambiguous' ? field : '') + '</footer></section>';
      const other = page.querySelector('textarea');
      other.value = reason === 'already started' ? 'Other draft' : '';
      if (reason === 'archived') other.readOnly = true;
      if (reason === 'changed chat') history.replaceState({},'', '/w/home/assistant/other');
      if (reason === 'failed') draft.failed();
      else draft.shown(reason === 'other app' ? 'so.tilo.chat' : 'so.tilo.assistant');
      results.push([draft.pending,local.value,other.value, calls.length]);
      document.querySelector('.tilo-opening button:last-child')?.click();
    }
    return results;
  })()`);
  assert.deepEqual(cases, Array.from({length:6}, (_, index) =>
    [true,'My question',index === 3 ? 'Other draft' : '',0]));
});

// Headless Chromium has no software keyboard. Change only visual viewport
// geometry, as on a phone where the layout viewport stays full height.
async function phoneKeyboard(tab) {
  await tab.send('Emulation.setDeviceMetricsOverride', {width:390,height:780,deviceScaleFactor:1,mobile:false});
  await tab.send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await tab.evaluate(`(() => {
    const viewport = Object.assign(new EventTarget(), {scale:1, height:780, offsetTop:0});
    Object.defineProperty(window,'visualViewport',{value:viewport});
    window.keyboard = async (height, offsetTop = 0, scale = 1) => {
      const event = height === viewport.height ? 'scroll' : 'resize';
      Object.assign(viewport, {height, offsetTop, scale});
      viewport.dispatchEvent(new Event(event));
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    };
  })()`);
}

test('the phone keyboard leaves the early draft, conversation and split switch in reach', async t => {
  const tab = await hostedConversationFixture(t);
  await phoneKeyboard(tab);
  const css = readFileSync(new URL('../../../tilo-runtime/src/device/keep/web/page/questions.css', import.meta.url), 'utf8');
  await tab.evaluate(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const {openingDraft,followVisibleViewport} = await import(window.hostedURL);
    followVisibleViewport(window);
    window.page = document.body.appendChild(document.createElement('div'));
    page.id = 'tilo-page';
    window.draft = openingDraft(page,{app:'assistant'}, () => {});
    draft.waiting('opening');
    document.querySelector('.tilo-opening textarea').focus();
    await keyboard(286, 40);
  })()`);
  await tab.send('Input.insertText', {text:'Long question\n'.repeat(40)});
  assert.deepEqual(await tab.evaluate(`(() => {
    const box = document.querySelector('.tilo-opening-box').getBoundingClientRect();
    return [box.top >= 40, box.bottom <= 326, document.activeElement.scrollHeight > document.activeElement.clientHeight];
  })()`), [true,true,true]);
  await tab.evaluate(`(() => {
    page.innerHTML = '<div class="tilo-view"><section data-w="Docked"><main><p style="height:900px"></p></main>' +
      '<footer><textarea class="tilo-field" data-submit data-p="12" data-a="value" data-w="RichInput"></textarea></footer></section></div>';
    draft.shown('so.tilo.assistant');
    window.editor = page.querySelector('textarea');
    window.bounds = () => [page.getBoundingClientRect().top, editor.getBoundingClientRect().bottom,
      editor === document.activeElement, editor.selectionEnd];
  })()`);
  await tab.evaluate("Promise.all(editor.getAnimations().map(a => a.finished)).then(() => true)");
  assert.equal(await tab.evaluate("editor.scrollTop + editor.clientHeight >= editor.scrollHeight - 1"),true);
  const [top, end, focused, caret] = await tab.evaluate('bounds()');
  assert.deepEqual([top, end <= 326 && end > 310, focused, caret], [40,true,true,560]);
  await tab.evaluate("page.dataset.beside=''; keyboard(286, 90)");
  const split = await tab.evaluate('bounds()');
  assert.deepEqual(split,[147,end + 50,true,560]);
  await tab.evaluate('keyboard(143, 110, 2)');
  assert.deepEqual(await tab.evaluate('bounds()'),split);
  await tab.evaluate('keyboard(780)');
  assert.deepEqual(await tab.evaluate('bounds()'),[57,end + 454,true,560]);
  await tab.evaluate("keyboard(248)");
  assert.equal(await tab.evaluate("editor.scrollTop + editor.clientHeight >= editor.scrollHeight - 1"),true);
});

test('the web shell fits above a keyboard and stops tracking it after disposal', async t => {
  const tab = await fixture(t);
  await phoneKeyboard(tab);
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.shell = mountWebShell({peer:{workspace:'test'}});
    await keyboard(340, 64);
  })()`);
  assert.deepEqual(await tab.evaluate(`[document.body.getBoundingClientRect().top,
    document.body.getBoundingClientRect().bottom, document.querySelector('.w-split-stage').clientHeight > 0]`),
    [64,404,true]);
  await tab.evaluate('shell.dispose(); keyboard(280, 40)');
  assert.equal(await tab.evaluate('document.body.offsetHeight'),780);
});

test('Browser opens the accepted start only on confirmation in an untouched new tab', async t => {
  const {tab, type, key} = await browserTabs(t);
  const start = await tab.evaluate("location.origin + '/index.html?garden#beans'");
  const choose = async name => {
    await tab.evaluate(`document.querySelector('.w-window-${name}').focus()`);
    await key('Enter');
  };
  const offer = async () => {
    await choose('again');
    await tab.waitFor('!confirmStart().hidden && !confirmStart().disabled', {timeout:5000});
  };
  await tab.evaluate("window.confirmStart = () => document.querySelector('.w-window-resume')");
  await type(start);
  await key('Enter');
  await tab.evaluate('window.original = frame(); window.draft = input()');
  await type(start + '-unsent');
  await tab.evaluate("document.querySelector('.w-window-again').click()");
  assert.equal(await tab.evaluate('views.readings().length'), 1);
  await offer();
  assert.deepEqual(await tab.evaluate('[input().value, !!frame(), sent, draft.value]'), ['',false,[start],start+'-unsent']);
  await tab.evaluate('confirmStart().click()');
  assert.equal(await tab.evaluate('sent.length'), 1);
  await choose('resume');
  assert.deepEqual(await tab.evaluate('[frame().src, original.isConnected, frame() !== original, sent]'),
    [start,true,true,[start,start]]);
  await offer();
  await type(start + '-other');
  assert.equal(await tab.evaluate('confirmStart().hidden'), true);
  await tab.evaluate('document.querySelector("[aria-selected=true]").focus()');
  await key('Home');
  assert.equal(await tab.evaluate('frame() === original && input() === draft && input().value === draft.value'), true);
  await offer();
  // An app redraw can withdraw the source while the new tab is waiting.
  await tab.evaluate('original.remove()');
  await choose('resume');
  assert.deepEqual(await tab.evaluate('[!!frame(), sent]'), [false,[start,start]]);
  await tab.evaluate('document.querySelector("[aria-selected=true]").focus()');
  await key('Home');
  await type(start);
  await key('Enter');
  await offer();
  await tab.evaluate('recheck(); answer(true)');
  await tab.waitFor('!newTab().disabled', {timeout:5000});
  assert.deepEqual(await tab.evaluate('[confirmStart().hidden, !!frame(), sent]'), [true,false,[start,start,start]]);
});

test('Browser cancels a starting address on tab change, session change or refusal', async t => {
  const {tab, type, key} = await browserTabs(t);
  const start = await tab.evaluate("location.origin + '/index.html?seeds#tray'");
  const choose = async selector => {
    await tab.evaluate(`document.querySelector('${selector}').focus()`);
    await key('Enter');
  };
  await type(start);
  await key('Enter');
  await tab.evaluate('window.confirmStart = () => document.querySelector(".w-window-resume")');
  await choose('.w-window-again');
  await tab.waitFor('!confirmStart().disabled', {timeout:5000});
  await choose('[role=tab]');
  await choose('[role=tab]:not([aria-selected=true])');
  assert.deepEqual(await tab.evaluate('[confirmStart().hidden, !!frame(), sent]'), [true,false,[start]]);
  await choose('[role=tab]');
  await choose('.w-window-again');
  await tab.waitFor('!confirmStart().disabled', {timeout:5000});
  await tab.evaluate('peer.actions = {}');
  await choose('.w-window-resume');
  assert.deepEqual(await tab.evaluate('[!!frame(), sent, confirmStart().hidden]'), [false,[start],true]);
  await tab.evaluate('recheck(); answer(true)');
  await tab.waitFor('!newTab().disabled', {timeout:5000});
  await choose('[role=tab]');
  assert.equal(await tab.evaluate('document.querySelector(".w-window-again").hidden'), true);
  await type(start);
  await key('Enter');
  await choose('.w-window-again');
  await tab.waitFor('!confirmStart().disabled', {timeout:5000});
  await tab.evaluate('recheck(); access([{app:"workspace/access",reason:"refused"}]); answer(true)');
  assert.deepEqual(await tab.evaluate('[!!input(), !!frame(), sent]'), [false,false,[start,start]]);
});

test('typed and history visits cannot leave a previous document under a different starting address', async t => {
  const visits = [];
  async function site(handle) {
    const server = createServer((request, response) => {
      visits.push(request.url);
      response.setHeader('Cache-Control', 'no-store');
      handle(request.url, response);
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    t.after(() => new Promise(resolve => { server.close(resolve); server.closeAllConnections(); }));
    return 'http://127.0.0.1:' + server.address().port;
  }
  const other = await site((_, response) => { response.writeHead(204); response.end(); });
  const garden = await site((path, response) => {
    if (path === '/redirect') response.writeHead(302, {Location:other + '/empty'});
    else if (path === '/no-document') response.writeHead(204);
    else {
      response.writeHead(200, {'Content-Type':'text/html'});
      response.write('<input required pattern="Beans" style="width:120px"><button type="button" onclick="report()">Check</button>' +
        '<script>function report(){parent.postMessage(document.querySelector("input").validity.valid ? "filled" : "ready","*")}report()</script>');
    }
    response.end();
  });
  const {tab, type, key} = await browserTabs(t, 'allow-scripts');
  await tab.evaluate(`window.onmessage = event => {
    if (event.source === frame()?.contentWindow) document.body.dataset.form = event.data;
  }`);
  const edit = async url => { await type(url); await key('Enter'); };
  const form = garden + '/form';
  await edit(form);
  await tab.waitFor('document.body.dataset.form === "ready"', {timeout:5000});
  const click = async dx => {
    const point = await tab.evaluate(`(() => {
      const r = frame().getBoundingClientRect();
      return {x:r.x+${dx},y:r.y+18};
    })()`);
    for (const type of ['mousePressed','mouseReleased'])
      await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1});
  };
  await tab.send('Page.captureScreenshot',{format:'png'});
  await click(28);
  await tab.send('Input.insertText',{text:'Beans'});
  await tab.evaluate('window.first = frame(); true');
  const anchor = form + '#beds';
  await edit(anchor);
  await edit(anchor);
  assert.ok(await tab.evaluate('first === frame() && document.activeElement === input()'));
  await click(154);
  await tab.waitFor('document.body.dataset.form === "filled"', {timeout:5000});
  assert.deepEqual(visits, ['/form']);

  const tree = async () => (await tab.send('Accessibility.getFullAXTree')).result.nodes;
  const expected = ['/form'];
  async function visit(url, by = 0, paths = [new URL(url).pathname]) {
    const previous = (await tree()).find(n => n.role?.value === 'Iframe' && !n.ignored)?.backendDOMNodeId;
    assert.ok(previous);
    await tab.evaluate('window.old = frame(); true');
    if (!by) await edit(url);
    else {
      await tab.evaluate('document.querySelectorAll(".w-window-step button")[' + (by < 0 ? 0 : 1) + '].focus()');
      await key('Enter');
    }
    // A real 204 has no document to signal readiness. Inspect the old
    // element's retirement and the chrome, never the frame's contents.
    assert.deepEqual(await tab.evaluate(`(() => {
      old.focus();
      const page = frame();
      return [old.isConnected, old.contentWindow === null, document.activeElement === old,
        document.querySelectorAll('iframe').length, page?.src, page?.getAttribute('sandbox'),
        input().value, document.querySelector('[aria-selected=true]').ariaLabel];
    })()`), [false,true,false,1,url,'allow-scripts',url,'1 · From ' + new URL(url).host]);
    assert.ok(!(await tree()).some(n => n.backendDOMNodeId === previous && !n.ignored));
    expected.push(...paths);
    await t.waitFor(() => assert.deepEqual(visits, expected));
  }
  const empty = other + '/empty', next = garden + '/next';
  await visit(empty);
  await visit(next);
  // A malformed edit for the other site must leave the current document
  // and the exact Back and Forward sequence alone.
  await tab.evaluate('window.beforeMistake = frame(); true');
  await edit(other + 'oops/empty');
  assert.ok(await tab.evaluate('input().getAttribute("aria-invalid") === "true" && frame() === beforeMistake'));
  assert.deepEqual(visits, expected);
  await visit(empty, -1);
  assert.ok(await tab.evaluate('!input().hasAttribute("aria-invalid") && !window.notice'));
  await visit(anchor, -1);
  await visit(empty, 1);
  await visit(next, 1);
  await visit(garden + '/no-document');
  await visit(garden + '/redirect', 0, ['/redirect','/empty']);
  await tab.evaluate('access([{app:"workspace/access",reason:"refused"}])');
  assert.ok(await tab.evaluate('!input() && !document.querySelector("iframe") && !sessionStorage.getItem("tilo-window-group")'));
  assert.deepEqual(visits, expected);
});

test('Browser keeps a filled form when its starting address redirects and a fresh tab gets 204', async t => {
  const requests = [];
  async function origin(handle) {
    const server = createServer((request, response) => {
      requests.push(request.url);
      handle(response);
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    t.after(() => new Promise(resolve => server.close(resolve)));
    return 'http://127.0.0.1:' + server.address().port;
  }
  const garden = await origin(response => {
    response.writeHead(200, {'Content-Type':'text/html', 'Cache-Control':'no-store'});
    // Only the original input value makes the link keyboard reachable.
    response.end('<style>input:invalid + a {display:none}</style>' +
      '<form><input required pattern="Beans"><a href="/filled">Continue</a></form>');
  });
  const start = await origin(response => {
    if (requests.length === 1) response.writeHead(302, {Location:garden + '/form', 'Cache-Control':'no-store'});
    else response.writeHead(204);
    response.end();
  });
  const {tab, type, key} = await browserTabs(t);
  const url = start + '/start#tray';
  const next = async () => {
    for (const type of ['rawKeyDown', 'keyUp']) {
      await tab.send('Input.dispatchKeyEvent', {type, key:'Tab', code:'Tab', windowsVirtualKeyCode:9});
    }
  };
  const enterForm = async () => {
    await tab.evaluate('frame().scrollIntoView()');
    await tab.send('Page.captureScreenshot', {format:'png'});
    const point = await tab.evaluate(`(() => {
      const {x,y} = frame().getBoundingClientRect();
      return {x:x+32, y:y+18};
    })()`);
    for (const type of ['mouseMoved','mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1});
    }
    await tab.waitFor('document.activeElement === frame()', {timeout:5000});
  };
  // Receiving /form only tells us the request started. Wait for the redirected
  // document to load before clicking, or the keystrokes can go to about:blank.
  // The frame's load doesn't bubble or mutate the outer document. Await
  // the event directly so a quiet page doesn't strand the condition.
  await tab.evaluate(`void (window.formLoaded = new Promise(resolve => {
    document.addEventListener('load', function loaded(event) {
      if (event.target !== frame()) return;
      document.removeEventListener('load', loaded, true);
      resolve(true);
    }, true);
  }))`);
  await type(url);
  await key('Enter');
  await tab.waitFor('window.formLoaded', {timeout:5000});
  assert.deepEqual(requests, ['/start','/form']);
  await enterForm();
  await tab.send('Input.insertText', {text:'Beans'});
  await tab.evaluate('window.first = frame(); document.querySelector(".w-window-again").focus()');
  await key('Enter');
  await tab.waitFor('!document.querySelector(".w-window-resume").disabled', {timeout:5000});
  assert.deepEqual(requests, ['/start','/form']);
  await tab.evaluate('document.querySelector(".w-window-resume").focus()');
  await key('Enter');
  await t.waitFor(() => assert.deepEqual(requests, ['/start','/form','/start']));
  assert.deepEqual(await tab.evaluate('[frame() !== first, frame().src, sent]'), [true,url,[url,url]]);
  await tab.evaluate('document.querySelector("[role=tab]").focus()');
  await key('Enter');
  assert.equal(await tab.evaluate('frame() === first'), true);
  // Re-enter the restored page by keyboard from its address. The first
  // entry above exercised a pointer. The same input must still lead to
  // the Continue link without another visit or retyping the value.
  await tab.evaluate('input().focus()');
  await next();
  assert.equal(await tab.evaluate('document.activeElement === first'), true);
  // The same parked form must accept a click again after focus leaves it.
  await tab.evaluate('input().focus()');
  await enterForm();
  await next();
  await key('Enter');
  await t.waitFor(() => assert.deepEqual(requests, ['/start','/form','/start','/filled']));
});

for (const [scope, change] of [
  ['workspace', "peer.workspace = peer.resourceScope.workspace = 'orchard'"],
  ['person', "peer.userPublicKey = 'gardener'"],
]) {
  test(`a different ${scope} cannot inherit a Browser starting address during membership verification`, async t => {
    const {tab, submit} = await browserTabs(t);
    await submit('private-garden');
    // The membership notification can arrive before the peer notification.
    await tab.evaluate(`window.privateFrame = frame(); ${change}; recheck(); answer(true)`);
    assert.ok(await tab.evaluate('!privateFrame.isConnected && !document.querySelector(".w-window-again").getClientRects().length'));
    await tab.evaluate('update()');
    assert.equal(await tab.evaluate('sent.length'), 1);
  });
}

test('Escape dismisses the Browser confirmation without visiting or closing either tab', async t => {
  const {tab, key, submit} = await browserTabs(t);
  await submit('first');
  await tab.evaluate(`window.first = frame(); window.confirmStart = () => document.querySelector('.w-window-resume');
    document.querySelector('.w-window-again').focus()`);
  await key('Enter');
  await tab.waitFor('!confirmStart().hidden && !confirmStart().disabled');
  await tab.evaluate('confirmStart().focus()');
  await key('Escape');
  assert.deepEqual(await tab.evaluate('[confirmStart().hidden, !!frame(), first.isConnected, views.readings().length, sent.length]'),
    [true, false, true, 2, 1]);
  assert.ok(await tab.evaluate('document.activeElement === input()'));
});

test('a Browser reconnect waits for fresh membership without reviving a retired page', async t => {
  const {tab, submit} = await browserTabs(t);
  await submit('herbs');
  await tab.evaluate(`window.first = frame(); window.scope = peer.resourceScope;
    window.again = () => document.querySelector('.w-window-again');
    first.focus()`);
  assert.ok(await tab.evaluate('document.activeElement === first'));
  await tab.evaluate("window.phase = 'connecting'; delete peer.resourceScope; update()");
  assert.ok(await tab.evaluate('document.activeElement === first.closest("[role=tabpanel]")'));
  await tab.evaluate('input().focus(); first.focus()');
  assert.deepEqual(await tab.evaluate('[newTab().disabled,again().hidden,document.activeElement === input(),sent.length]'),
    [true,true,true,1]);
  await tab.evaluate(`recheck(); window.phase = 'ready'; peer.resourceScope = scope; update()`);
  assert.ok(await tab.evaluate('first === frame() && again().hidden && !views.readings().length'));
  await tab.evaluate('answer(true)');
  await tab.waitFor('!newTab().disabled');
  assert.ok(await tab.evaluate('first === frame() && !again().hidden && sent.length === 1 && document.activeElement === input()'));
  await tab.evaluate('peer.actions = {}; update()');
  await tab.waitFor('!!input() && !newTab().disabled');
  assert.deepEqual(await tab.evaluate('[first.isConnected,!!frame(),input().value,again().hidden,sent.length]'),
    [false,false,'',true,1]);
  await submit('new-garden');
  await tab.evaluate('window.other = frame(); recheck(); answer(false)');
  await tab.waitFor('!other.isConnected');
  assert.ok(await tab.evaluate('!input() && !views.readings().length && sent.length === 2'));
});

test('the live Browser confirmation disappears when the session changes for the same person', async t => {
  const {tab, key, submit} = await browserTabs(t);
  await submit('plan');
  await tab.evaluate(`window.source = frame(); window.confirmStart = () => document.querySelector('.w-window-resume');
    document.querySelector('.w-window-again').focus()`);
  await key('Enter');
  await tab.waitFor('!confirmStart().hidden && !confirmStart().disabled');
  await tab.evaluate(`confirmStart().focus(); window.endSession = new AbortController();
    peer.actions = {retired:endSession.signal}; update()`);
  assert.ok(await tab.evaluate('confirmStart().isConnected && !confirmStart().getClientRects().length'));
  await tab.waitFor('!newTab().disabled');
  assert.deepEqual(await tab.evaluate('[confirmStart().hidden, document.activeElement === input(), !!frame(), sent.length]'),
    [true, true, false, 1]);
  await tab.evaluate('document.querySelector("[role=tab]").focus()');
  await key('Enter');
  await tab.waitFor('!!input() && !source.isConnected');
  assert.ok(await tab.evaluate('!frame() && !input().value && document.querySelector(".w-window-again").hidden && sent.length === 1'));
  await submit('plan');
  assert.ok(await tab.evaluate('!document.querySelector(".w-window-again").hidden && sent.length === 2'));
  await tab.evaluate('endSession.abort()');
  assert.ok(await tab.evaluate('!input() && !source.isConnected && !views.readings().length'));
});

test('checking a secret keeps the selection and masks it again outside the field', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      window.actions = [];
      return JSON.stringify({ok:true, handle:1, body:
        '<div class="w-secret"><input type="password" data-k="key" data-a="edit" value="sample">' +
        '<button type="button" class="w-secret-toggle">Show</button></div><button id="other">Next</button>'});
    }
    export function web_act(handle, raw) { actions.push(raw); return '{"ok":true}'; }
    export function web_close_app() {}
  `);
  const pos = await tab.evaluate(`(async () => {
    const {mountTilolangApp, morphChildren} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({
      container: document.body, appDir: 'apps/tl/assistant', appId: 'so.tilo.assistant',
      client: {onChanges() { return () => {}; }}, onReady,
    }));
    window.field = document.querySelector('.w-secret input');
    window.toggle = document.querySelector('.w-secret-toggle');
    const template = field.parentElement.cloneNode(true);
    window.paint = value => {
      template.firstChild.defaultValue = value;
      morphChildren(field.parentElement, template.cloneNode(true), document.activeElement, false);
    };
    field.focus();
    field.setSelectionRange(1, 4);
    const rect = toggle.getBoundingClientRect();
    return {x:rect.x + rect.width / 2, y:rect.y + rect.height / 2};
  })()`);
  for (const type of ['mousePressed', 'mouseReleased']) {
    await tab.send('Input.dispatchMouseEvent', {...pos, type, button:'left', clickCount:1});
  }
  assert.deepEqual(await tab.evaluate(`(() => {
    paint('sample');
    return [field.type, document.activeElement === field, field.selectionStart, field.selectionEnd, actions.length];
  })()`), ['text', true, 1, 4, 0]);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Escape', code:'Escape'});
  assert.equal(await tab.evaluate('field.type'), 'password');
  assert.deepEqual(await tab.evaluate(`(() => {
    toggle.focus();
    toggle.click();
    const states = [field.type];
    field.focus();
    states.push(field.type);
    document.querySelector('#other').focus();
    states.push(field.type);
    toggle.click();
    paint('replacement');
    states.push(field.type, field.value);
    toggle.click();
    window.dispatchEvent(new Event('blur'));
    states.push(field.type);
    pane.dispose();
    return states;
  })()`), ['text', 'text', 'password', 'password', 'replacement', 'password']);
});

test('Cancel closes only the matching model sign-in tab before the first poll', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<button data-ev="press" data-k="start">Sign in</button>' +
        '<button data-ev="press" data-k="old">Old</button>' +
        '<button data-ev="press" data-k="current">Cancel</button>'});
    }
    export function web_act(_, raw) {
      const {key} = JSON.parse(raw);
      return JSON.stringify({ok:true, pressed:[{app:'tilo.models', call_id:key,
        action:key === 'start' ? 'begin-sign-in' : 'cancel-sign-in', argument:{signIn:key}}]});
    }
    export function web_answer_call(_, id) {
      window.lastAnswer = id;
      return web_open_app();
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.open = () => window.popup = {opener:window, document:{body:{}}, closed:false,
      location:{replace(url){window.destination = url;}}, close(){this.closed = true;}};
    const client = {workspace:'garden', peer:{userPublicKey:'editor'}, onChanges(){return ()=>{};},
      async invoke(app, action) {
        return action === 'begin-sign-in' ? {signIn:'current', page:'https://example.test/auth'} : {};
      }};
    await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
  })()`);
  const point = await tab.evaluate(`(() => {
    const {x,y,width,height} = pane.surface.querySelector('button[data-k=start]').getBoundingClientRect();
    return {x:x+width/2, y:y+height/2};
  })()`);
  for (const type of ['mousePressed','mouseReleased']) {
    await tab.send('Input.dispatchMouseEvent', {...point, type, button:'left', clickCount:1});
  }
  await tab.waitFor('window.destination === "https://example.test/auth"');
  assert.equal(await tab.evaluate('popup.opener === null'), true);
  await tab.evaluate('pane.surface.querySelector("button[data-k=old]").click()');
  await tab.waitFor('window.lastAnswer === "old"');
  assert.equal(await tab.evaluate('popup.closed'), false);
  await tab.evaluate('pane.surface.querySelector("button[data-k=current]").click()');
  await tab.waitFor('popup.closed');
});

test('a sign-in timer pauses when hidden and Cancel wins over a late answer', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<span hidden data-timer data-k="check" data-after="0.01"></span>' +
        '<button data-ev="press" data-k="cancel">Cancel</button>'});
    }
    export function web_act(_, raw) {
      const {key, event} = JSON.parse(raw);
      const action = event === 'tick' ? 'wait-sign-in' : 'cancel-sign-in';
      return JSON.stringify({ok:true, pressed:[{app:'tilo.models', action,
        argument:{signIn:'first'}, call_id:key}]});
    }
    export function web_answer_call(_, id, raw) {
      if (id === 'check') window.answer = JSON.parse(raw);
      return web_open_app();
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.calls = [];
    const client = {workspace:'garden', peer:{userPublicKey:'editor'}, onChanges(){return ()=>{};},
      async invoke(app, action) {
        calls.push(action);
        if (action === 'wait-sign-in') return new Promise(resolve => window.finish = resolve);
        return {};
      }};
    await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', onReady}));
    pane.setVisible(false);
    await new Promise(resolve => setTimeout(resolve, 50));
  })()`);
  assert.deepEqual(await tab.evaluate('calls'), []);
  await tab.evaluate('pane.setVisible(true)');
  await tab.waitFor('typeof window.finish === "function"');
  await tab.evaluate('pane.surface.querySelector("button[data-k=cancel]").click()');
  await tab.waitFor('calls.includes("cancel-sign-in")');
  await tab.evaluate('finish({state:"done"})');
  await tab.waitFor('!!window.answer');
  assert.equal(await tab.evaluate('answer.ok'), false);
  assert.deepEqual(await tab.evaluate('calls'), ['wait-sign-in', 'cancel-sign-in']);
});

test('reload restores only the same member’s unsent Assistant question', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app(_, path) {
      const assistant = path === 'apps/tl/assistant';
      return JSON.stringify({ok:true, handle:++next, app:{app:assistant ? 'so.tilo.assistant' : 'so.tilo.shell'},
        body:assistant ? '<textarea class="w-rich-input" data-a="edit" data-submit="1" data-k="ask" data-record="root-agent"></textarea>'
          + '<input type="password">' : '<nav></nav>'});
    }
    export function web_set_reading() { return '{"ok":true}'; }
    export function web_act(_, raw) {
      window.edits.push(JSON.parse(raw));
      return '{"ok":true}';
    }
    export function web_close_app() {}
  `);
  async function open(workspace, person) {
    await tab.evaluate(`(async () => {
      const {mountWebShell} = await import('/shell/host.mjs');
      window.edits = [];
      const workspace = ${JSON.stringify(workspace)};
      const peer = {workspace, userPublicKey:${JSON.stringify(person)}, actions:{},
        resourceScope:{workspace, origin:location.origin, hostDevice:'host'},
        getSnapshot:()=>({phase:'ready', deviceId:'device', health:{transport:{authenticated:true, phase:'connected'}}})};
      window.shell = mountWebShell({peer});
      window.field = () => document.querySelector('.w-split-primary textarea');
    })()`);
    await tab.waitFor('document.documentElement.dataset.entry === "open" && !!window.field?.()');
  }
  async function reload(workspace, person) {
    const before = await tab.evaluate('performance.timeOrigin');
    await tab.reload();
    await tab.waitFor(`performance.timeOrigin !== ${before} && !!document.body`);
    assert.equal(await tab.evaluate('JSON.stringify(sessionStorage).includes("private-key")'), false);
    await open(workspace, person);
  }
  async function type(text) {
    await tab.evaluate('field().focus()');
    await tab.send('Input.insertText', {text});
  }
  await open('garden', 'alice');
  await type('A question 🌱');
  await tab.evaluate('document.querySelector("input[type=password]").focus()');
  await tab.send('Input.insertText', {text:'private-key'});
  await reload('garden', 'alice');
  assert.equal(await tab.evaluate('field().value'), 'A question 🌱');
  assert.deepEqual(await tab.evaluate('edits.map(e=>[e.kind,e.text])'), [['edit','A question 🌱']]);
  await tab.evaluate('field().select()');
  await tab.send('Input.insertText', {text:''});
  await reload('garden', 'alice');
  assert.equal(await tab.evaluate('field().value'), '');
  await type('For this workspace');
  await reload('orchard', 'alice');
  assert.equal(await tab.evaluate('field().value'), '');
  await type('For Alice');
  await reload('orchard', 'bob');
  assert.equal(await tab.evaluate('field().value'), '');
});

test('a first question follows only the verified new assistant and the unchanged draft', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let draft = '', ready = false;
    function draw(pressed = []) {
      const field = '<textarea class="w-rich-input" data-submit="1" data-a="edit" data-k="ask" data-record="root-a">' + draft + '</textarea>';
      const button = '<button class="w-btn primary" data-k="start" data-ev="press" data-record="root-a"><span>Start chat</span></button>';
      return JSON.stringify({ok:true, handle:1, pressed, body:ready
        ? '<div class="w-docked-foot">' + field + '</div>'
        : '<div class="w-card-body">' + field + '<div class="w-row">' + button + '</div></div>'});
    }
    export function web_open_app() { draft = ''; ready = false; return draw(); }
    export function web_close_app() {}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') draft = cmd.text;
      if (cmd.kind !== 'fire') return draw();
      if (!ready) return draw([{call_id:'make', app:'tilo.workspace', action:'create-agent', argument:{name:'Assistant'}}]);
      return draw([{call_id:'ask', resource:'tl:so.tilo.chat:root-chat', action:'write_to',
        argument:{who:{agent:{id:window.recipient, person:'ada'}}, body:draft}}]);
    }
    export function web_answer_call(_, id, raw) {
      const answer = JSON.parse(raw);
      if (id === 'make') ready = answer.ok;
      if (id === 'ask' && answer.ok) draft = '';
      return draw();
    }
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.begin = async () => {
      window.pane?.dispose();
      window.calls = [];
      window.gate = Promise.withResolvers();
      window.recipient = 'new';
      const peer = {workspace:'garden',userPublicKey:'ada',actions:{},membership:{finishAssistant:async () => gate.promise}};
      const client = {workspace:'garden',peer,onChanges(){return ()=>{};},
        async invoke(app, action, arg) {
          calls.push([action,arg.body ?? '']);
          return {value:{agent:'new'}};
        },
        async read(_, record) {
          if (record === 'workspace/members') return {value:{people:[{actor:{member:{person:'ada'}}}]}};
          return {value:{agents:[{id:'new', name:'Assistant', acts_for:'ada'}]}};
        }};
      await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
        appDir:'apps/tl/assistant', appId:'so.tilo.assistant', onReady}));
      window.field = () => pane.surface.querySelector('textarea');
      field().focus();
    };
  })()`);
  for (const mode of ['edit','switch','send']) {
    await tab.evaluate('begin()');
    await tab.send('Input.insertText', {text:'Question'});
    await tab.waitFor("pane.surface.querySelector('button').textContent === 'Send'");
    const key = {key:'Enter', code:'Enter', windowsVirtualKeyCode:13};
    for (let i = 0; i < 2; i++) {
      await tab.send('Input.dispatchKeyEvent', {...key, type:'keyDown', text:'\\r'});
      await tab.send('Input.dispatchKeyEvent', {...key, type:'keyUp'});
    }
    await tab.waitFor('calls.length > 0');
    if (mode === 'edit') await tab.send('Input.insertText', {text:' revised'});
    if (mode === 'switch') await tab.evaluate("recipient = 'another'");
    await tab.evaluate('gate.resolve()');
    await tab.waitFor("!!pane.surface.querySelector('.w-docked-foot')");
    await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(true)))');
    assert.deepEqual(await tab.evaluate('[calls,field().value]'), [
      [['create-agent',''], ...(mode === 'send' ? [['write_to','Question']] : [])],
      mode === 'edit' ? 'Question revised' : mode === 'send' ? '' : 'Question',
    ], mode);
  }
});

test('Assistant setup signs only the agent this press made for the current member', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<button data-k="start" data-ev="press">Start chat</button>'});
    }
    export function web_act() {
      return JSON.stringify({ok:true, pressed:[{app:'tilo.workspace', action:'create-agent',
        argument:{name:'Assistant'}}]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.notices = [];
    window.signed = [];
    window.calls = 0;
    window.who = 'other';
    window.member = {actor:{member:{person:'ada'}}, removed:false};
    const peer = {workspace:'garden', userPublicKey:'ada', actions:{},
      membership:{finishAssistant:async id => signed.push(id)}};
    const client = {workspace:'garden', peer, onChanges(){return ()=>{};},
      async invoke() {
        calls++;
        return {value:{agent:'assistant-2'}};
      },
      async read(_, record) {
        if (record === 'workspace/members') return {value:{people:[member]}};
        return {value:{agents:{'assistant-2':{id:'assistant-2', name:'Assistant', acts_for:who}}}};
      }};
    await new Promise(onReady => window.pane = mountTilolangApp({client, container:document.body,
      appDir:'apps/tl/assistant', appId:'so.tilo.assistant', onToast:text=>notices.push(text), onReady}));
    pane.surface.querySelector('button').focus();
  })()`);
  async function press() {
    const key = {key:'Enter', code:'Enter', windowsVirtualKeyCode:13};
    await tab.send('Input.dispatchKeyEvent', {...key, type:'keyDown', text:'\r'});
    await tab.send('Input.dispatchKeyEvent', {...key, type:'keyUp'});
  }
  await press();
  await tab.waitFor('notices.length === 1');
  assert.deepEqual(await tab.evaluate('signed'), []);
  await tab.evaluate('who="ada"; member.removed=true');
  await press();
  await tab.waitFor('notices.length === 2');
  assert.deepEqual(await tab.evaluate('signed'), []);
  await tab.evaluate('member.removed=false');
  await press();
  await tab.waitFor('signed.length === 1');
  assert.deepEqual(await tab.evaluate('[calls, signed]'), [3, ['assistant-2']]);
});

// Keep the first action in flight while Chromium handles real editing gestures.
async function pendingParagraph(t, suffix = ' path') {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_set_reading(_, id, text) {
      const record = 'tl:so.tilo.notes:root-book/' + id;
      return JSON.stringify({ok:true, handle:1, body:'<textarea class="w-block-editor" data-a="edit"'
        + ' data-k="words" data-field="body" data-record="' + record + '">' + text + '</textarea>'});
    }
    export function web_open_app() { return web_set_reading(1, 'one', 'Garden'); }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      return JSON.stringify({ok:true, pressed:cmd.note ? [{
        resource:cmd.note.record, action:'edit-block',
        argument:{block:'body.0', before:cmd.note.before, text:cmd.text},
      }] : []});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const {createWorkspaceClient} = await import('/shell/client.mjs');
    window.calls = [];
    window.receipts = [];
    window.toasts = [];
    window.gate = Promise.withResolvers();
    window.peer = {
      workspace:'garden', userPublicKey:'editor', resourceScope:{workspace:'garden'},
      actions:{
        async catalogue({provider, target}) { return {rows:[{provider, address:target}]}; },
        async once(target, arg) {
          calls.push([peer.workspace, target.address.resource, arg.before, arg.text]);
          return {state:'accepted', invocation:calls.length};
        },
        async observe(id) {
          const result = id === 1 ? await gate.promise : {state:'succeeded'};
          receipts.push(result.state);
          return result;
        },
      },
    };
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/notes', appId:'so.tilo.notes', client:createWorkspaceClient(peer),
      onReady, onToast:message => toasts.push(message),
    }));
    window.note = () => pane.surface.querySelector('textarea');
    window.original = note();
    original.focus();
    original.setSelectionRange(6, 6);
    window.wouldWarn = () => !window.dispatchEvent(new Event('beforeunload', {cancelable:true}));
    window.clean = !wouldWarn();
    document.addEventListener('input', () => { window.queued = wouldWarn(); }, {once:true});
  })()`);
  await tab.send('Input.insertText', {text:suffix});
  await t.waitFor(async () => assert.equal(await tab.evaluate('calls.length'), 1), {timeout:5000});
  return tab;
}

async function nativeHistory(tab, redo = false) {
  for (const type of ['rawKeyDown', 'keyUp']) {
    await tab.send('Input.dispatchKeyEvent', {type, key:'z', code:'KeyZ', windowsVirtualKeyCode:90, modifiers:redo ? 10 : 2});
  }
}

test('leaving warns while typing and awaiting the receipt but not after a confirmed save', async t => {
  const tab = await pendingParagraph(t);
  assert.deepEqual(await tab.evaluate('[clean, queued, wouldWarn(), calls.length]'), [true,true,true,1]);
  await tab.evaluate("gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length === 1 && !wouldWarn()'), true));
  assert.deepEqual(await tab.evaluate('[calls.length, original.value]'), [1,'Garden path']);
});

test('a refused draft warns on leaving without replay and releases the warning on disposal', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate("gate.resolve({state:'failed',error:{code:'permission-denied'}})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('toasts.length'), 1));
  assert.deepEqual(await tab.evaluate('[wouldWarn(), original.value, calls.length]'), [true,'Garden path',1]);
  assert.equal(await tab.evaluate('pane.dispose(); wouldWarn()'), false);
});

test('leaving tracks the merged passage through a second edit and releases only after its receipt', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate(`window.second = Promise.withResolvers();
    const observe = peer.actions.observe;
    peer.actions.observe = id => id === 2 ? second.promise : observe(id);`);
  await tab.send('Input.insertText',{text:' by'});
  await tab.send('Input.insertText',{text:' sea'});
  await tab.evaluate("original.blur(); gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('calls.length'),2));
  assert.deepEqual(await tab.evaluate('[wouldWarn(),calls.map(c=>c.slice(2))]'),
    [true,[['Garden','Garden path'],['Garden path','Garden path by sea']]]);
  await tab.evaluate("second.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('wouldWarn()'),false));
  assert.equal(await tab.evaluate('calls.length'),2);
});

test('a refused title still warns after another field saves and stops when the record leaves', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate(`window.wouldWarn = () => !window.dispatchEvent(new Event('beforeunload', {cancelable:true}));
    const once = peer.actions.once;
    peer.actions.once = (target, arg) => {
      if (!arg.field) return once(target, arg);
      calls.push([target.address.resource,arg]);
      return {state:'failed',error:{code:'permission-denied'}};
    };
    start(titleField())`);
  assert.equal(await tab.evaluate('wouldWarn()'),false);
  await tab.send('Input.insertText',{text:' plan'});
  assert.equal(await tab.evaluate('wouldWarn()'),true);
  await tab.evaluate('start(description())');
  await tab.send('Input.insertText',{text:' tomorrow'});
  await tab.evaluate('description().blur(); offer.resolve()');
  await tab.until('warnings.length === 1 && calls.length === 2');
  await tab.evaluate("write.resolve({state:'succeeded'})");
  await tab.until("saved[1] === 'Walk tomorrow' && shown.length > 1");
  assert.deepEqual(await tab.evaluate('[wouldWarn(),titleField().value,calls.length]'),[true,'Harbor plan',2]);
  await tab.evaluate("pane.setReading('two',''); saved=['Library','Club']; pane.refresh()");
  await tab.until("titleField().value === 'Library'");
  assert.deepEqual(await tab.evaluate('[wouldWarn(),calls.length]'),[false,2]);
});

test('an unknown receipt keeps the merged title unsaved without retry', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate(`window.wouldWarn = () => !window.dispatchEvent(new Event('beforeunload', {cancelable:true}));
    start(titleField())`);
  for (const text of [' by', ' boat']) await tab.send('Input.insertText',{text});
  await tab.evaluate('titleField().blur(); offer.resolve()');
  await tab.until('calls.length === 1');
  assert.deepEqual(await tab.evaluate('[wouldWarn(),calls[0][1].value]'), [true,'Harbor by boat']);
  await tab.evaluate("write.resolve({state:'unknown'})");
  await tab.until('warnings.length === 1');
  await tab.evaluate('pane.refresh()');
  await tab.until('shown.length > 1');
  assert.deepEqual(await tab.evaluate('[wouldWarn(),titleField().value,saved[0],calls.length]'),
    [true,'Harbor by boat','Harbor',1]);
  assert.equal(await tab.evaluate('pane.dispose(); wouldWarn()'),false);
});

test('a pending edit cannot warn or write for the next workspace member', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate(`window.wouldWarn = () => !window.dispatchEvent(new Event('beforeunload', {cancelable:true}));
    window.old = titleField(); start(old)`);
  await tab.send('Input.insertText',{text:' private'});
  await tab.evaluate('old.blur()');
  await tab.until('!!window.checking && wouldWarn()');
  assert.equal(await tab.evaluate("peer.userPublicKey='visitor'; wouldWarn()"),false);
  await tab.evaluate('pane.refresh(); offer.resolve()');
  await tab.until('!old.isConnected');
  assert.deepEqual(await tab.evaluate('[wouldWarn(),calls,titleField().value]'),[false,[],'Harbor']);
});

test('a pending paragraph keeps native undo across an older empty read', async t => {
  const tab = await pendingParagraph(t, ' mistake');
  await tab.evaluate("original.setSelectionRange(7,14,'backward'); pane.setReading('one', '')");
  assert.deepEqual(await tab.evaluate(`[original.value, document.activeElement === original,
    original.selectionStart, original.selectionEnd, original.selectionDirection]`),
    ['Garden mistake', true, 7, 14, 'backward']);
  await nativeHistory(tab);
  assert.equal(await tab.evaluate('original.value'), 'Garden');
  await tab.evaluate("pane.setReading('two', 'River')");
  const selection = '[note().dataset.record, note().value, note() === document.activeElement]';
  const other = ['tl:so.tilo.notes:root-book/two', 'River', false];
  assert.deepEqual(await tab.evaluate(selection), other);
  await tab.evaluate("gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 2), {timeout:5000});
  assert.deepEqual(await tab.evaluate('calls'), [
    ['garden', 'tl:so.tilo.notes:root-book/one', 'Garden', 'Garden mistake'],
    ['garden', 'tl:so.tilo.notes:root-book/one', 'Garden mistake', 'Garden'],
  ]);
  assert.deepEqual(await tab.evaluate(selection), other);
});

test('repeated native undo and redo survive a stale read and a confirmed note follows a peer edit', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate("original.setSelectionRange(1,5,'forward'); pane.setReading('one','')");
  assert.deepEqual(await tab.evaluate('[original.selectionStart, original.selectionEnd, original.selectionDirection]'),
    [1, 5, 'forward']);
  for (const redo of [false, true, false, true]) {
    await nativeHistory(tab, redo);
    assert.equal(await tab.evaluate('original.value'), redo ? 'Garden path' : 'Garden');
  }
  await tab.evaluate('original.setSelectionRange(11,11)');
  await tab.send('Input.insertText', {text:'way'});
  await tab.evaluate("gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 2), {timeout:5000});
  assert.deepEqual(await tab.evaluate('calls.map(c => c.slice(2))'), [['Garden','Garden path'], ['Garden path','Garden pathway']]);
  await tab.evaluate("pane.setReading('one','New garden')");
  assert.equal(await tab.evaluate('original.value'), 'Garden pathway');
  assert.equal(await tab.evaluate('original.blur(); original.value'), 'New garden');
});

test('a refused paragraph stays available to copy without replaying it on the next record', async t => {
  const tab = await pendingParagraph(t);
  await tab.send('Input.insertText', {text:'way'});
  await tab.evaluate("original.blur(); gate.resolve({state:'failed',error:{code:'permission-denied'}})");
  await t.waitFor(async () => assert.match(await tab.evaluate('toasts[0]'), /couldn’t be saved/), {timeout:5000});
  await tab.evaluate("pane.setReading('one',''); original.focus(); original.setSelectionRange(14,14)");
  assert.equal(await tab.evaluate('original.value'), 'Garden pathway');
  await tab.send('Input.insertText', {text:'!'});
  await tab.evaluate("original.blur(); pane.setReading('two','River'); note().focus(); note().setSelectionRange(5,5)");
  await tab.send('Input.insertText', {text:' bank'});
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 2), {timeout:5000});
  assert.deepEqual(await tab.evaluate('[calls, receipts, note().value]'), [[
    ['garden', 'tl:so.tilo.notes:root-book/one', 'Garden', 'Garden path'],
    ['garden', 'tl:so.tilo.notes:root-book/two', 'River', 'River bank'],
  ], ['failed','succeeded'], 'River bank']);
});

async function taskDate(t, initial = '', kind = 'date') {
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      window.saved = [];
      return JSON.stringify({ok:true, handle:1, body:
        '<input aria-label="Due" value="${initial}" type="${kind}" class="w-input" data-k="due" data-a="edit"><button>Next</button>'});
    }
    export function web_act(handle, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind === 'edit') window.saved.push(cmd.text);
      return JSON.stringify({ok:true, body:'<button>Next</button>'});
    }
    export function web_set_reading(handle, name, raw) {
      return JSON.stringify({ok:true, body:JSON.parse(raw).html});
    }
    export function web_close_app() {}
  `);
  await tab.send('Emulation.setLocaleOverride', {locale:'de-DE'});
  await tab.evaluate(`(async () => {
    document.documentElement.lang = 'en';
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.owner = {workspace:'garden', onChanges(){return () => {};}};
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/tasks', appId:'so.tilo.tasks', client:owner, onReady}));
    window.date = pane.surface.querySelector('input');
    window.paint = html => pane.setReading('fixture', {html});
    window.original = date.outerHTML;
    date.focus();
  })()`);
  const key = async (key, code, windowsVirtualKeyCode, text = '') => {
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key, code, windowsVirtualKeyCode, text});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key, code, windowsVirtualKeyCode});
  };
  const type = async digits => {
    for (const c of digits) await key(c, 'Digit' + c, c.charCodeAt(0), c);
  };
  return {tab, key, type};
}

test('a time field cancels a draft and commits a keyboard step once', async t => {
  const {tab, key, type} = await taskDate(t, '14:00', 'time');
  await type('04');
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '16:00']);
  await key('Escape', 'Escape', 27);
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '14:00']);
  await tab.evaluate('date.blur(); date.focus()');
  await key('ArrowUp', 'ArrowUp', 38);
  await tab.evaluate('date.blur()');
  assert.deepEqual(await tab.evaluate('saved'), ['15:00']);
});

test('a task stays editable until its date is committed', async t => {
  const {tab, key, type} = await taskDate(t);
  await tab.send('Emulation.setTimezoneOverride', {timezoneId:'Pacific/Kiritimati'});
  await type('12262026');
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '2026-12-26']);
  await key('Escape', 'Escape', 27);
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '']);
  await tab.evaluate('date.blur(); date.focus()');
  await type('12262026');
  await key('Tab', 'Tab', 9);
  // Chromium can tab to the calendar button inside the native control.
  if (await tab.evaluate('document.activeElement === date')) await key('Tab', 'Tab', 9);
  assert.deepEqual(await tab.evaluate('saved'), ['2026-12-26']);
});

test('an existing date can be corrected or cancelled, including an early year', async t => {
  const {tab, key, type} = await taskDate(t, '2025-12-26');
  await tab.send('Emulation.setTimezoneOverride', {timezoneId:'America/Los_Angeles'});
  await key('ArrowRight', 'ArrowRight', 39);
  await key('ArrowRight', 'ArrowRight', 39);
  await type('2026');
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '2026-12-26']);
  await key('Escape', 'Escape', 27);
  assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '2025-12-26']);
  await type('0002');
  await key('Enter', 'Enter', 13);
  await key('Tab', 'Tab', 9);
  assert.deepEqual(await tab.evaluate('saved'), ['0002-12-26']);
});

test('a native day step still saves immediately once', async t => {
  const {tab, key} = await taskDate(t, '2026-12-26');
  await key('ArrowRight', 'ArrowRight', 39);
  await key('ArrowUp', 'ArrowUp', 38);
  assert.deepEqual(await tab.evaluate('saved'), ['2026-12-27']);
});

test('the native calendar picker commits its selection once', async t => {
  const {tab, key} = await taskDate(t, '2026-12-26');
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'ArrowDown', code:'ArrowDown',
    windowsVirtualKeyCode:40, modifiers:1});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'ArrowDown', code:'ArrowDown', windowsVirtualKeyCode:40});
  assert.equal(await tab.evaluate('date.matches(":open")'), true);
  await key('ArrowRight', 'ArrowRight', 39);
  await key('Enter', 'Enter', 13);
  assert.deepEqual(await tab.evaluate('saved'), ['2026-12-27']);
});

test('date field retains native edits without a bubbled keydown through a same-field redraw', async t => {
  const {tab, key, type} = await taskDate(t);
  await tab.evaluate(`date.addEventListener('keydown', e => {
    if (/^[0-9]$/.test(e.key)) e.stopPropagation();
  }); true`);
  await type('12262');
  assert.equal(await tab.evaluate("paint(original + '<span>Updated</span>')"), true);
  await type('026');
  assert.deepEqual(await tab.evaluate('[saved, date.value, document.activeElement === date]'),
    [[], '2026-12-26', true]);
  await key('Enter', 'Enter', 13);
  await tab.evaluate('date.blur()');
  assert.deepEqual(await tab.evaluate('saved'), ['2026-12-26']);
});

test('date field cancels a partial deletion and commits a full clear just once', async t => {
  const {tab, key} = await taskDate(t, '2026-12-26');
  await key('Delete', 'Delete', 46);
  await key('Escape', 'Escape', 27);
  assert.deepEqual(await tab.evaluate('[date.value, saved]'), ['2026-12-26', []]);
  for (let i = 0; i < 3; i++) {
    await key('Delete', 'Delete', 46);
    if (i < 2) await key('ArrowRight', 'ArrowRight', 39);
  }
  assert.deepEqual(await tab.evaluate('[date.value, date.validity.badInput, saved]'), ['', false, []]);
  await tab.evaluate('date.blur()');
  assert.deepEqual(await tab.evaluate('saved'), ['']);
});

test('date field drops a draft when a different record uses the same key', async t => {
  const {tab, type} = await taskDate(t);
  await type('12262026');
  assert.equal(await tab.evaluate(`paint(original.replace('<input', '<input data-record="other"'))`), true);
  assert.deepEqual(await tab.evaluate(`[saved, date.isConnected, pane.surface.querySelector('input').value]`),
    [[], false, '']);
});

test('date field cannot write after navigation, disablement, owner change or a newer value', async t => {
  const {tab, type} = await taskDate(t);
  for (const change of [
    "paint('<button>Back</button>')",
    "paint(original.replace('<input', '<input disabled'))",
    "owner.workspace = 'orchard'; paint(original)",
    "paint(original.replace('value=\"\"', 'value=\"2026-12-27\"'))",
    "date.dataset.lvl = 'another'",
    "pane.dispose()",
  ]) {
    await tab.evaluate(`paint(original + '<button>Next</button>'); window.date = pane.surface.querySelector('input'); date.focus()`);
    await type('12262026');
    assert.deepEqual(await tab.evaluate('[saved, date.value]'), [[], '2026-12-26'], change);
    await tab.evaluate(change + '; date.blur()');
    assert.deepEqual(await tab.evaluate('saved'), [], change);
  }
});

test('date field ignores a synthetic blur and leaves the other date alone', async t => {
  const {tab, type} = await taskDate(t);
  await tab.evaluate(`paint(original + original.replace('data-k="due"', 'data-k="end"').replace('value=""', 'value="2026-12-29"'))`);
  await type('12262026');
  const held = await tab.evaluate(`(() => {
    date.dispatchEvent(new FocusEvent('focusout', {bubbles:true}));
    return [document.activeElement === date, saved, pane.surface.querySelector('[data-k=end]').value];
  })()`);
  assert.deepEqual(held, [true, [], '2026-12-29']);
  await tab.evaluate("pane.surface.querySelector('[data-k=end]').focus()");
  assert.deepEqual(await tab.evaluate('saved'), ['2026-12-26']);
});

test('a workspace change retires native history even for identical paragraph markup', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate(`peer.workspace = 'orchard'; peer.resourceScope = {workspace:'orchard'};
    pane.setReading('one','Garden'); note().focus(); note().setSelectionRange(6,6)`);
  await nativeHistory(tab);
  assert.deepEqual(await tab.evaluate('[original.isConnected, note().value]'), [false, 'Garden']);
  await tab.send('Input.insertText', {text:' gate'});
  await tab.evaluate("gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 2), {timeout:5000});
  assert.deepEqual(await tab.evaluate('calls'), [
    ['garden', 'tl:so.tilo.notes:root-book/one', 'Garden', 'Garden path'],
    ['orchard', 'tl:so.tilo.notes:root-book/one', 'Garden', 'Garden gate'],
  ]);
});

test('check events carry the new Boolean once and bound switches still toggle', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    window.checks = [];
    window.gestures = [];
    export function web_gesture(handle, raw) {
      window.gestures.push([JSON.parse(raw).key, navigator.userActivation.isActive]);
      return web_act(handle, raw);
    }
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:
        '<label><input type="checkbox" role="switch" data-k="record" data-a="fire" data-ev="check">Record</label>' +
        '<input type="checkbox" data-k="show" data-a="fire" data-ev="check" checked>' +
        '<input type="checkbox" data-k="locked" data-a="fire" data-ev="check" disabled>' +
        '<input type="checkbox" role="switch" data-k="bound" data-a="toggle">'});
    }
    export function web_act(handle, raw) {
      window.checks.push(JSON.parse(raw));
      return JSON.stringify({ok:true, pressed:[]});
    }
    export function web_close_app() {}
  `);
  const point = await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    await new Promise(onReady => window.pane = mountTilolangApp({container:document.body,
      appDir:'apps/tl/notes', appId:'so.tilo.notes', client:{onChanges(){return ()=>{};}}, onReady}));
    const box = pane.surface.querySelector('input[data-k="record"]').getBoundingClientRect();
    return {x:box.x + box.width/2, y:box.y + box.height/2};
  })()`);
  const record = value => ({kind:'fire', level:'root', key:'record', event:'check', value});
  await tab.send('Input.dispatchMouseEvent', {type:'mousePressed', ...point, button:'left', buttons:1, clickCount:1});
  assert.deepEqual(await tab.evaluate('window.checks'), []);
  await tab.send('Input.dispatchMouseEvent', {type:'mouseReleased', ...point, button:'left', buttons:0, clickCount:1});
  assert.deepEqual(await tab.evaluate('window.checks'), [record(true)]);
  for (const type of ['keyDown', 'keyUp']) {
    await tab.send('Input.dispatchKeyEvent', {type, key:' ', code:'Space', windowsVirtualKeyCode:32, text:type === 'keyDown' ? ' ' : ''});
  }
  assert.deepEqual(await tab.evaluate('window.checks'), [record(true), record(false)]);
  assert.deepEqual(await tab.evaluate('window.gestures'), [['record', true], ['record', true]]);
  const events = await tab.evaluate(`(() => {
    for (const key of ['show', 'locked', 'bound']) {
      pane.surface.querySelector('input[data-k="' + key + '"]').click();
    }
    return window.checks;
  })()`);
  assert.deepEqual(events, [
    record(true), record(false),
    {kind:'fire', level:'root', key:'show', event:'check', value:false},
    {kind:'toggle', level:'root', key:'bound', checked:true},
  ]);
});

test('an overlapping workspace read cannot rewind the next signed paragraph edit', async t => {
  const tab = await fixture(t, `
    const resource = 'tl:so.tilo.notes:root-book/one';
    let bound = '';
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:'<textarea class="w-block-editor" data-a="edit"'
        + ' data-k="words" data-field="body" data-record="' + resource + '">' + bound + '</textarea>'});
    }
    export function web_hydrate(_, raw) {
      bound = JSON.parse(raw)[0][1];
      window.rendered.push(bound);
      return web_open_app();
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (!cmd.note) return '{"ok":true}';
      if (cmd.note.before !== bound) return '{"ok":false}';
      bound = cmd.text;
      return JSON.stringify({ok:true, pressed:[{resource, action:'edit-block',
        argument:{block:'body.0', before:cmd.note.before, text:cmd.text}}]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.calls = [];
    window.rendered = [];
    window.saved = 'S';
    window.gate = Promise.withResolvers();
    window.reads = 0;
    const client = {
      workspace:'garden', peer:{workspace:'garden', userPublicKey:'editor', resourceScope:{workspace:'garden'}},
      onChanges() {},
      async read(id, key) {
        if (id.startsWith('store:')) return {records:[{record:'one'}]};
        reads++;
        return {records:[{document:saved}]};
      },
      async resolveTarget(provider, action, {resource}) {return {provider,address:{resource,action}};},
      async invoke(target,arg) {
        calls.push([arg.before,arg.text]);
        await gate.promise;
        saved = arg.text;
      },
    };
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/notes', appId:'so.tilo.notes', client, onReady,
    }));
    window.field = pane.surface.querySelector('textarea');
    field.focus();
    field.setSelectionRange(1,1);
  })()`);
  await tab.send('Input.insertText', {text:'a'});
  await t.waitFor(async () => assert.equal(await tab.evaluate('calls.length'), 1), {timeout:5000});
  await tab.evaluate('window.start = reads; pane.refresh()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('reads > start'), true));
  await tab.send('Input.insertText', {text:'turday'});
  await tab.evaluate('field.blur(); gate.resolve()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('rendered.at(-1)'), 'Saturday'), {timeout:5000});
  assert.deepEqual(await tab.evaluate('calls'), [['S','Sa'],['Sa','Saturday']]);
  // A cancelled composition emits the final input with no text change.
  await tab.evaluate(`field.focus();
    for (const type of ['beforeinput','input']) field.dispatchEvent(new InputEvent(type,
      {bubbles:true, inputType:'insertCompositionText', data:''}));
    field.blur(); saved = 'Sunday'; pane.refresh()`);
  await t.waitFor(async () => assert.equal(await tab.evaluate('field.value'), 'Sunday'));
  assert.equal(await tab.evaluate('calls.length'), 2);
});

test('a rate refusal keeps the draft and stops later edits from replaying the refused change', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate("pane.setLocale('de-DE'); gate.resolve({state:'failed', error:{code:'refused', message:'too many changes; slow down'}})");
  await t.waitFor(async () => assert.match(await tab.evaluate('toasts[0]'), /nicht gespeichert.*Kopiere/));
  await tab.send('Input.insertText', {text:'way'});
  await tab.evaluate("original.blur(); pane.setReading('one','Garden')");
  assert.deepEqual(await tab.evaluate('[original.value, calls.length, receipts]'), ['Garden pathway',1,['failed']]);
});

test('a successful paragraph receipt preserves native selection and Undo', async t => {
  const tab = await pendingParagraph(t);
  await tab.evaluate("original.setSelectionRange(1,5,'backward'); gate.resolve({state:'succeeded'})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 1));
  await tab.evaluate("pane.setReading('one','Garden path')");
  assert.deepEqual(await tab.evaluate(`[original === document.activeElement, original.selectionStart,
    original.selectionEnd, original.selectionDirection]`), [true,1,5,'backward']);
  await nativeHistory(tab);
  await tab.evaluate('original.blur()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('receipts.length'), 2));
  assert.deepEqual(await tab.evaluate('calls[1].slice(2)'), ['Garden path','Garden']);
});

test('the full title follows its provisional note through creation exactly once', async t => {
  const tab = await fixture(t, `
    let record, title = '';
    const render = pressed => JSON.stringify({ok:true,handle:1,pressed,body:record
      ? '<textarea data-single-line data-k="name" data-a="edit" data-field="dpj7scfe" data-record="'
        + record + '">' + title + '</textarea>'
      : '<button data-ev="press" data-k="new">New note</button>'});
    export default function init() {}
    export function web_open_app() {return render([]);}
    export function web_hydrate() {window.assigned = true; title = ''; return render([]);}
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.key === 'new') {
        record = 'tl:so.tilo.notes:book/temp';
        return render([{action:'new-note',resource:'tl:so.tilo.notes:book',opens:true,
          provisional:'book/temp',argument:{}}]);
      }
      if (cmd.kind === 'show_made') {
        if (!window.assigned) return '{"ok":false}';
        record = cmd.resources[0];
      }
      if (cmd.kind === 'edit') {
        title = cmd.text;
        return render([{action:'edit-text',resource:record,argument:{field:'dpj7scfe',value:title}}]);
      }
      return render([]);
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.gate = Promise.withResolvers();
    window.calls = [];
    window.created = false;
    const client = {
      workspace:'garden',peer:{workspace:'garden',userPublicKey:'editor',resourceScope:{workspace:'garden'}},
      async resolveTarget(provider, action, {resource}) { return {provider,address:{resource,action}}; },
      onChanges() {},
      async read(provider) {
        if (!created) {
          if (window.prior) await prior.promise;
          return {records:[]};
        }
        if (provider.startsWith('store:')) {
          window.reading = true;
          await gate.promise;
          return {records:[{record:'book'}]};
        }
        return {records:[{document:'aa11'}]};
      },
      async invoke(app, action, arg, opts) {
        if (action === 'new-note') {
          window.created = true;
          return {resources:['tl:so.tilo.notes:book/one']};
        }
        calls.push([app.address.action,action.field,action.value,app.address.resource]);
        return {};
      },
    };
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/notes', appId:'so.tilo.notes', client, onReady,
    }));
    window.titleField = () => pane.surface.querySelector('textarea');
    window.prior = Promise.withResolvers();
    pane.refresh();
    pane.surface.querySelector('[data-k="new"]').click();
  })()`);
  await t.waitFor(async () => assert.equal(await tab.evaluate('created'), true));
  await tab.evaluate('titleField().focus()');
  await tab.send('Input.insertText',{text:'H'});
  await tab.evaluate('prior.resolve()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('window.reading'), true));
  for (const text of 'arbor walk - plan') await tab.send('Input.insertText',{text});
  await tab.evaluate("titleField().setSelectionRange(2,7,'backward'); gate.resolve()");
  await t.waitFor(async () => assert.equal(await tab.evaluate('titleField().dataset.record'), 'tl:so.tilo.notes:book/one'));
  assert.deepEqual(await tab.evaluate('[titleField().value, titleField().selectionStart, titleField().selectionEnd, titleField().selectionDirection, titleField() === document.activeElement]'),
    ['Harbor walk - plan',2,7,'backward',true]);
  await tab.evaluate('titleField().blur()');
  await t.waitFor(async () => assert.deepEqual(await tab.evaluate('calls'), [['edit-text','dpj7scfe','Harbor walk - plan','tl:so.tilo.notes:book/one']]));
});

// Use the same typed title and passage parameters as the compiled Tasks package.
async function taskEditors(t) {
  const tab = await fixture(t, `
    const app = 'so.tilo.tasks';
    let id = 'one', title = 'Harbor', notes = 'Walk';
    const record = () => 'tl:' + app + ':root-list/' + id;
    const field = (name, value, attrs) => '<textarea data-a="edit" data-k="' + name
      + '" data-field="' + name + '" data-record="' + record() + '" ' + attrs + '>' + value + '</textarea>';
    const render = () => JSON.stringify({ok:true,handle:1,body:id
      ? field('oidkt4g5',title,'data-single-line') + field('ftjnco6i',notes,'class="w-block-editor"')
      : '<p>Unavailable</p>'});
    export default function init() {}
    export function web_open_app() {return render();}
    export function web_set_reading(_, key) {
      if (!['two','three'].includes(key)) return '{"ok":true}';
      id = key;
      return render();
    }
    export function web_hydrate(_, raw) {
      const reading = JSON.parse(raw);
      if (reading.forget?.length) id = null;
      else [title, notes] = JSON.parse(reading[0][1]);
      window.shown.push([id,title,notes]);
      return render();
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind !== 'edit') return '{"ok":true}';
      if (cmd.note && notes !== cmd.note.before) return '{"ok":false}';
      const action = cmd.note ? 'edit-block' : 'edit-text';
      const argument = cmd.note ? {block:'ftjnco6i.0',before:notes,text:cmd.text}
        : {field:'oidkt4g5',value:cmd.text};
      if (cmd.note) notes = cmd.text;
      else title = cmd.text;
      return JSON.stringify({ok:true,pressed:[{resource:record(),action,argument}]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    const {createWorkspaceClient} = await import('/shell/client.mjs');
    window.shown = []; window.calls = []; window.warnings = [];
    window.saved = ['Harbor','Walk'];
    window.offer = Promise.withResolvers(); window.write = Promise.withResolvers();
    window.peer = {workspace:'garden',userPublicKey:'editor',resourceScope:{workspace:'garden'},
      actions:{
        async catalogue({provider,target}) {
          window.checking = true;
          await offer.promise;
          return {rows:[{provider,address:target}]};
        },
        async once(target,arg) {
          calls.push([target.address.resource,arg]);
          const result = await write.promise;
          if (result.state === 'succeeded') saved[arg.field ? 0 : 1] = arg.value ?? arg.text;
          return result;
        },
      }};
    const client = createWorkspaceClient(peer);
    client.hasAction = async () => false;
    client.read = async provider => {
      if (provider !== 'so.tilo.tasks' && provider !== 'store:so.tilo.tasks') return {records:[]};
      if (provider.startsWith('store:')) return {records:saved ? [{record:'book'}] : []};
      const document = JSON.stringify(saved);
      if (window.slow) {
        const gate = window.slow;
        window.slow = null;
        await gate.promise;
      }
      return {records:[{document}]};
    };
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/tasks', appId:'so.tilo.tasks', client, onReady,
      onToast:message => warnings.push(message),
    }));
    window.titleField = () => pane.surface.querySelector('textarea');
    window.description = () => pane.surface.querySelector('.w-block-editor');
    window.start = field => {field.focus(); field.setSelectionRange(field.value.length,field.value.length)};
  })()`);
  tab.until = expression => t.waitFor(async () => assert.equal(await tab.evaluate(expression), true, expression), {timeout:5000});
  return tab;
}

test('a pending task title leaves its description live and a late read cannot rewind either save', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate('offer.resolve(); start(titleField())');
  await tab.send('Input.insertText',{text:' loop'});
  await tab.evaluate("titleField().blur(); saved[1] = 'Pier'; pane.refresh()");
  await tab.until("description().value === 'Pier' && calls.length === 1");
  assert.equal(await tab.evaluate('titleField().value'), 'Harbor loop');
  await tab.evaluate('start(description())');
  await tab.send('Input.insertText',{text:' walk'});
  await tab.evaluate('description().blur(); window.delay = window.slow = Promise.withResolvers(); pane.refresh()');
  await tab.until('!window.slow');
  await tab.evaluate("write.resolve({state:'succeeded'})");
  await tab.until("saved[1] === 'Pier walk'");
  await tab.evaluate('delay.resolve()');
  await tab.until("shown.at(-1)[2] === 'Pier walk'");
  const record = 'tl:so.tilo.tasks:root-list/one';
  assert.deepEqual(await tab.evaluate('calls'), [
    [record,{field:'oidkt4g5',value:'Harbor loop'}],
    [record,{block:record+'#ftjnco6i.0',before:'Pier',text:'Pier walk'}],
  ]);
  assert.deepEqual(await tab.evaluate('shown'), [
    ['one','Harbor','Walk'], ['one','Harbor','Pier'], ['one','Harbor loop','Pier walk'],
  ]);
});

test('a previous task cannot hold a new task behind its edit or prevent a withdrawal', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate('offer.resolve(); start(description())');
  await tab.send('Input.insertText',{text:' west'});
  await tab.evaluate("description().blur(); pane.setReading('two',''); saved=['Library','Club']; pane.refresh()");
  await tab.until("description().value === 'Club'");
  await tab.evaluate('start(description())');
  await tab.send('Input.insertText',{text:' outing'});
  await tab.evaluate('saved=null; pane.refresh()');
  await tab.until('!description()');
  await tab.evaluate("write.resolve({state:'cancelled'}); saved=['Restored','Return']; pane.setReading('three',''); pane.refresh()");
  await tab.until("description()?.value === 'Return'");
  await tab.evaluate("start(titleField())");
  await tab.send('Input.insertText',{text:' plan'});
  await tab.evaluate('titleField().blur()');
  await tab.until("warnings.length === 1");
  assert.deepEqual(await tab.evaluate("calls.map(row=>row[0])"), ['tl:so.tilo.tasks:root-list/one','tl:so.tilo.tasks:root-list/three']);
});

test('a task title offer from a previous identity cannot send or transfer native history', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate('window.oldTitle=titleField(); start(oldTitle)');
  await tab.send('Input.insertText',{text:' private'});
  await tab.evaluate('oldTitle.blur()');
  await tab.until('!!window.checking');
  await tab.evaluate("peer.userPublicKey='visitor'; pane.refresh(); offer.resolve()");
  await tab.until('!oldTitle.isConnected');
  await tab.evaluate('start(titleField())');
  await nativeHistory(tab);
  assert.deepEqual(await tab.evaluate('[titleField().value,calls]'), ['Harbor',[]]);
});

test('a refused title stays copyable without replay after more input or a record change', async t => {
  const tab = await taskEditors(t);
  await tab.evaluate('offer.resolve(); start(titleField())');
  await tab.send('Input.insertText',{text:' path'});
  await tab.evaluate("titleField().blur(); write.resolve({state:'failed',error:{code:'permission-denied'}})");
  await tab.until('warnings.length === 1');
  await tab.evaluate('start(titleField())');
  await tab.send('Input.insertText',{text:'!'});
  await tab.evaluate('titleField().blur(); pane.refresh()');
  await tab.until('shown.length > 1');
  assert.equal(await tab.evaluate('titleField().value'), 'Harbor path!');
  await tab.evaluate("pane.setReading('two',''); saved=['Map','Walk']; pane.refresh()");
  await tab.until("shown.at(-1)[1] === 'Map'");
  assert.deepEqual(await tab.evaluate('[calls.length,warnings.length,titleField().value]'), [1,1,'Map']);
});

test('a shrinking content pane follows only its original visible colour choice', async t => {
  const html = '<div class="w-nav-main"><div class="w-nav-content" style="height:420px;overflow:auto">' +
    '<div style="height:300px"></div><div class="w-color-picker" role="group" data-k="accent">' +
    '<button class="w-swatch" data-k="accent" data-val="0" aria-pressed="true">Red</button>' +
    '<button class="w-swatch" data-k="accent" data-val="1" aria-pressed="false">Blue</button>' +
    '</div><div style="height:600px"></div></div></div>';
  const tab = await fixture(t, `
    export default function init() {}
    export function web_open_app() {
      return JSON.stringify({ok:true, handle:1, body:${JSON.stringify(html)}});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.paint = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
    window.start = async () => {
      window.page?.dispose();
      window.selected = true;
      window.retired = new AbortController();
      const peer = {workspace:'studio',userPublicKey:'reader',actions:{retired:retired.signal},
        resourceScope:{workspace:'studio',origin:location.origin,hostDevice:'desk'}};
      const client = {peer, workspace:peer.workspace, onChanges(){}, async read(){return null;}};
      await new Promise(onReady => window.page = mountTilolangApp({container:document.body,
        appDir:'apps/tl/settings',appId:'so.tilo.settings',client,windowBar:{selected:()=>window.selected},onReady}));
      window.pane = page.surface.querySelector('.w-nav-content');
      window.picker = pane.querySelector('.w-color-picker');
      window.choice = picker.lastElementChild;
      choice.focus();
      await paint();
      return document.activeElement === choice && !pane.scrollTop &&
        choice.getBoundingClientRect().bottom <= pane.getBoundingClientRect().bottom;
    };
  })()`);
  for (const mode of ['visible', 'manual', 'inactive', 'retired', 'replacement', 'rebound', 'different', 'blur']) {
    assert.ok(await tab.evaluate('start()'), mode);
    if (mode === 'manual') await tab.evaluate('pane.scrollTop=400;paint()');
    if (mode === 'inactive') await tab.evaluate('window.selected=false');
    if (mode === 'retired') await tab.evaluate('retired.abort()');
    if (mode === 'replacement') await tab.evaluate('picker.replaceWith(picker.cloneNode(true))');
    if (mode === 'rebound') await tab.evaluate('picker.dataset.k="other"');
    if (mode === 'different') await tab.evaluate('choice.dataset.val="2"');
    if (mode === 'blur') await tab.evaluate('choice.blur()');
    const result = await tab.evaluate(`(async () => {
      const before = pane.scrollTop;
      pane.style.height = '170px';
      await paint();
      const row = pane.querySelector('button:last-child').getBoundingClientRect(), box = pane.getBoundingClientRect();
      return [document.activeElement === choice, document.activeElement === document.body,
        pane.scrollTop !== before, row.top >= box.top && row.bottom <= box.bottom, before,
        ...Array.from(pane.querySelectorAll('button'), b => b.ariaPressed)];
    })()`);
    const blurred = mode === 'replacement' || mode === 'blur';
    assert.deepEqual(result, [!blurred, blurred, mode === 'visible', mode === 'visible',
      mode === 'manual' ? 400 : 0, 'true', 'false'], mode);
  }
});

test('bound Settings slider keeps keyboard and drag previews until a current reading', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let sequence = 0;
    function body(n) {
      return '<div class="w-slider"><input type="range" class="w-slider-input" min="0.8" max="1.6" step="0.05" value="'+n+'" aria-valuetext="'+n+'" aria-label="Text size" data-k="scale" data-record="root-page" data-a="edit">' +
        '<span class="w-text numeric">123</span><span class="w-text secondary numeric">'+n+'</span></div>';
    }
    export function web_open_app(){return JSON.stringify({ok:true,handle:1,body:body(1)});}
    export function web_act(_,raw) {
      const cmd = JSON.parse(raw);
      if (cmd.kind !== 'edit') throw Error('unexpected command');
      return JSON.stringify({ok:true,body:body(cmd.text),pressed:[{call_id:'web-call-'+(++sequence),
        app:'so.tilo.settings.sections',provider:null,workspace:null,resource:'settings/appearance',
        action:'set-text-scale',argument:{value:Number(cmd.text)}}]});
    }
    export function web_set_reading(_,key,raw){
      if (key !== 'settings/appearance') return '{"ok":true}';
      return JSON.stringify({ok:true,body:body(JSON.parse(raw).text_scale)});
    }
    export function web_answer_call(_,id,raw){
      window.answers.push([id,JSON.parse(raw).ok]);
      return JSON.stringify({ok:true,body:body(1)});
    }
    export function web_hydrate(){return '{"ok":true}'}
    export function web_close_app(){}
  `);
  await tab.evaluate(`(async()=>{
    const {mountTilolangApp}=await import('/shell/tilolang-view.mjs');
    window.writes=[]; window.answers=[]; window.saved=1; window.reads=0; window.offline=false;
    const client=window.studio={workspace:'studio',peer:{workspace:'studio',userPublicKey:'anya'},
      onChanges(){return ()=>{}},
      async read(app,key,opts){
        if(key!=='settings/appearance')return {records:[]};
        if(!opts?.noDedupe)throw Error('stale read');
        document.body.dataset.read=String(++reads);
        if(offline)throw Error('offline');
        return {records:[{value:{text_scale:saved}}]};
      },
      async invoke(app,action,arg,opts){
        writes.push([app,action,arg.value,opts.resource]);
        return new Promise((ok,no)=>{
          window.finish=state=>{
            if(state==='deny')return no(Object.assign(Error('denied'),{code:'denied'}));
            saved=arg.value;
            if(state==='lost')return no(Error('connection lost'));
            ok({});
          };
          document.body.dataset.write=String(writes.length);
        });
      }};
    await new Promise(onReady=>window.pane=mountTilolangApp({container:document.body,appDir:'apps/tl/settings',appId:'so.tilo.settings',client,onReady}));
    window.box=pane.surface.querySelector('input');
    window.shows=n=>box.valueAsNumber===n && box.getAttribute('aria-valuetext')===String(n) &&
      pane.surface.querySelector('.secondary').textContent===String(n) &&
      pane.surface.querySelector('.numeric').textContent==='123';
    box.focus();
  })()`);
  const wait = expr => tab.waitFor(expr, {timeout:5000});
  const press = async (key,code) => {
    for (const type of ['keyDown','keyUp']) await tab.send('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode:code});
  };
  await wait('reads && shows(1)');
  await press('ArrowRight',39);
  await press('ArrowRight',39);
  await wait('writes.length===1 && shows(1.1) && box.hasAttribute("aria-busy")');
  await tab.evaluate('reads=0; pane.refresh(); true');
  await wait('reads && shows(1.1)');
  await tab.evaluate('finish("ok"); true');
  await wait('writes.length===2 && shows(1.1)');
  await tab.evaluate('finish("deny"); true');
  await wait('shows(1.05) && !box.hasAttribute("aria-busy")');
  await press('End',35);
  await wait('writes.length===3 && shows(1.6)');
  await tab.evaluate('offline=true; finish("lost"); true');
  await wait('box.hasAttribute("data-unconfirmed") && shows(1.6)');
  await tab.evaluate('offline=false; pane.refresh(); true');
  await wait('shows(1.6) && !box.hasAttribute("data-unconfirmed")');
  assert.equal(await tab.evaluate('document.activeElement===box'),true);
  assert.deepEqual(await tab.evaluate('writes'),[1.05,1.1,1.6].map(n=>['so.tilo.settings.sections','set-text-scale',n,'settings/appearance']));
  assert.deepEqual(await tab.evaluate('answers'),[['web-call-1',true],['web-call-2',false],['web-call-3',false]]);
  const {x,y,width}=await tab.evaluate('(()=>{const b=box.getBoundingClientRect();return {x:b.x,y:b.y+b.height/2,width:b.width}})()');
  for (const [type,offset] of [['mousePressed',width-6],['mouseMoved',width/2],['mouseReleased',width/2]]) {
    await tab.send('Input.dispatchMouseEvent',{type,x:x+offset,y,button:'left',buttons:type==='mouseReleased'?0:1,clickCount:1});
  }
  await wait('writes.length===4 && shows(1.2)');
  await tab.evaluate('offline=true; finish("ok"); true');
  await wait('saved===1.2 && shows(1.2) && box.hasAttribute("data-unconfirmed")');
  await tab.evaluate('offline=false; pane.refresh(); true');
  await wait('shows(1.2) && !box.hasAttribute("data-unconfirmed") && !box.hasAttribute("aria-busy")');
  await press('Home',36);
  await wait('shows(0.8) && box.hasAttribute("aria-busy")');
  // Blur explicitly drains the debounce queue after the owner has changed.
  await tab.evaluate('studio.peer.userPublicKey="ben"; box.blur(); pane.refresh(); true');
  await wait('shows(1.2) && !box.hasAttribute("aria-busy")');
  await tab.evaluate('pane.dispose(); true');
  assert.equal(await tab.evaluate('writes.length'),4);
});

test('rapid date steps keep focus through an earlier workspace read', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let id = 'one';
    function draw(value, pressed = []) {
      return JSON.stringify({ok:true, handle:1, pressed, body:
        '<input type="date" data-k="due" data-a="edit" data-field="day" data-record="root-tasks/'
        + id + '" value="' + value + '"><button data-k="next" data-ev="press">Next</button><output>' + saved.other + '</output><input aria-label="Other" value="">'});
    }
    export function web_open_app() { return draw(saved.one); }
    export function web_hydrate(_, raw) {
      rendered.push(JSON.parse(JSON.parse(raw)[0][1]));
      return draw(rendered.at(-1)[id]);
    }
    export function web_act(_, raw) {
      const cmd = JSON.parse(raw);
      if (cmd.key === 'next') {
        id = 'two';
        return draw(saved.two);
      }
      if (cmd.kind !== 'edit') return '{"ok":true}';
      return draw(cmd.text, [{resource:'tl:so.tilo.tasks:root-tasks/' + id,
        action:'edit-text', argument:{field:'day', value:cmd.text}}]);
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.saved = {one:'2026-12-31', two:'2027-01-10'};
    window.warnings = []; window.calls = []; window.rendered = []; window.keys = []; window.reads = 0;
    window.gate = Promise.withResolvers();
    const client = {
      workspace:'garden', onChanges() {},
      async read(id) {
        if (id.startsWith('store:')) return {records:[{record:'tasks'}]};
        reads++;
        return {records:[{document:JSON.stringify(saved)}]};
      },
      async invoke(app, action, args, {resource}) {
        calls.push(args.value);
        if (calls.length === 2 || calls.length === 8 || calls.length === 11) await gate.promise;
        if (calls.length === 9) throw Object.assign(new Error('permission denied'), {code:'denied'});
        saved[resource.split('/').at(-1)] = args.value;
        if (calls.length === 10) throw new Error('connection lost');
      },
    };
    await new Promise(onReady => window.pane = mountTilolangApp({
      container:document.body, appDir:'apps/tl/tasks', appId:'so.tilo.tasks', client, onReady, onToast:message => warnings.push(message),
    }));
    window.field = pane.surface.querySelector('input');
    field.focus();
    document.addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') keys.push(e.target === field);
    }, true);
  })()`);
  const press = async (key, windowsVirtualKeyCode) => {
    for (const type of ['rawKeyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent', {type, key, code:key, windowsVirtualKeyCode});
    }
  };
  // Exercise the day segment in this fixture's English Chromium control.
  await press('ArrowRight', 39);
  for (let i = 0; i < 7; i++) {
    await press('ArrowDown', 40);
    if (i === 1) await tab.evaluate('window.start = reads; saved.other = 12; pane.refresh()');
  }
  assert.deepEqual(await tab.evaluate('[reads > start, field.value, calls.length]'), [true, '2026-12-24', 2]);
  assert.equal(await tab.evaluate('pane.surface.querySelector("output").textContent'), '12');
  assert.deepEqual(await tab.evaluate('keys'), Array(7).fill(true));
  await tab.evaluate('gate.resolve()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('rendered.at(-1).one'), '2026-12-24'));
  assert.deepEqual(await tab.evaluate('calls'), [30,29,28,27,26,25,24].map(day => '2026-12-' + day));

  await tab.evaluate('window.gate = Promise.withResolvers()');
  await press('ArrowDown', 40);
  assert.equal(await tab.evaluate('calls.length'), 8);
  await tab.evaluate("pane.surface.querySelector('[data-k=next]').click(); window.field = pane.surface.querySelector('input'); field.focus(); gate.resolve()");
  await t.waitFor(async () => assert.equal(await tab.evaluate('rendered.at(-1).one'), '2026-12-23'));
  assert.deepEqual(await tab.evaluate('[document.activeElement === field, field.value, saved.two, calls.length]'), [true, '2027-01-10', '2027-01-10', 8]);

  await press('ArrowRight', 39);
  await press('ArrowDown', 40);
  await t.waitFor(async () => assert.deepEqual(await tab.evaluate('[warnings.length, field.value, document.activeElement === field]'), [1, '2027-01-10', true]));
  await tab.evaluate('window.start = reads');
  await press('ArrowDown', 40);
  await t.waitFor(async () => assert.equal(await tab.evaluate('reads > start && warnings.length === 2'), true));
  assert.deepEqual(await tab.evaluate('[calls.length, field.value, saved.two, document.activeElement === field, warnings.every(Boolean)]'), [10, '2027-01-09', '2027-01-09', true, true]);

  await tab.evaluate('window.gate = Promise.withResolvers()');
  await press('ArrowDown', 40);
  await t.waitFor(async () => assert.equal(await tab.evaluate('calls.length'), 11));
  await tab.evaluate('window.other = pane.surface.querySelector("input[aria-label=Other]"); other.focus()');
  await tab.send('Input.insertText', {text:'Maps'});
  await tab.evaluate('gate.resolve()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('rendered.at(-1).two'), '2027-01-08'));
  assert.deepEqual(await tab.evaluate('[document.activeElement === other, other.value, calls.length]'), [true, 'Maps', 11]);
});

test('workspace notices never hold up a page or follow a later operation, owner or read', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app() { return JSON.stringify({ok:true, handle:++next, body:'Opening'}); }
    export function web_set_reading() { return '{"ok":true}'; }
    export function web_hydrate(h) {
      draws[h] = (draws[h] ?? 0) + 1;
      return JSON.stringify({ok:true, body:'<button data-k="next" data-ev="press">Next</button>'});
    }
    export function web_act() { return JSON.stringify({ok:true,body:'Other record'}); }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const original = window.fetch;
    window.gate = Promise.withResolvers();
    window.fetch = async (url,...args) => {
      if (String(url).endsWith('/locales/de-DE.ftl')) {
        window.waiting = true;
        await gate.promise;
      }
      return original(url,...args);
    };
    const {mountTilolangApp} = await import('/shell/tilolang-view.mjs');
    window.draws = {}; window.notices = []; window.failures = []; window.writes = 0;
    window.panes = {};
    for (const name of ['refresh','owner','close','navigate','denied','offline']) {
      const client = {
        workspace:'garden', peer:{userPublicKey:'owner', workspace:'garden'}, onChanges() {},
        async invoke() { writes++; },
        async read(id, record) {
          if (id.startsWith('store:')) return {records:[{record:'tasks'}]};
          if (id === 'tilo.workspace' && record === 'workspace/members' && !client.recovered) {
            failures.push(name);
            throw new Error(name === 'offline' ? 'Failed to fetch' : 'Permission denied');
          }
          return {records:[{document:'{}'}]};
        },
      };
      const container = document.body.appendChild(document.createElement('section'));
      await new Promise((onReady, reject) => {
        const timeout = setTimeout(() => reject(new Error(name + ' ' + container.textContent.slice(-120))), 4000);
        const pane = mountTilolangApp({container,appDir:'apps/tl/tasks',appId:'so.tilo.tasks',
          client,locale:'de-DE',onToast:text => notices.push([name,text]),onReady:() => {clearTimeout(timeout); onReady();}});
        panes[name] = {pane, client};
      });
    }
    panes.refresh.client.recovered = true;
    panes.refresh.pane.refresh();
    panes.owner.client.peer.userPublicKey = 'other';
    panes.close.pane.dispose();
    panes.navigate.pane.surface.querySelector('button').click();
  })()`);
  await t.waitFor(async () => assert.deepEqual(await tab.evaluate('[draws[1], window.waiting, panes.navigate.pane.surface.textContent]'), [2,true,'Other record']));
  assert.deepEqual(await tab.evaluate('[failures.length, notices.length, writes]'), [6,0,0]);
  await tab.evaluate('gate.resolve()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'), 2));
  const notices = await tab.evaluate('Object.fromEntries(notices)');
  assert.match(notices.denied, /Mitglieder.*Eigentümer/);
  assert.match(notices.offline, /Mitglieder.*Verbindung/);
  assert.deepEqual(await tab.evaluate('[notices.length, writes]'), [2,0]);
});

test('global launcher focuses a live background tab by key and rejects stale or ambiguous owners', async t => {
  const {tab, key} = await browserTabs(t);
  await tab.evaluate('newTab().focus()');
  await key('Enter');
  await tab.waitFor('views.readings().length === 2', {timeout:5000});
  assert.deepEqual(await tab.evaluate(`(async () => {
    const {focusLauncherTab} = await import('/shell/window-tabs.mjs');
    const [first, second] = views.readings();
    const groups = new Map([['browser', views], ['notes', {}]]);
    const press = {resource:'tl:so.tilo.session:desktop:tab:' + first.key};
    let activations = 0;
    window.choose = () => focusLauncherTab(groups, press, () => {
      ++activations;
      views.setVisible(true);
    });
    views.setVisible(false);
    const rows = views.readings(true);
    const hidden = [views.readings().length, rows.length, rows.some(row => row.focused),
      views.session({...press, action:'focus'})];
    groups.set('duplicate', {readings:() => [{...first, title:second.title}]});
    const ambiguous = choose();
    groups.delete('duplicate');
    groups.set('other', {readings:() => [{...first, key:'other'}]});
    const chosen = choose();
    const focused = views.readings().find(row => row.focused)?.key === first.key &&
      document.activeElement === document.querySelector('.w-window-tab [role=tab][aria-selected=true]');
    views.session({...press, action:'close-tab'});
    views.setVisible(false);
    const stale = choose();
    recheck();
    const pending = views.readings(true).length;
    answer(false);
    return [...hidden, ambiguous, chosen, focused, stale, activations, pending];
  })()`), [0, 2, false, false, false, true, true, false, 1, 0]);
  await tab.waitFor('document.querySelector(".w-window-bar").hidden', {timeout:5000});
  assert.deepEqual(await tab.evaluate('[views.readings(true).length, choose()]'), [0, false]);
});

test('workspace selection keeps a retry through failure and retires late presentations', async t => {
  const tab = await fixture(t, `
    let next = 0;
    export default function init() {}
    export function web_open_app(_, path) {
      return JSON.stringify({ok:true, handle:++next, body:'<button>Local page</button>'});
    }
    export function web_close_app() {}
    export function web_act() {return '{"ok":true}';}
  `, {'apps/tl/notes/app.tl':'app so.tilo.notes "Notes" ()'});
  await checkWorkspaceSelection(tab);
});

async function checkWorkspaceSelection(tab) {
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.state = document.documentElement.dataset;
    window.ask = [];
    window.peerFor = workspace => ({workspace, workspaceName:workspace === 'press' ? 'Print Studio' : 'Book Club',
      origin:location.origin, userPublicKey:'a'.repeat(64)});
    window.route = {mode:'desktop', target:{app:'so.tilo.notes',
      scope:{kind:'workspace', workspace:'press', host:location.origin}}};
    window.shell = mountWebShell({route, peer:peerFor('press'), switchWorkspace(workspace) {
      const offer = Promise.withResolvers();
      ask.push({...offer, workspace});
      return offer.promise;
    }});
    window.retry = () => document.querySelector('dialog[open] button');
  })()`);
  const ready = name => tab.waitFor('state.arrival === "done" && state.workspace === ' +
    JSON.stringify(name) + ' && !retry()', {timeout:10000});
  await ready('Print Studio');
  assert.equal(await tab.evaluate('shell.client.route === route'), true);
  await tab.evaluate('window.late = shell.switchWorkspace("books"); true');
  for (let n = 0; n < 2; n++) {
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', text:'\r', windowsVirtualKeyCode:13});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', windowsVirtualKeyCode:13});
  }
  assert.equal(await tab.evaluate('ask.length'), 1);
  assert.deepEqual(await tab.evaluate('[state.arrival, !!state.workspace, retry() === document.activeElement]'),
    ['open', false, false]);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown', key:'Escape'});
  assert.equal(await tab.evaluate('document.activeElement.matches("dialog [role=status]")'), true);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Tab',windowsVirtualKeyCode:9});
  assert.equal(await tab.evaluate('retry() === document.activeElement'), true);
  await tab.send('Input.dispatchKeyEvent', {type:'keyDown', key:'Enter', text:'\r', windowsVirtualKeyCode:13});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp', key:'Enter', windowsVirtualKeyCode:13});
  await tab.evaluate('ask[1].resolve(null); true');
  await tab.waitFor('state.arrival === "stopped" && document.activeElement.matches("dialog [role=status]")');
  await tab.evaluate('shell.setLocale("de-DE")');
  await tab.waitFor('retry()?.textContent === "Noch einmal versuchen" && document.activeElement.matches("dialog [role=status]")');
  await tab.evaluate('retry().click(); ask[2].reject(Error("unavailable")); true');
  await tab.waitFor('state.arrival === "stopped" && document.activeElement.matches("dialog [role=status]")');
  await tab.waitFor('document.querySelector("dialog[open]").innerText.includes("Dieser Arbeitsbereich ließ sich nicht öffnen")');
  await tab.evaluate('retry().click(); ask[3].resolve(peerFor("press")); true');
  await tab.waitFor('state.arrival === "stopped" && document.activeElement.matches("dialog [role=status]")');
  assert.equal(await tab.evaluate('!!state.workspace'), false);
  await tab.evaluate('retry().click(); ask[4].resolve(peerFor("books")); true');
  await ready('Book Club');
  assert.deepEqual(await tab.evaluate(`[shell.client.workspace, shell.client.route.target.scope.workspace,
    shell.client.route.target.app, shell.client.route.mode, document.activeElement.matches('.w-split-primary')]`),
    ['books','books','so.tilo.notes','desktop',true]);
  await tab.evaluate('window.backAgain = shell.switchWorkspace("press"); ask[5].resolve(peerFor("press")); true');
  await ready('Print Studio');
  assert.equal(await tab.evaluate('ask[0].resolve(peerFor("books")); late'), false);
  assert.deepEqual(await tab.evaluate('[state.workspace, shell.client.workspace, ask.map(a=>a.workspace)]'),
    ['Print Studio','press',['books','books','books','books','books','press']]);
  await tab.evaluate('window.last = shell.switchWorkspace("books"); shell.dispose(); ask[6].resolve(peerFor("books")); true');
  assert.deepEqual(await tab.evaluate('last.then(ok=>[ok, !!retry(), !!state.workspace])'), [false,false,false]);
}

test('a replaced app cannot navigate again from the rest of its session response', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app(_, path) {
      const body = path === 'apps/tl/notes'
        ? '<button data-ev="press" data-k="next">Next</button>'
        : '<span>' + path + '</span>';
      return JSON.stringify({ok:true, handle:++next, body});
    }
    export function web_act(_, raw) {
      if (JSON.parse(raw).key !== 'next') return '{"ok":true}';
      return JSON.stringify({ok:true, pressed:[
        {app:'so.tilo.session',action:'open-app',argument:{app:'so.tilo.tasks'}},
        {app:'so.tilo.session',action:'switch-workspace',argument:{workspace:'books'}},
        {app:'so.tilo.session',action:'open-split',argument:{app:'so.tilo.notes'}},
      ]});
    }
    export function web_close_app() {}
  `);
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.choices = [];
    window.shell = mountWebShell({peer:{workspace:'press',workspaceName:'Print Studio'},
      route:{target:{app:'so.tilo.notes'}}, switchWorkspace: ws => choices.push(ws)});
  })()`);
  await tab.waitFor('document.documentElement.dataset.arrival === "done" && !!document.querySelector("[data-k=next]")');
  await tab.evaluate('document.querySelector("[data-k=next]").click()');
  await tab.waitFor('document.querySelector(".w-split-primary").innerText.includes("apps/tl/tasks")');
  assert.deepEqual(await tab.evaluate('[choices, shell.client.workspace, !!document.querySelector(".w-split-pane button[data-k=next]")]'),
    [[], 'press', false]);
  await tab.evaluate('shell.dispose()');
});

test('empty app startup can retry without a held Enter reopening the workspace', async t => {
  const tab = await fixture(t, `
    export default function init() {}
    let next = 0;
    export function web_open_app(_, path) {
      const body = path === 'apps/tl/shell' ? '<nav></nav>' : window.loaded ? '<p>Recovered</p>' : '';
      return JSON.stringify({ok:true, handle:++next, body});
    }
    export function web_close_app() {}
    export function web_act() {return '{"ok":true}';}
  `);
  await tab.evaluate(`(async () => {
    const {mountWebShell} = await import('/shell/host.mjs');
    window.tries = 0;
    const peer = {workspace:'press',workspaceName:'Print Studio'};
    window.shell = mountWebShell({peer, route:{target:{app:'so.tilo.notes'}},
      switchWorkspace: async () => { tries++; window.loaded = true; return peer; }});
  })()`);
  await tab.waitFor('document.activeElement.matches("dialog[open] [role=status]")', {timeout:5000});
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Tab',windowsVirtualKeyCode:9});
  assert.equal(await tab.evaluate('document.activeElement.matches("dialog[open] button")'), true);
  assert.deepEqual(await tab.evaluate('[document.documentElement.dataset.arrival, !!document.documentElement.dataset.workspace]'),
    ['stopped',false]);
  const enter = {key:'Enter',code:'Enter',windowsVirtualKeyCode:13};
  await tab.send('Input.dispatchKeyEvent', {...enter,type:'keyDown',text:'\r',autoRepeat:true});
  await tab.send('Input.dispatchKeyEvent', {...enter,type:'keyUp'});
  assert.equal(await tab.evaluate('tries'),0);
  await tab.send('Input.dispatchKeyEvent', {...enter,type:'keyDown',text:'\r'});
  await tab.send('Input.dispatchKeyEvent', {...enter,type:'keyUp'});
  assert.equal(await tab.evaluate('tries'),1);
  await tab.waitFor('document.documentElement.dataset.arrival === "done" && document.body.innerText.includes("Recovered")', {timeout:5000});
  assert.deepEqual(await tab.evaluate('[tries, location.hash, document.documentElement.dataset.workspace]'),[1,'','Print Studio']);
  await tab.evaluate('shell.dispose()');
});

test('fragment choice preserves the original until an explicit history decision', async t => {
  let requests = 0;
  const site = createServer((_, response) => {
    requests++;
    response.writeHead(200, {'Content-Type':'text/html', 'Cache-Control':'no-store'});
    response.end('<input><p id="end">Garden</p>');
  });
  await new Promise(resolve => site.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => { site.close(resolve); site.closeAllConnections(); }));
  const base = 'http://127.0.0.1:' + site.address().port + '/garden';
  const {tab, key, type} = await browserTabs(t);
  const wait = condition => tab.waitFor(condition, {timeout:5000});
  const activate = async selector => {
    await tab.evaluate(`document.querySelector('${selector}').focus()`);
    await key('Enter');
  };
  const back = '.w-window-step button';
  await tab.evaluate(`document.addEventListener("load", event => {
    if (event.target === frame()) document.body.dataset.loaded = "yes";
  }, true)`);
  await tab.evaluate("views.setLocale('de-DE')");
  await wait("newTab().title === 'Neuer Tab'");
  await tab.evaluate('delete document.body.dataset.loaded');
  await type(base);
  await key('Enter');
  await wait('document.body.dataset.loaded');
  await t.waitFor(() => assert.equal(requests, 1));
  await tab.evaluate('window.original = frame(); void 0');
  await type(base + '#end');
  await key('Enter');
  await wait('frame() === original && frame().src.endsWith("#end")');
  for (const [width,height] of [[1100,720],[320,240]]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width,height,deviceScaleFactor:1,mobile:false});
    await activate(back);
    await wait('document.activeElement.textContent === "Abbrechen"');
    assert.ok(await tab.evaluate(`[...document.querySelectorAll('dialog button')].length === 3 &&
      [...document.querySelectorAll('dialog button')].every(button => {
        const r = button.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight &&
          document.elementFromPoint(r.x+r.width/2,r.y+r.height/2) === button;
      })`));
    const ax = await tab.send('Accessibility.getFullAXTree');
    assert.ok(ax.result.nodes.some(n => n.role.value === 'dialog' && n.name.value && n.description.value.includes('Eingaben')));
    await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp',key:'Escape',code:'Escape'});
    await wait('!document.querySelector("dialog") && document.activeElement === document.querySelector(".w-window-step button")');
    assert.ok(await tab.evaluate('frame() === original && sent.length === 2'));
  }
  await activate(back);
  await tab.evaluate('recheck()');
  await wait('!document.querySelector("dialog") && newTab().disabled');
  await tab.evaluate('answer(true)');
  await wait('!newTab().disabled');
  await activate(back);
  await tab.send('Input.dispatchKeyEvent', {type:'rawKeyDown',key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
  await tab.send('Input.dispatchKeyEvent', {type:'keyUp',key:'Tab',code:'Tab'});
  await key('Enter');
  await wait('!frame() && !document.querySelector(".w-window-resume").disabled');
  assert.equal(requests, 1);
  await activate('.w-window-resume');
  await t.waitFor(() => assert.equal(requests, 2));
  assert.equal(await tab.evaluate('frame().src'), base);
  await activate('[role=tab]');
  await wait('frame() === original');
  await activate(back);
  await tab.evaluate('delete document.body.dataset.loaded');
  await activate('dialog button:last-child');
  await wait('document.body.dataset.loaded');
  await t.waitFor(() => assert.equal(requests, 3));
  assert.equal(await tab.evaluate('!original.isConnected && frame().src'), base);

  // Edited removal is an ordinary submission. Only the forward step asks.
  await type(base + '#end');
  await key('Enter');
  await tab.evaluate('delete document.body.dataset.loaded');
  await type(base);
  await key('Enter');
  await wait('document.body.dataset.loaded');
  await t.waitFor(() => assert.equal(requests, 4));
  await activate(back);
  await wait('frame().src.endsWith("#end")');
  await activate('.w-window-step button:last-child');
  await wait('document.querySelector("dialog[open]")');
  const point = await tab.evaluate(`(() => {
    const r = document.querySelector('dialog button').getBoundingClientRect();
    return {x:r.x+r.width/2,y:r.y+r.height/2};
  })()`);
  for (const type of ['mousePressed','mouseReleased']) {
    await tab.send('Input.dispatchMouseEvent', {type,...point,button:'left',clickCount:1});
  }
  await wait('!document.querySelector("dialog") && frame().src.endsWith("#end")');
  assert.equal(requests, 4);
});

test('mounted Library command readiness follows the opening across a delayed lookup', async t => {
  const tab = await browserPress(t, true);
  const until = expression => t.waitFor(async () => assert.equal(await tab.evaluate(expression), true), {timeout:5000});
  await tab.evaluate(`{
    window.pageId = 'tl:so.tilo.browser:root-hh26i3w2';
    window.findAction = 'open_library';
    window.libraryArgs = {section:'history'};
    window.choose = () => pane.surface.querySelector('button[data-k=library]').click();
    client.peer.actions.catalogue = ({provider,target}) => new Promise(resolve => {
      window.answer = ready => resolve({exhausted:true,rows:ready ?
        [{provider,action:{address:target,contract:{availability:{state:'available'}}}}] : []});
      lookups++;
    });
    client.peer.actions.once = async (target,args) => {
      sent.push([target,args]);
      return {state:'succeeded'};
    };
    choose();
  }`);
  await until('lookups === 1');
  await tab.evaluate('answer(false)');
  await until('notices.length === 1');
  assert.equal(await tab.evaluate('sent.length'), 0);
  await tab.evaluate('choose()');
  await until('lookups === 2');
  await tab.evaluate('answer(true)');
  await until('sent.length === 1');
  assert.deepEqual(await tab.evaluate('sent[0]'), [
    {provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:root-hh26i3w2',action:'open_library'}},
    {section:'history'}]);
  await tab.evaluate("libraryArgs = {section:'bookmarks'}; choose()");
  await until('lookups === 3');
  await tab.evaluate('window.replaced = true; answer(true)');
  assert.equal(await tab.evaluate('sent.length'), 1);
  await tab.evaluate('window.replaced = false; choose()');
  await until('lookups === 4');
  await tab.evaluate("client.peer.userPublicKey = 'different'; answer(true)");
  assert.equal(await tab.evaluate('sent.length'), 1);
  await tab.evaluate("client.peer.userPublicKey = 'reader'; choose()");
  await until('lookups === 5');
  await tab.evaluate('client.peer.actions = {...client.peer.actions}; answer(true)');
  assert.equal(await tab.evaluate('sent.length'), 1);
  await tab.evaluate("pageId = 'tl:so.tilo.browser:pages/oak'; choose()");
  await until('notices.length === 2');
  assert.equal(await tab.evaluate('lookups'), 5);
  await tab.evaluate("pageId = 'tl:so.tilo.browser:root-hh26i3w2'");
  for (const [action,args,count] of [['set_library_filter',{query:'saffron'},6],['clear_library_filter',{},7]]) {
    await tab.evaluate(`findAction = ${JSON.stringify(action)}; libraryArgs = ${JSON.stringify(args)}; choose()`);
    await until(`lookups === ${count}`);
    await tab.evaluate('answer(true)');
    await until(`sent.length === ${count - 4}`);
    assert.deepEqual(await tab.evaluate('sent.at(-1)'), [
      {provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:root-hh26i3w2',action}},args]);
  }
  await tab.evaluate(`{
    findAction = 'open_library'; libraryArgs = {section:'bookmarks'};
    client.peer.actions.once = async (target,args) => {
      sent.push([target,args]);
      return {state:'accepted',invocation:'first'};
    };
    client.peer.actions.observe = () => new Promise(resolve => window.finish = resolve);
    choose();
  }`);
  await until('lookups === 8');
  await tab.evaluate('answer(true)');
  await until('typeof finish === "function"');
  await tab.evaluate('choose()');
  await until('notices.length === 3');
  await tab.evaluate("finish({state:'failed',error:{code:'unanswered'}})");
  await until('notices.length === 4');
  await tab.evaluate('choose()');
  await until('notices.length === 5');
  assert.deepEqual(await tab.evaluate('[lookups,sent.length,sent[3][1]]'), [8,4,{section:'bookmarks'}]);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

async function libraryBoundary(t, section = false) {
  const tab = await browserPress(t, true);
  await tab.evaluate(`{
    window.root = 'tl:so.tilo.browser:root-hh26i3w2';
    window.filter = query => ({resource:root,action:'set_library_filter',argument:{query}});
    window.clickBatch = (...calls) => {
      window.batch = calls;
      pane.surface.querySelector('button[data-k=library]').click();
    };
    window.targets = [];
    window.settle = () => finish({state:'succeeded',invocation:'first'});
    client.peer.actions.catalogue = async ({provider,target}) => {
      lookups++;
      return {rows:[{provider,action:{address:target,contract:{availability:{state:'available'}}}}],exhausted:true};
    };
    client.peer.actions.once = async (target,args) => {
      targets.push(target);
      sent.push(args.query ?? args.section ?? args.text);
      return sent.length === 1 ? {state:'accepted',invocation:'first'} : {state:'succeeded'};
    };
    client.peer.actions.observe = () => new Promise((resolve,reject) => {
      window.finish = resolve;
      window.disconnect = () => reject(new Error('lost reply'));
    });
    window.openSection = section => ({resource:root,action:'open_library',argument:{section}});
    clickBatch(${section ? "openSection('bookmarks')" : "filter('s')"});
  }`);
  await t.waitFor(async () => assert.equal(await tab.evaluate('typeof finish'), 'function'), {timeout:5000});
  return tab;
}

test('Library boundary retains the last filter behind a delayed receipt', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("clickBatch(filter('sa')); clickBatch(filter('sage')); settle()");
  assert.deepEqual(await tab.evaluate('sent'), ['s','sage']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary keeps a hidden pending write across reappearance', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("pane.setVisible(false); pane.setVisible(true); clickBatch(filter('s'))");
  assert.deepEqual(await tab.evaluate('sent'), ['s']);
  await tab.evaluate('settle(); pane.dispose(); client.dispose()');
});

test('Library boundary does not let a batch pass an earlier write', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("clickBatch(filter('sa'),filter('salt'))");
  assert.deepEqual(await tab.evaluate('sent'), ['s']);
  await tab.evaluate('settle()');
  assert.deepEqual(await tab.evaluate('sent'), ['s','salt']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary discards queued edits on replacement and late completion', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("clickBatch(filter('some')); client.peer.actions = {...client.peer.actions}; settle()");
  assert.deepEqual(await tab.evaluate('[sent,notices.length]'), [['s'],0]);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary reports terminal failure and permits a fresh choice', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("finish({state:'failed',error:{code:'permission-denied'}})");
  await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'),1), {timeout:5000});
  assert.deepEqual(await tab.evaluate('sent'), ['s']);
  await tab.evaluate("clickBatch(filter('sage'))");
  assert.deepEqual(await tab.evaluate('sent'), ['s','sage']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary keeps separate commands in mixed batch order', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate(`{
    settle();
    client.peer.actions.once = async (target,args) => {
      sent.push(args.query ?? args.section);
      return {state:'succeeded'};
    };
  }`);
  await tab.evaluate(`clickBatch(filter('sun'),
    {action:'open_library',resource:root,argument:{section:'history'}},filter('sea'))`);
  assert.deepEqual(await tab.evaluate('sent'), ['s','sun','history','sea']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary checks the provider after exact resolution before issuing', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate('settle()');
  await tab.evaluate(`{
    const resolve = client.resolveTarget;
    client.resolveTarget = async (...args) => {
      const target = await resolve(...args);
      client.peer.actions = {...client.peer.actions};
      return target;
    };
    clickBatch(filter('stone'));
  }`);
  assert.deepEqual(await tab.evaluate('[lookups,sent]'), [2,['s']]);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary applies only the final query after Bookmarks succeeds', async t => {
  const tab = await libraryBoundary(t, true);
  await tab.evaluate("clickBatch(filter('s')); clickBatch(filter('sa')); clickBatch(filter('sage'))");
  assert.deepEqual(await tab.evaluate('[sent,lookups]'), [['bookmarks'],1]);
  await tab.evaluate('settle()');
  assert.deepEqual(await tab.evaluate('[sent,lookups,notices.length]'), [['bookmarks','sage'],2,0]);
  assert.deepEqual(await tab.evaluate('targets'), ['open_library','set_library_filter'].map(action => ({
    provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:root-hh26i3w2',action},
  })));
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary switches section after a pending filter', async t => {
  const tab = await libraryBoundary(t);
  await tab.evaluate("clickBatch(openSection('history')); settle()");
  assert.deepEqual(await tab.evaluate('[sent,lookups,notices.length]'), [['s','history'],2,0]);
  assert.deepEqual(await tab.evaluate('targets'), ['set_library_filter','open_library'].map(action => ({
    provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:root-hh26i3w2',action},
  })));
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary lets independent Find run during pending Bookmarks', async t => {
  const tab = await libraryBoundary(t, true);
  await tab.evaluate(`{
    const find = text => ({resource:'tl:so.tilo.browser:pages/oak',action:'find_in_page',argument:{text}});
    clickBatch(filter('sage')); clickBatch(find('one'),find('two'));
  }`);
  assert.deepEqual(await tab.evaluate('sent'), ['bookmarks','one','two']);
  await tab.evaluate('settle()');
  assert.deepEqual(await tab.evaluate('sent'), ['bookmarks','one','two','sage']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

for (const [name,outcome] of [
  ['refusal',{state:'failed',error:{code:'permission-denied'}}],
  ['cancellation',{state:'cancelled'}],
  ['disconnect',null],
  ['lost reply',{state:'failed',error:{code:'unanswered'}}],
]) test('Library boundary holds the dependent query after section ' + name, async t => {
  const tab = await libraryBoundary(t,true);
  await tab.evaluate("clickBatch(filter('rose'))");
  await tab.evaluate(outcome ? `finish(${JSON.stringify(outcome)})` : 'disconnect()');
  await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'),1), {timeout:5000});
  assert.deepEqual(await tab.evaluate('[sent,lookups]'), [['bookmarks'],1]);
  await tab.evaluate("clickBatch(openSection('history'))");
  const message = name === 'refusal' ? /Berechtigung/ : name === 'cancellation' ? /abgebrochen/ : /nicht bestätigt/;
  assert.match(await tab.evaluate('notices[0].title'), message);
  if (!outcome || name === 'lost reply') {
    await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'),2), {timeout:5000});
    assert.deepEqual(await tab.evaluate('[sent,lookups]'), [['bookmarks'],1]);
  } else {
    assert.deepEqual(await tab.evaluate('[sent,lookups]'), [['bookmarks','history'],2]);
  }
  await tab.evaluate('pane.dispose(); client.dispose()');
});

test('Library boundary never sends a dependent query after hiding the opening', async t => {
  const tab = await libraryBoundary(t,true);
  await tab.evaluate("clickBatch(filter('rose')); pane.setVisible(false); pane.setVisible(true); settle()");
  assert.deepEqual(await tab.evaluate('[sent,lookups,notices.length]'), [['bookmarks'],1,0]);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

for (const section of ['history','downloads','extensions']) {
  test('Library boundary returns to Bookmarks after queued ' + section, async t => {
    const tab = await libraryBoundary(t,true);
    await tab.evaluate(`clickBatch(openSection('${section}')); clickBatch(filter('ro'));
      clickBatch(filter('rose')); clickBatch(openSection('bookmarks'))`);
    assert.deepEqual(await tab.evaluate('sent'), ['bookmarks']);
    await tab.evaluate('settle()');
    assert.deepEqual(await tab.evaluate('[sent,lookups,notices.length]'),
      [['bookmarks',section,'rose','bookmarks'],4,0]);
    assert.deepEqual(await tab.evaluate('targets'), ['open_library','open_library','set_library_filter','open_library']
      .map(action => ({provider:'so.tilo.browser',address:{resource:'tl:so.tilo.browser:root-hh26i3w2',action}})));
    await tab.evaluate('pane.dispose(); client.dispose()');
  });
}

test('Library boundary honours a final Bookmarks choice without a filter', async t => {
  const tab = await libraryBoundary(t,true);
  await tab.evaluate("clickBatch(openSection('history')); clickBatch(openSection('bookmarks')); settle()");
  assert.deepEqual(await tab.evaluate('[sent,lookups,notices.length]'), [['bookmarks','history','bookmarks'],3,0]);
  await tab.evaluate('pane.dispose(); client.dispose()');
});

for (const state of ['hidden','retired','refused','unknown']) {
  test('Library boundary cancels the queued return when ' + state, async t => {
    const tab = await libraryBoundary(t,true);
    await tab.evaluate("clickBatch(openSection('history')); clickBatch(filter('rose')); clickBatch(openSection('bookmarks'))");
    if (state === 'hidden') await tab.evaluate('pane.setVisible(false); pane.setVisible(true); settle()');
    if (state === 'retired') await tab.evaluate('client.peer.actions.retired = AbortSignal.abort(); settle()');
    if (state === 'refused') await tab.evaluate("finish({state:'failed',error:{code:'permission-denied'}})");
    if (state === 'unknown') await tab.evaluate('disconnect()');
    if (state === 'refused' || state === 'unknown') {
      await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'),1), {timeout:5000});
      assert.match(await tab.evaluate('notices[0].title'), state === 'refused' ? /Berechtigung/ : /nicht bestätigt/);
    }
    assert.deepEqual(await tab.evaluate('[sent,lookups]'), [['bookmarks'],1]);
    await tab.evaluate('pane.dispose(); client.dispose()');
  });
}

test('Library boundary drops dependent switches on catalogue expiry and allows a fresh choice', async t => {
  const tab = await libraryBoundary(t,true);
  await tab.evaluate('settle()');
  await tab.evaluate(`{
    const lookup = client.peer.actions.catalogue;
    client.peer.actions.catalogue = () => new Promise((resolve,reject) => {
      window.expire = () => {
        client.peer.actions.catalogue = lookup;
        reject(Object.assign(new Error('unanswered'),{code:'unanswered'}));
      };
    });
    clickBatch(openSection('bookmarks'));
  }`);
  await t.waitFor(async () => assert.equal(await tab.evaluate('typeof expire'), 'function'), {timeout:5000});
  await tab.evaluate("clickBatch(openSection('history')); clickBatch(openSection('bookmarks')); expire()");
  await t.waitFor(async () => assert.equal(await tab.evaluate('notices.length'),1), {timeout:5000});
  assert.deepEqual(await tab.evaluate('sent'), ['bookmarks']);
  await tab.evaluate("clickBatch(openSection('history'))");
  assert.deepEqual(await tab.evaluate('sent'), ['bookmarks','history']);
  await tab.evaluate('pane.dispose(); client.dispose()');
});
