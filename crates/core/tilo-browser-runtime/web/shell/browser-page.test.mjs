import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {launch, serve} from '../../../../../tools/web/chrome.mjs';

async function fixture(t, page) {
  const root = mkdtempSync(join(tmpdir(), 'tilo-page-'));
  writeFileSync(join(root, 'index.html'), '<!doctype html><main data-tl-dir="apps/tl/browser"></main>');
  const server = await serve(root, {also: [fileURLToPath(new URL('../', import.meta.url))]});
  // Watch the other origin itself. A frame's load event also fires for a denial.
  const requests = [];
  const site = createServer((request, response) => {
    requests.push(request.url);
    if (request.url === '/two.html') response.setHeader('Content-Security-Policy', "frame-ancestors 'none'");
    response.writeHead(200, {'Content-Type': 'text/html', 'Cache-Control': 'no-store'});
    response.end(page ? page(request.url) : '<h1>Peas and beans</h1>');
  });
  await new Promise(resolve => site.listen(0, '127.0.0.1', resolve));
  let browser;
  t.after(async () => {
    await browser?.close();
    await new Promise(resolve => site.close(resolve));
    await server.close();
    rmSync(root, {recursive:true, force:true});
  });
  browser = await launch();
  const tab = await browser.tab();
  await tab.navigate(server.url + '/index.html');
  await tab.waitFor('!!document.querySelector("main")');
  return {tab, requests, site: 'http://127.0.0.1:' + site.address().port};
}

test('only an explicit Browser submission can start or retry a frame and offer its address', async t => {
  const {tab, requests, site} = await fixture(t);
  const result = await tab.evaluate(`(async () => {
    const {prepareBrowserPage} = await import('/shell/browser-page.mjs');
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const root = document.querySelector('main');
    const site = ${JSON.stringify(site)};
    const a = site + '/one.html', b = site + '/two.html';
    // Older property lists show the value without a copy button. Check inert
    // markup so neither the native link nor the frame can contact a site.
    const start = 'https://garden.example/seed';
    function plain(submitted, shown = start, href = start, rel = 'noopener noreferrer') {
      const tpl = document.createElement('template');
      tpl.innerHTML = '<details class="w-disclosure"><a target="_blank">Open</a>' +
        '<dl><div class="w-prop-row"><dt>Address</dt><dd></dd></div></dl></details> ' +
        '<div class="w-webview"><iframe class="w-webview-frame" sandbox></iframe></div>';
      tpl.content.querySelector('dd').textContent = shown;
      const link = tpl.content.querySelector('a');
      link.href = href;
      link.rel = rel;
      tpl.content.querySelector('iframe').src = start;
      prepareBrowserPage(root, tpl.content, submitted);
      return tpl.content;
    }
    const manual = plain(start);
    if (!manual.querySelector('details a[href]') || manual.querySelector('[data-copy-text]') ||
        manual.querySelector('dd').textContent !== start) return 'manual address';
    if (plain(null).querySelector('details,iframe') || plain(start, b).querySelector('details') ||
        plain(start, start, b).querySelector('details') ||
        plain(start, start, start, 'noopener').querySelector('details')) return 'stale or unsafe plain address';
    function render(url, submitted = null, record = 'first') {
      const tpl = document.createElement('template');
      if (url) {
        tpl.innerHTML = '<details class="w-disclosure"><summary>Page blank?</summary><button data-copy-text></button></details>' +
          '<div class="w-webview" data-k="page"><iframe class="w-webview-frame" sandbox></iframe></div>';
        tpl.content.querySelector('.w-webview').dataset.record = record;
        tpl.content.querySelector('button').dataset.copyText = url;
        tpl.content.querySelector('iframe').src = url;
      }
      prepareBrowserPage(root, tpl.content, submitted);
      morphChildren(root, tpl.content);
      if (root.querySelector('[data-copy-text]')?.dataset.copyText !== root.querySelector('iframe[src]')?.src) {
        throw Error('Recovery outlived its submission');
      }
      return root.querySelector('iframe[src]');
    }
    async function submit(url) {
      const frame = render(url, url);
      if (!frame) throw Error('Address was not opened');
      await new Promise(resolve => frame.addEventListener('load', resolve, {once:true}));
      return frame;
    }
    if (render(a) || render('https://[', 'https://[')) return 'unsubmitted or malformed address';
    render('https://[');
    if (!root.querySelector('[role=alert]')?.textContent.trim()) return 'missing address feedback';
    const first = await submit(a);
    if (render(a) !== first) return 'unrelated render';
    await submit(a);
    if (render(b) || render(a)) return 'A to B to A';
    await submit(b);
    if (render(a) || render(b)) return 'B to A to B';
    await submit(a);
    if (render(null) || render(a)) return 'clear and restore';
    await submit(a);
    if (render(a, null, 'second') || render(a)) return 'record switch';
    if (render(b, a)) return 'different address';
    await submit(b);
    return 'passed';
  })()`, {timeout: 10000});
  assert.equal(result, 'passed');
  assert.deepEqual(requests, ['/one.html', '/one.html', '/two.html', '/one.html', '/one.html', '/two.html']);
});

test('returning from Browser Library preserves the linked document and its unsubmitted form', async t => {
  const {tab, requests, site} = await fixture(t, path =>
    '<!doctype html><style>body{margin:0}a,input,button{display:block;width:100%;height:40px;box-sizing:border-box}</style>' +
    (path === '/garden' ? '<a href="/seed">Choose a seed</a>' :
      '<form><input aria-label="Seed"><button type="button" onclick="report()">Check</button></form>') +
    '<script>function report(){parent.postMessage([location.pathname,document.querySelector("input")?.value],"*")}report()</script>');
  await tab.evaluate(`(async () => {
    const {prepareBrowserPage} = await import('/shell/browser-page.mjs');
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const {WINDOW_TABS_CSS} = await import('/shell/window-tabs.mjs');
    document.head.appendChild(document.createElement('style')).textContent = WINDOW_TABS_CSS;
    const root = document.querySelector('main');
    root.className = 'w-window-panel';
    const url = ${JSON.stringify(site + '/garden')};
    window.frame = () => root.querySelector('iframe');
    window.reports = [];
    addEventListener('message', e => {
      if (e.source === frame()?.contentWindow) reports.push(e.data);
    });
    window.render = (section, owned = true, submitted = null) => {
      const tpl = document.createElement('template');
      tpl.innerHTML = '<div class="w-root"><div class="w-nav-shell" data-k="window" data-record="garden">' +
        '<div class="w-nav-columns"><div class="w-nav-main"><div class="w-nav-head">' +
        '<input class="w-input" data-submit="1" data-k="address" data-record="garden" value="' + url + '"></div>' +
        '<div class="w-nav-content" data-kind="canvas" style="height:200px">' +
        (section ? '<div class="w-nav-shell" data-record="garden/' + section + '"><button data-a="back">Back</button></div>' :
          '<div class="w-col" data-k="body"><div class="w-webview" data-record="garden" data-k="page">' +
          '<iframe class="w-webview-frame" sandbox="allow-scripts" src="' + url + '"></iframe></div></div>') +
        '</div></div></div></div></div>';
      prepareBrowserPage(root, tpl.content, submitted, source => owned && source === url);
      morphChildren(root, tpl.content);
    };
    render(null, true, url);
    window.original = frame();
  })()`);
  const click = async y => {
    await tab.send('Page.captureScreenshot', {format:'png'});
    const point = await tab.evaluate(`(() => {
      const r = original.getBoundingClientRect();
      return {x:r.x + 24, y:r.y + ${y}};
    })()`);
    for (const type of ['mousePressed','mouseReleased']) {
      await tab.send('Input.dispatchMouseEvent', {type, ...point, button:'left', clickCount:1,
        buttons:type === 'mousePressed' ? 1 : 0});
    }
  };
  await t.waitFor(async () => assert.equal(await tab.evaluate('reports.at(-1)?.[0]'), '/garden'));
  await click(15);
  await t.waitFor(async () => assert.equal(await tab.evaluate('reports.at(-1)?.[0]'), '/seed'));
  await click(20);
  await tab.send('Input.insertText', {text:'Snap pea'});
  const check = async () => {
    const before = await tab.evaluate('reports.length');
    await click(60);
    await t.waitFor(async () => assert.deepEqual(await tab.evaluate('reports.slice(' + before + ')'), [['/seed','Snap pea']]));
    assert.deepEqual(requests, ['/garden','/seed']);
  };
  await check();
  for (const section of ['history','bookmarks']) {
    await tab.evaluate(`render('${section}'); render('${section}')`);
    assert.ok(await tab.evaluate(`original === frame() && !!original.closest('[inert]') &&
      getComputedStyle(original).visibility === 'hidden' && !!document.querySelector('[data-a=back]')`));
    await tab.evaluate('render()');
    assert.ok(await tab.evaluate(`original === frame() && !original.closest('[inert]') &&
      getComputedStyle(original).visibility === 'visible'`));
    await check();
  }
  await tab.evaluate('render("history"); render(null, false); render()');
  assert.ok(await tab.evaluate('!original.isConnected && !frame()'));
  assert.deepEqual(requests, ['/garden','/seed']);
});

async function press(tab, key) {
  const windowsVirtualKeyCode = key === 'Tab' ? 9 : 13;
  for (const type of ['keyDown', 'keyUp']) {
    await tab.send('Input.dispatchKeyEvent', {type, key, code:key, windowsVirtualKeyCode,
      text:type === 'keyDown' && key === 'Enter' ? '\r' : ''});
  }
}

test('the folded Browser link names the starting address and has its own keyboard action', async t => {
  const {tab} = await fixture(t);
  const start = 'https://garden.example/seed?plot=2#beans';
  await tab.evaluate(`(async () => {
    const {prepareBrowserPage} = await import('/shell/browser-page.mjs');
    const root = document.querySelector('main');
    const tpl = document.createElement('template');
    tpl.innerHTML = '<details class="w-disclosure"><summary>Seite leer?' +
      '<span data-stop-prop="true"><a target="_blank" rel="noopener noreferrer">Im Browser öffnen</a></span>' +
      '</summary><dl><div class="w-prop-row"><dt>Ausgangsadresse</dt><dd></dd></div></dl></details>' +
      '<div class="w-webview"><iframe class="w-webview-frame" sandbox></iframe></div>';
    const start = ${JSON.stringify(start)};
    tpl.content.querySelector('dd').textContent = start;
    tpl.content.querySelector('a').href = start;
    tpl.content.querySelector('iframe').src = start;
    prepareBrowserPage(root, tpl.content, start);
    // Keep the frame inert and observe activation without leaving the fixture.
    root.append(tpl.content.querySelector('details'));
    window.actions = [];
    root.querySelector('a').addEventListener('click', event => {
      event.preventDefault();
      actions.push([event.isTrusted, event.currentTarget.href]);
    });
    root.querySelector('summary').focus();
  })()`);
  await press(tab, 'Tab');
  assert.deepEqual(await tab.evaluate(`[document.activeElement.tagName, document.activeElement.ariaLabel,
    document.querySelector('details').open, actions]`), ['A', 'Im Browser öffnen (Ausgangsadresse)', false, []]);
  await press(tab, 'Enter');
  assert.deepEqual(await tab.evaluate(`[document.querySelector('details').open, actions]`), [false, [[true, start]]]);
  await press(tab, 'Tab');
  assert.ok(await tab.evaluate(`!document.querySelector('details').contains(document.activeElement)`));
});

test('Browser keeps the page visible and the starting address reachable in a short pane', async t => {
  const {tab, requests, site} = await fixture(t);
  const css = readFileSync(new URL('../../../../ui/ui-base/src/web_components.css', import.meta.url), 'utf8');
  await tab.evaluate(`(async () => {
    const {prepareBrowserPage} = await import('/shell/browser-page.mjs');
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const root = document.querySelector('main');
    root.style.cssText = 'display:flex;flex-direction:column;overflow:hidden;width:350px;height:108px';
    const url = ${JSON.stringify(site)} + '/one.html';
    const tpl = document.createElement('template');
    tpl.innerHTML = '<details class="w-disclosure dense"><summary class="w-disclosure-header">Page blank?</summary>' +
      '<div class="w-disclosure-body"><div class="w-scroll"><p>Some sites won’t open inside another page. ' +
      'Copy the starting address to open it elsewhere. Use your browser’s Back and Forward buttons to revisit links.</p>' +
      '<button data-copy-text>Copy starting address</button></div></div></details>' +
      '<div class="w-webview" data-k="page"><iframe class="w-webview-frame" sandbox></iframe></div>';
    tpl.content.querySelector('button').dataset.copyText = url;
    tpl.content.querySelector('iframe').src = url;
    prepareBrowserPage(root, tpl.content, url);
    morphChildren(root, tpl.content);
    const page = root.querySelector('iframe');
    await new Promise(done => page.addEventListener('load', done, {once:true}));
    const help = root.querySelector('details');
    const copy = root.querySelector('button');
    const actions = [];
    copy.addEventListener('click', event => actions.push([event.isTrusted, copy.dataset.copyText]));
    const visible = el => {
      const box = el.getBoundingClientRect();
      return box.height > 0 && el.contains(document.elementFromPoint(box.x + box.width/2, box.y + box.height/2));
    };
    window.recovery = () => ({
      open:help.open, page:visible(page), focused:document.activeElement === copy, hit:visible(copy),
      opacity:getComputedStyle(help, '::details-content').opacity,
      active:document.activeElement.tagName, top:copy.getBoundingClientRect().top,
      scroll:[help.scrollTop, help.clientHeight, help.scrollHeight], actions,
    });
  })()`);
  const checkOpen = (state, motion) => {
    const detail = motion + ' ' + JSON.stringify(state);
    assert.ok(state.open, detail);
    assert.ok(state.page, 'Page hidden: ' + detail);
    assert.ok(state.focused, 'Copy missed focus: ' + detail);
    assert.ok(state.hit, 'Copy clipped: ' + detail);
  };
  const expected = [];
  for (const motion of ['no-preference', 'reduce']) {
    await tab.send('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion', value:motion}]});
    await tab.evaluate('document.querySelector("summary").focus()');
    // Tab can arrive before the first frame of the opening transition.
    await press(tab, 'Enter');
    await press(tab, 'Tab');
    checkOpen(await tab.evaluate('recovery()'), motion);
    // Chromium can omit ::details-content transitions from getAnimations().
    // Observe the fade itself, without moving focus or scrolling again.
    const painted = await tab.evaluate(`(async () => {
      const deadline = performance.now() + 750;
      while (recovery().opacity !== '1' && performance.now() < deadline) {
        await new Promise(requestAnimationFrame);
      }
      return recovery();
    })()`, {timeout:1000});
    assert.equal(painted.opacity, '1', motion);
    checkOpen(painted, motion);
    assert.deepEqual(painted.actions, expected);
    await press(tab, 'Enter');
    expected.push([true, site + '/one.html']);
    assert.deepEqual(await tab.evaluate('recovery().actions'), expected);

    // Close, then interrupt another opening. A closed disclosure must not
    // keep the copy control reachable or send a second action.
    await tab.evaluate('document.querySelector("summary").focus()');
    await press(tab, 'Enter');
    assert.equal(await tab.evaluate('recovery().open'), false);
    await press(tab, 'Enter');
    assert.equal(await tab.evaluate('recovery().open'), true);
    await press(tab, 'Enter');
    const closed = await tab.evaluate('recovery()');
    assert.equal(closed.open, false);
    assert.equal(closed.active, 'SUMMARY');
    assert.equal(closed.focused, false);
    assert.equal(closed.hit, false);
    assert.equal(closed.page, true);
    assert.deepEqual(closed.actions, expected);
  }
  assert.deepEqual(requests, ['/one.html']);
});
