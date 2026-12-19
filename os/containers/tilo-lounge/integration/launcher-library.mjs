import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {click, key, until} from './shell.mjs';

// Real Browser package and shell, an opaque site with its own form, and a
// fictional workspace. The test only hears what the site voluntarily posts.
export async function launcherLibrary(tab, url) {
  const requests = [];
  const site = createServer((request, response) => {
    requests.push(request.url);
    response.writeHead(200, {'Content-Type':'text/html', 'Cache-Control':'no-store'});
    response.end('<!doctype html><body style="margin:0;height:3500px"><style>a,input,button{position:fixed;left:0;top:0;width:100%;height:50px}button{top:50px}</style>' +
      (request.url === '/garden' ? '<a href="/seeds">Seed list</a>' :
        '<input aria-label="Plant"><button onclick="report()">Check</button>') +
      '<script>function report(){parent.postMessage([location.pathname,document.querySelector("input")?.value,scrollY],"*")}report()</script>');
  });
  await new Promise(resolve => site.listen(0, '127.0.0.1', resolve));
  try {
    const origin = 'http://127.0.0.1:' + site.address().port;
    await exercise(tab, url, origin, true);
    assert.deepEqual(requests.splice(0), ['/bread','/bread','/bread','/bread']);
    await exercise(tab, url, origin, false, requests);
  } finally { site.closeAllConnections(); site.close(); }
}

async function exercise(tab, url, origin, strip, requests) {
  const [width, height, deviceScaleFactor] = strip ? [1000, 596, 2] : [1200, 800, 1];
  await tab.send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor, mobile:false});
  await tab.send('Network.setUserAgentOverride', {userAgent:await tab.evaluate('navigator.userAgent'),acceptLanguage:strip ? 'de-DE' : 'en-US'});
  const page = url + '/blank.html?app=browser&strip=' + strip;
  await tab.navigate(page);
  await tab.waitFor('location.href === ' + JSON.stringify(page) + ' && !!document.body');
  await tab.evaluate(`import('/v/previous/shell/host.mjs').then(({mountWebShell}) => {
    const person = 'a'.repeat(64), workspace = 'garden';
    window.reports = [];
    window.invocations = [];
    window.libraryLookups = 0;
    window.panel = () => document.querySelector('.w-window-panel:not([hidden])');
    window.frame = () => panel()?.querySelector('iframe[sandbox][src]');
    window.selected = () => document.querySelector('.w-window-tab [aria-selected=true]');
    window.address = () => panel()?.querySelector('input.w-input[data-submit]');
    window.button = label => [...panel().querySelectorAll('button,[role=menuitem]')].find(el =>
      el.getClientRects().length && (el.ariaLabel === label || el.innerText.trim() === label));
    window.back = () => panel()?.querySelector('[data-a=back]');
    window.newTab = () => document.querySelector('.w-window-bar > .w-window-icon:last-child');
    addEventListener('message', e => {
      if (e.source === frame()?.contentWindow) document.body.dataset.report = reports.push(e.data);
    });
    window.observers = new Set();
    window.session = new AbortController();
    window.peer = {
      workspace,userPublicKey:person,resourceScope:{workspace,origin:location.origin,hostDevice:'host'},
      getSnapshot:()=>({phase:'ready',deviceId:'desktop',health:{transport:{authenticated:true,phase:'connected'}}}),
      subscribe(f) {observers.add(f);return ()=>observers.delete(f);},
      actions:{
        retired:session.signal,
        async catalogue(query) {
          // Browser's root type in app.ids. A package action is not a root operation.
          const provider = 'so.tilo.browser';
          const address = {resource:'tl:so.tilo.browser:root-hh26i3w2',action:'open_library'};
          const match = query?.provider === provider && query.target?.resource === address.resource &&
            query.target.action === address.action;
          if (match) window.libraryLookups++;
          return {providers:[],rows:match && !window.unlisted ? [{provider,address}] : []};
        },
        async once(target, arg){
          invocations.push([target.address.action,arg.section]);
          return window.refuse ? {state:'failed',error:{message:'Library is unavailable'}} : {state:'succeeded',output:null};
        },
        async read(app, record) {
          if (app === 'tilo.workspace' && record === 'workspace/members')
            return {records:[{value:{people:[{actor:{member:{person}},role:'editor',removed:false}]}}]};
          return null;
        }
      },
    };
    window.shell = mountWebShell({peer});
  })`);
  async function press(target, dy) {
    const pos = await tab.evaluate(`(async () => {
      const el = ${target};
      if (!el) return null;
      el.scrollIntoView({block:'nearest'});
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const r = el.getBoundingClientRect();
      const xy = [r.x + r.width / 2, r.y + (${dy ?? 'r.height / 2'})];
      if (!el.contains(document.elementFromPoint(...xy))) throw Error(el.tagName + ' not reachable ' + JSON.stringify(r));
      return xy;
    })()`);
    assert.ok(pos, target);
    await click(tab, ...pos);
  }
  await until(tab,'!!address() && !document.querySelector(".w-window-bar").hidden','Browser ready');
  if (strip) return sixthTab(tab, origin, press);
  await press('address()');
  await tab.send('Input.insertText',{text:origin + '/garden'});
  await key(tab,'Enter');
  await until(tab, 'reports.length === 1', 'the garden link');
  await press('frame()', 20);
  await until(tab, 'reports.at(-1)?.[0] === "/seeds"', 'following the site link',3000);
  // After the narrow layout removes Library, widening must not reopen it.
  const resize = async (width, height) => {
    await tab.send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor:1, mobile:false});
    await until(tab,width === 390 ? '!button("Library")' : '!!button("Library")','Library breakpoint');
  };
  await resize(568, 320);
  await press('button("Library")');
  await until(tab,'!!button("History")','the Library menu');
  await resize(390, 844);
  await key(tab,'Escape');
  await resize(568, 320);
  assert.deepEqual(await tab.evaluate('[!!button("History"),button("Library").ariaExpanded]'), [false,'false']);
  await press('button("Library")');
  await until(tab,'!!button("History")','the reopened menu');
  await tab.send('Page.captureScreenshot',{format:'png'});
  const inside = await tab.evaluate(`(() => {
    const rect = frame().getBoundingClientRect();
    const x = rect.right - 46, y = rect.top + 20;
    if (document.elementFromPoint(x,y) !== frame()) throw Error('Form is not reachable '+JSON.stringify(rect));
    return {x,y};
  })()`);
  await click(tab,inside.x,inside.y);
  assert.deepEqual(await tab.evaluate('[document.activeElement===frame(),!!button("History"),button("Library").ariaExpanded]'),
    [true,false,'false']);
  await tab.send('Input.insertText',{text:'Marigold'});
  await resize(width, height);
  await until(tab,'innerWidth === ' + width + ' && !!button("Library")','desktop Browser');
  await tab.send('Page.captureScreenshot',{format:'png'});
  const point = await tab.evaluate('(() => {const r=frame().getBoundingClientRect();return {x:r.x+32,y:r.y+125}})()');
  await tab.send('Input.dispatchMouseEvent', {type:'mouseWheel', ...point, deltaX:0, deltaY:1400});
  await tab.send('Page.captureScreenshot',{format:'png'});
  await press('frame()', 74);
  const filled = await tab.evaluate('reports.at(-1)');
  assert.deepEqual(filled.slice(0,2),['/seeds','Marigold']);
  assert.ok(filled[2] > 0);
  await tab.evaluate('window.original = frame(); window.originalTab = selected(); window.titleBefore = selected().ariaLabel; true');
  const check = async () => {
    // The top document's hit test can see a returning frame before
    // Chromium has painted the embedded surface for pointer input.
    await until(tab,`frame() === original && selected() === originalTab && !original.closest('[inert],[hidden]') &&
      getComputedStyle(original).visibility === 'visible' && original.getBoundingClientRect().height > 0`,'visible original Browser page');
    await tab.send('Page.captureScreenshot',{format:'png'});
    const n = await tab.evaluate('reports.length');
    await press('frame()', 74);
    await until(tab,'reports.length > ' + n, 'site reports its original form');
    assert.deepEqual(await tab.evaluate('reports.slice(' + n + ')'), [filled]);
    assert.deepEqual(requests,['/garden','/seeds']);
  };
  const inactive = async () => {
    assert.ok(await tab.evaluate(`(() => {
      const active = document.activeElement;
      original.focus();
      const r = original.getBoundingClientRect();
      return active === document.activeElement && !!original.closest('[inert]') &&
        r.height > 0 && getComputedStyle(original).visibility === 'hidden' &&
        document.elementFromPoint(r.x+5,r.y+5) !== original;
    })()`));
    const tree = (await tab.send('Accessibility.getFullAXTree')).result.nodes;
    assert.ok(!tree.some(n => !n.ignored && n.role.value === 'Iframe'));
  };
  const enter = async () => {
    for (const type of ['keyDown','keyUp']) await tab.send('Input.dispatchKeyEvent',
      {type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13,text:type==='keyDown'?'\r':''});
  };
  async function tabTo(selector) {
    for (let i=0; i<40; i++) {
      if (await tab.evaluate('document.activeElement === ' + selector)) return;
      for (const type of ['rawKeyDown','keyUp']) await tab.send('Input.dispatchKeyEvent',
        {type,key:'Tab',code:'Tab',windowsVirtualKeyCode:9});
    }
    assert.fail('Not keyboard reachable: ' + selector);
  }
  // Cancellation belongs to the same address field that received the edit.
  // Leave the linked page, the form and the accepted starting address alone.
  await tab.evaluate(`address().focus(); address().select();
    window.editor = address(); window.blurs = 0;
    editor.addEventListener('blur', () => blurs++, {once:true}); true`);
  const draft = origin + '/not-submitted';
  await tab.send('Input.insertText',{text:draft});
  await tab.evaluate('address().dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
  assert.equal(await tab.evaluate('address().value'), draft);
  await key(tab,'Escape');
  assert.equal(await tab.evaluate('address().value'), origin + '/garden');
  assert.ok(await tab.evaluate(`address() === editor && document.activeElement === editor && !editor.readOnly &&
    !blurs && editor.selectionStart === editor.value.length && editor.selectionEnd === editor.value.length`));
  assert.ok(await tab.evaluate('frame() === original && selected() === originalTab'));
  await check();
  // An invalid edit is still a draft. It cannot replace the linked page,
  // create a history entry or open a second notification on another Return.
  await tab.evaluate('address().focus(); address().select()');
  const invalid = origin + 'oops/next';
  await tab.send('Input.insertText',{text:invalid});
  for (let i=0; i<2; i++) {
    await enter();
    assert.deepEqual(await tab.evaluate(`[address().value,document.activeElement===editor,
      editor.getAttribute('aria-invalid'),frame()===original,original.isConnected,
      selected()===originalTab,selected().ariaLabel===titleBefore,
      document.querySelectorAll('[data-toast-text="Check the web address and try again."]').length,
      [...document.querySelectorAll('.w-window-step button')].every(button=>button.disabled)]`),
      [invalid,true,'true',true,true,true,true,1,true]);
    assert.deepEqual(requests,['/garden','/seeds']);
  }
  await key(tab,'Escape');
  assert.deepEqual(await tab.evaluate(`[address().value,document.activeElement===editor,
    editor.hasAttribute('aria-invalid'),!!document.querySelector('[data-toast-text="Check the web address and try again."]')]`),
    [origin + '/garden',true,false,false]);
  await check();
  for (const section of ['History','Bookmarks']) {
    // The production peer hides resourceScope until it is ready. The action
    // session, device and member all stay the same in this transition.
    await tab.evaluate(`(() => {
      const current = peer.getSnapshot, scope = peer.resourceScope;
      peer.getSnapshot = () => ({phase:'connecting',deviceId:'desktop',
        health:{transport:{authenticated:false,phase:'reconnecting'}}});
      delete peer.resourceScope;
      for (const update of observers) update(peer.getSnapshot());
      window.frozen = newTab().disabled && document.querySelector('.w-window-again').hidden &&
        original === frame() && getComputedStyle(original).visibility === 'hidden';
      peer.getSnapshot = current;
      peer.resourceScope = scope;
      for (const update of observers) update(peer.getSnapshot());
    })()`);
    await until(tab,'!newTab().disabled','membership after reconnect');
    assert.ok(await tab.evaluate('frozen && original === frame() && !document.querySelector(".w-window-again").hidden'));
    if (section === 'History') {
      await press('button("Library")');
      await press('button("History")');
    } else {
      await tabTo('button("Library")');
      await enter();
      await until(tab,'!!button("Bookmarks")','Bookmarks in the keyboard menu');
      if (!await tab.evaluate('document.activeElement === button("Bookmarks")')) await key(tab,'ArrowDown');
      assert.ok(await tab.evaluate('document.activeElement === button("Bookmarks")'));
      await enter();
    }
    await until(tab,'!!back()',section);
    assert.equal(await tab.evaluate('back().closest(".w-nav-head").querySelector("h1").innerText'),section);
    assert.ok(await tab.evaluate('original === frame() && original.isConnected && selected().ariaLabel === titleBefore'));
    await inactive();
    if (section === 'History') await press('back()');
    else { await tabTo('back()'); await enter(); }
    await until(tab,'!back()', 'the original page');
    assert.ok(await tab.evaluate('original === frame() && originalTab === selected() && !frame().closest("[inert]") && selected().ariaLabel === titleBefore'));
    assert.equal(await tab.evaluate('address().value'),origin + '/garden');
    assert.ok(await tab.evaluate('document.activeElement === button("Library")'));
    await check();
  }
  assert.deepEqual(await tab.evaluate('invocations'),[['open_library','history'],['open_library','bookmarks']]);
  await tab.evaluate('window.refuse=true');
  await press('button("Library")');
  await press('button("History")');
  await until(tab,'!!back() && document.body.innerText.includes("That attempt failed.")','the Library error');
  assert.ok(await tab.evaluate('!document.body.innerText.includes("Library is unavailable")'));
  assert.deepEqual(await tab.evaluate('invocations.slice(2)'),[['open_library','history']]);
  // Keep the real pointer click, modelling a browser that does not focus
  // a button on mouse down. Back must still return to the opener.
  await tab.evaluate(`document.activeElement.blur();
    back().addEventListener('mousedown', event => event.preventDefault(), {once:true});
    back().addEventListener('click', event => {
      window.pointerBack = event.isTrusted && event.detail > 0 && document.activeElement === document.body;
    }, {once:true}); true`);
  await press('back()');
  assert.ok(await tab.evaluate('window.pointerBack && document.activeElement === button("Library")'));
  await check();
  await press('newTab()');
  await until(tab,'selected() !== originalTab && address() === document.activeElement', 'the second address');
  await tab.send('Input.insertText',{text:'Unsubmitted'});
  await key(tab,'Escape');
  assert.ok(await tab.evaluate('address() === document.activeElement && !address().value && !frame()'));
  await tab.send('Input.insertText',{text:'Local draft'});
  await inactive();
  await press('originalTab');
  await check();
  await tab.evaluate('shell.openApp("notes")');
  await until(tab,'!!document.querySelector(".w-window-group[hidden]") && !!document.querySelector(".w-split-primary > .ts-tl-host .w-root")','switch to Notes');
  assert.ok(await tab.evaluate(`(() => {
    const pane = document.querySelector('.w-split-primary');
    const notes = pane.querySelector(':scope > .ts-tl-host').getBoundingClientRect();
    return notes.width === pane.clientWidth && notes.height === pane.clientHeight &&
      pane.scrollWidth === pane.clientWidth && pane.scrollHeight === pane.clientHeight;
  })()`));
  await inactive();
  await tab.evaluate('shell.openApp("browser")');
  await check();
  assert.ok(await tab.evaluate('document.querySelectorAll("iframe.w-webview-frame").length === 1'));
  assert.doesNotMatch(await tab.evaluate('sessionStorage.getItem("tilo-window-group")'), /Marigold|Local draft|garden|seeds/);
  await press('originalTab');
  await key(tab,'Delete');
  await until(tab,'!original.isConnected && !document.querySelector(".w-webview-frame")','close the original page');
  assert.equal(await tab.evaluate('address().value'),'Local draft');
  await press('newTab()');
  await until(tab,'address() === document.activeElement && !address().value && !frame()','fresh tab');
  assert.deepEqual(requests,['/garden','/seeds']);
  await tab.send('Input.insertText',{text:origin + '/garden'});
  await key(tab,'Enter');
  await until(tab,'reports.at(-1)?.[0] === "/garden"', 'explicit reopen');
  await tab.evaluate('window.original = frame(); window.refuse = false; window.unlisted = true');
  await press('button("Library")');
  await press('button("History")');
  await until(tab, '!!back()', 'the reopened Library');
  await until(tab, 'document.body.innerText.includes("The history command isn’t available in this session. The list may be incomplete.")',
    'History unavailable without a root operation');
  assert.equal(await tab.evaluate('libraryLookups'), 4);
  assert.deepEqual(await tab.evaluate('invocations.slice(2)'),[['open_library','history']]);
  await press('newTab()');
  await inactive();
  await tab.evaluate('session.abort()');
  await until(tab,'!original.isConnected && !document.querySelector(".w-webview-frame") && !sessionStorage.getItem("tilo-window-group")','retirement');
  assert.deepEqual(requests,['/garden','/seeds','/garden']);
}

async function sixthTab(tab, origin, press) {
  for (let count = 2; count <= 6; count++) {
    await press('newTab()');
    await until(tab, 'document.querySelectorAll(".w-window-tab").length === ' + count +
      ' && address() === document.activeElement', 'fresh address');
  }
  await tab.send('Input.insertText', {text:origin + '/bread'});
  await tab.evaluate(`(() => {
    window.strip = document.querySelector('.w-window-tabs');
    window.position = () => {
      const r = selected().getBoundingClientRect(), b = strip.getBoundingClientRect();
      return [b.left, b.right, strip.scrollLeft, r.left, r.right,
        selected().contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2)), document.activeElement === address()];
    };
  })()`);
  const settle = () => tab.evaluate('new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(position()))))');
  const submit = async n => {
    await key(tab,'Enter');
    await until(tab,'reports.length === ' + n, 'page submission ' + n);
    const p = await settle();
    console.log('Sixth tab', n, p);
    assert.ok(p[6], 'address still focused');
    if (n === 4) assert.equal(p[2], 0);
    else assert.ok(p[5] && p[3] >= p[0] && p[4] <= p[1], 'title in reach');
  };
  await submit(1);
  await submit(2);
  assert.equal(await tab.evaluate('address().value'),origin + '/bread');
  assert.equal(await tab.evaluate('JSON.parse(sessionStorage.getItem("tilo-window-group")).tabs[5].origin'),origin);
  // Model a temporary loss of the button's intrinsic width. The browser
  // clamps the offset before the strip returns to its former width.
  await tab.evaluate(`window.addEventListener('keydown', () => {
    const again = document.querySelector('.w-window-again');
    again.style.cssText = "width:46px;white-space:nowrap;overflow:hidden";
    window.wide = position();
    again.removeAttribute('style');
    window.clipped = position();
  }, {once:true, capture:true})`);
  await submit(3);
  assert.ok(await tab.evaluate('wide[1] > clipped[1] && !clipped[5]'));
  await tab.evaluate('strip.scrollLeft = 0');
  await settle();
  await submit(4);
}
