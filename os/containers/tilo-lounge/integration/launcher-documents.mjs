// Exercise a full document inside the packaged, versioned web desktop.
// The ordinary launcher suite has a separate budget and fixture lifetime.
import assert from 'node:assert/strict';
import {cpSync, mkdtempSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {launch, serve} from '../../../../tools/web/chrome.mjs';
import {click, key, until} from './shell.mjs';

assert.ok(process.getuid() > 0 && process.env.CHROME && !process.env.TILO_CHROME_ARGS);
const root = mkdtempSync(join(tmpdir(), 'tilo-document-'));
let browser, server;
try {
  browser = await launch();
  const guard = await browser.tab();
  await guard.navigate('chrome://sandbox/');
  await guard.waitFor('location.protocol === "chrome:" && /seccomp/i.test(document.body?.innerText)');
  const status = await guard.evaluate('document.body.innerText');
  for (const test of [/Layer 1 Sandbox\s+Namespace/i, /PID namespaces\s+Yes/i, /Network namespaces\s+Yes/i,
    /Seccomp-BPF sandbox\s+Yes/i, /You are adequately sandboxed\./i]) assert.ok(test.test(status), String(test));
  await guard.close();
  console.log('GUARD Chromium namespace, PID, network and seccomp active');

  const version = join(root, 'v', 'previous');
  cpSync('crates/core/tilo-browser-runtime/web', version, {recursive:true});
  symlinkSync(resolve(process.argv[2]), join(version, 'tilolang-web'));
  writeFileSync(join(root, 'blank.html'), '<!doctype html><body></body>');
  server = await serve(root);
  await launcherDocuments(await browser.tab(), server.url);
} finally {
  await browser?.close();
  await server?.close();
  rmSync(root, {recursive:true, force:true});
}

// Real packaged Notes and desktop. The inert peer records requests and
// accepts only the fixture's document actions. It stores no note contents.
async function mount() {
  const {mountWebShell} = await import('/v/previous/shell/host.mjs');
  const person = 'a'.repeat(64), workspace = 'walks', notes = 'so.tilo.notes';
  const root = 'tl:so.tilo.notes:book', made = root + '/trail';
  window.calls = [];
  window.typed = Promise.withResolvers();
  window.connection = new AbortController();
  window.peer = {
    workspace, userPublicKey:person, resourceScope:{workspace,origin:location.origin,hostDevice:'host'},
    getSnapshot:() => ({phase:'ready',deviceId:'desktop',health:{transport:{authenticated:true,phase:'connected'}}}),
    actions: {
      retired:connection.signal,
      async read(app, record) {
        if (app === 'tilo.workspace' && record === 'workspace/members') {
          return {records:[{value:{people:[{actor:{member:{person}},role:'editor',removed:false}]}}]};
        }
        return null;
      },
      async catalogue({provider, target} = {}) {
        if (provider && provider !== notes) return {rows:[]};
        if (!target) return {rows:[{provider:notes,address:{resource:root,action:'new-note'}}]};
        const offered = target.resource === made && ['edit-text','edit-block','pin','new_child'].includes(target.action);
        return {rows:offered ? [{provider:notes,address:target}] : []};
      },
      async once({address:{action}}) {
        calls.push(action);
        if (action === 'edit-block') typed.resolve(true);
        const resource = action === 'new-note' ? made : action === 'new_child' ? root + '/map' : '';
        return {state:'succeeded',output:resource ? {resources:[resource]} : null};
      },
    },
  };
  window.shell = mountWebShell({peer});
  window.panel = () => document.querySelector('.w-split-primary');
  window.body = () => panel().querySelector('textarea.w-block-editor');
  window.titleField = () => panel().querySelector('.w-input.title');
  window.drawer = () => panel().querySelector('.w-nav-sidebar');
  window.selected = () => drawer().querySelector('.w-tree-node[aria-selected=true]');
  window.page = () => body().closest('.w-scroll');
  window.toggle = () => panel().querySelector('button[data-drawer-toggle],button[data-a=toggle_sidebar]');
  window.item = text => [...panel().querySelectorAll('[role=menuitem]')].find(el => el.offsetWidth && el.innerText.trim() === text);
  window.visible = (el, pane) => {
    const row = el.getBoundingClientRect(), view = pane.getBoundingClientRect();
    return row.height > 0 && row.top >= view.top && row.bottom <= view.bottom &&
      el.contains(document.elementFromPoint(row.left + 24, row.top + row.height / 2));
  };
  window.line = (start, end = start) => {
    const range = body().createValueRange(start, end);
    const {left, top, width, height, bottom} = range.getBoundingClientRect();
    range.disconnect();
    return {left, top, width, height, bottom};
  };
  window.edits = [];
  for (const event of ['focusin','input','compositionstart','compositionend','blur']) {
    document.addEventListener(event, e => {
      if (e.target === body()) edits.push(e.isTrusted ? e.type : 'untrusted');
    }, true);
  }
}

// Count actual ink inside the last line, excluding the blinking caret.
async function painted(tab, line) {
  const png = await tab.screenshot();
  assert.ok(png);
  return tab.evaluate(`(async () => {
    const image = new Image();
    image.src = 'data:image/png;base64,${png.toString('base64')}';
    await image.decode();
    const {left, top, width, height} = ${JSON.stringify(line)};
    const canvas = document.createElement('canvas');
    canvas.width = Math.floor(width) - 4;
    canvas.height = Math.floor(height);
    const ctx = canvas.getContext('2d');
    ctx.drawImage(image, -Math.floor(left), -Math.floor(top));
    const bytes = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    let dark = 0, light = 0;
    for (let i = 1; i < bytes.length; i += 4) {
      if (bytes[i] < 110) dark++;
      if (bytes[i] > 150) light++;
    }
    return Math.min(dark, light);
  })()`);
}

async function launcherDocuments(tab, url) {
  for (const theme of ['light','dark']) {
    const motion = theme === 'light' ? 'reduce' : 'no-preference';
    await tab.send('Emulation.setEmulatedMedia', {features:[
      {name:'prefers-color-scheme',value:theme}, {name:'prefers-reduced-motion',value:motion},
    ]});
    await exercise(tab, url, theme);
  }
  await tab.close();
}

async function exercise(tab, url, theme) {
  const resize = async (width, height) => {
    await tab.send('Emulation.setDeviceMetricsOverride', {width,height,deviceScaleFactor:1,mobile:false});
    await tab.waitFor(`innerWidth === ${width} && innerHeight === ${height}`);
    // Include the shell's debounced resize and two paints of the new layout.
    await tab.evaluate('new Promise(r => setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(() => r(true))), 110))');
  };
  async function press(target, inset) {
    const point = await tab.evaluate(`(() => {
      const el = ${target};
      if (!el) return null;
      const r = el.getBoundingClientRect();
      const xy = [r.left + (${inset ?? 'r.width / 2'}), r.top + r.height / 2];
      return el.contains(document.elementFromPoint(...xy)) ? xy : null;
    })()`);
    assert.ok(point, target);
    await click(tab, ...point);
  }
  const button = label => `[...panel().querySelectorAll('button')].find(b => b.ariaLabel === '${label}')`;
  const field = 'panel().querySelector(".w-nav-shell .w-btn.primary")';
  const type = text => tab.send('Input.insertText',{text});
  await resize(390,749);
  await tab.send('Network.setUserAgentOverride',{userAgent:await tab.evaluate('navigator.userAgent'),acceptLanguage:'de-DE'});
  const path = url + '/blank.html?app=notes&theme=' + theme;
  await tab.navigate(path);
  await tab.waitFor('location.href === ' + JSON.stringify(path) + ' && !!document.body');
  await tab.evaluate(`(${mount})()`);
  await until(tab, '!!' + field, 'Notes');
  assert.equal(await tab.evaluate('document.documentElement.dataset.theme'),theme);
  await press(field);
  await until(tab,'!!body() && calls.length === 1','the new document');
  await press('titleField()');
  await type('Wanderstrecke');
  await press(button('Next tools'));
  await press(button('Notizaktionen'));
  await press('item("Anpinnen")');
  await resize(355,676);
  await press('body()');
  const end = 'Letzter Halt am Wald.';
  const text = [
    'Der Weg führt vom Platz über die kleine Holzbrücke bis zum See. Am Bach legen wir die erste Trinkpause ein.',
    'Nach der Brücke geht es rechts am Ufer entlang. Die Bank am Waldrand ist ein guter Platz für unser Picknick.',
    'Bitte eine volle Flasche, die Wanderkarte und einen leichten Regenschutz mitnehmen.',
    end,
  ].join('\n');
  await type(text);
  await until(tab, 'typed.promise', 'typing into the opened note');
  const original = await tab.evaluate(`(() => {
    window.original = body();
    window.originalRecord = original.dataset.record;
    const caret = line(original.selectionEnd), view = page().getBoundingClientRect();
    return [original === document.activeElement, original.textLength, original.selectionStart, original.selectionEnd,
      caret.height > 0 && caret.bottom <= view.bottom, edits, calls];
  })()`);
  assert.deepEqual(original.slice(0,5), [true,322,322,322,true]);
  assert.ok(original[5][0] === 'focusin' && original[5].length > 1 && original[5].slice(1).every(type => type === 'input'));
  assert.deepEqual(original[6], ['new-note','edit-text','pin','edit-block']);

  await resize(640,320);
  const report = await tab.evaluate(`(() => {
    const field = body(), view = page().getBoundingClientRect(), caret = line(field.selectionEnd);
    const start = field.textLength - ${end.length};
    const previous = line(start - 2, start - 1), last = line(start, field.textLength);
    const dock = document.querySelector('.tilo-web-rail').getBoundingClientRect();
    return {same:field === original && original === document.activeElement && original.value === ${JSON.stringify(text)} &&
        original.dataset.record === originalRecord, selection:[field.selectionStart,field.selectionEnd],
      caret, previous, last, top:view.top, bottom:view.bottom, dock:dock.top, scroll:page().scrollTop,
      hit:document.elementFromPoint(last.left + 10, last.top + 10) === field};
  })()`);
  console.log('CARET', theme, JSON.stringify(report));
  assert.ok(report.same && report.hit && report.caret.height > 0);
  assert.deepEqual(report.selection,[322,322]);
  assert.ok(report.caret.top >= report.top && report.caret.bottom <= report.bottom && report.bottom <= report.dock);
  assert.ok(report.previous.height && report.previous.top >= report.top && report.previous.bottom <= report.bottom);
  const ink = await painted(tab, report.last);
  console.log('PAINT', theme, ink);
  assert.ok(ink > 65, 'text in the last line above the dock');
  assert.deepEqual(await tab.evaluate('[edits,calls]'), original.slice(-2));

  async function move(code, windowsVirtualKeyCode, modifiers = 0) {
    for (const type of ['rawKeyDown','keyUp']) {
      await tab.send('Input.dispatchKeyEvent',{type,key:code,code,windowsVirtualKeyCode,modifiers});
    }
  }
  if (theme === 'light') {
    // A backward selection keeps its moving end. Let reflow change the
    // document's wrapping in both directions.
    await move('ArrowLeft',37,8);
    await resize(355,676);
    await resize(640,320);
    assert.deepEqual(await tab.evaluate(`[original === document.activeElement, original.selectionStart,
      original.selectionEnd, original.selectionDirection, line(321).bottom <= page().getBoundingClientRect().bottom]`),
      [true,321,322,'backward',true]);
  } else {
    // Reading above the caret is intentional. A little less space must
    // not bring it back until a real keyboard movement does so.
    const point = await tab.evaluate(`(() => {
      window.up = new Promise(done => page().addEventListener('scroll', () => done(true), {once:true}));
      const r = original.getBoundingClientRect();
      return {x:r.left+80,y:r.top+32};
    })()`);
    await tab.send('Input.dispatchMouseEvent',{type:'mouseWheel',...point,deltaX:0,deltaY:-360});
    await until(tab, 'up', 'scrolling up');
    assert.ok(await tab.evaluate('page().scrollTop === 0 && line(322).top > page().getBoundingClientRect().bottom'));
    await resize(640,300);
    assert.deepEqual(await tab.evaluate('[page().scrollTop,document.activeElement === original,original.selectionEnd]'),[0,true,322]);
    await resize(640,320);
    await tab.evaluate("window.down = new Promise(done => page().addEventListener('scroll', () => done(true), {once:true})); true");
    await move('ArrowLeft',37);
    await until(tab, 'down', 'moving the caret again');
    assert.ok(await tab.evaluate('original.selectionEnd === 321 && page().scrollTop > 0'));
  }
  assert.deepEqual(await tab.evaluate('[edits,calls]'), original.slice(-2));
  await press('toggle()');
  await press('drawer().querySelector("button[data-a=menu_toggle]")');
  if (theme === 'light') {
    await press('item("Neue Unternotiz")',25);
  } else {
    const childItem = 'document.activeElement === item("Neue Unternotiz")';
    for (let i = 0; i < 4 && !await tab.evaluate(childItem); i++) await key(tab,'ArrowDown');
    assert.ok(await tab.evaluate(childItem), 'the named child command owns Return');
    await tab.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:'\r'});
    await tab.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
  }
  await until(tab,'selected()?.ariaLevel === "2" && calls.includes("new_child")','a child inside the drawer');
  await settled();
  const child = await tab.evaluate(`(() => {
    const row = selected(), tree = row.closest('.w-docked-content');
    const rect = row.getBoundingClientRect(), pane = tree.getBoundingClientRect();
    return {row:[rect.top,rect.bottom],pane:[pane.top,pane.bottom],visible:visible(row,tree),
      focused:row === document.activeElement, count:drawer().querySelectorAll('.w-tree-node').length,
      bound:body().dataset.record !== originalRecord && titleField().dataset.record === body().dataset.record &&
        'tl:so.tilo.notes:' + row.dataset.resource === body().dataset.record};
  })()`);
  console.log('TREE', theme, JSON.stringify(child));
  assert.ok(child.visible && child.focused && child.count === 2 && child.bound);
  await key(tab,'Escape');
  await until(tab, '!panel().querySelector(".w-nav-shell[data-drawer-open]") && document.activeElement === toggle()',
    'Escape returning to the sidebar control');
  async function settled() {
    await tab.evaluate(`(async () => {
      const next = () => new Promise(r => requestAnimationFrame(r));
      await next();
      await Promise.allSettled(panel().getAnimations({subtree:true})
        .filter(a => a.playState === 'running' && Number.isFinite(a.effect.getComputedTiming().endTime))
        .map(a => a.finished));
      await next();
    })()`);
  }
  const firstHit = await tab.evaluate('visible(titleField(),page())');
  await settled();
  const opened = await tab.evaluate(`[visible(titleField(),page()),page().scrollTop,
    titleField().getBoundingClientRect().top,page().getBoundingClientRect().top,calls]`);
  console.log('TITLE', theme, 'first hit', firstHit, 'settled', JSON.stringify(opened.slice(0,4)));
  assert.deepEqual(opened.slice(0,2),[true,0]);
  assert.deepEqual(opened[4],[...original.at(-1),'new_child']);
  await resize(390,749);
  await press('toggle()');
  await until(tab,'document.activeElement === selected()', 'reopening the tree on the current child');
  await resize(640,320);
  await settled();
  const childVisible = 'visible(selected(), selected().closest(".w-docked-content"))';
  assert.ok(await tab.evaluate('document.activeElement === selected() && ' + childVisible), 'child after rotating the open drawer');
  await key(tab,'Escape');
  await until(tab,'document.activeElement === toggle()', 'focus after closing the rotated drawer');
  await resize(1250,800);
  await settled();
  assert.ok(await tab.evaluate('visible(titleField(),page()) && ' + childVisible), 'the same child beside the document');
  if (theme === 'dark') {
    await resize(390,749);
    await press('toggle()');
    await until(tab,'document.activeElement === selected()', 'the child on return to compact');
    await tab.evaluate('connection.abort(); true');
    await key(tab,'Escape');
    await until(tab, '!panel().querySelector(".w-nav-shell[data-drawer-open]")', 'closing the retired drawer');
    await settled();
    assert.equal(await tab.evaluate('document.activeElement === toggle()'), false);
  }
  assert.deepEqual(await tab.evaluate('calls'), opened[4]);
}
