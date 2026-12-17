import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {launch, serve} from '../../../../../tools/web/chrome.mjs';

test('a Browser patch can retain a frame but cannot revive or redirect it', async t => {
  const root = mkdtempSync(join(tmpdir(), 'tilo-page-'));
  writeFileSync(join(root, 'index.html'), '<!doctype html><main data-tl-dir="apps/tl/browser"></main>');
  writeFileSync(join(root, 'one.html'), '<a href="two.html">Seeds</a>');
  writeFileSync(join(root, 'two.html'), '<h1>Peas and beans</h1>');
  const server = await serve(root, {also: [fileURLToPath(new URL('../', import.meta.url))]});
  let browser;
  t.after(async () => {
    await browser?.close();
    await server.close();
    rmSync(root, {recursive:true, force:true});
  });
  browser = await launch();
  const tab = await browser.tab();
  await tab.navigate(server.url + '/index.html');
  await tab.waitFor('!!document.querySelector("main")');
  const requests = [];
  browser.on(({method, params}) => {
    if (method === 'Network.requestWillBeSent' && params.type === 'Document') {
      const url = new URL(params.request.url);
      if (url.origin === server.url) requests.push(url.pathname);
    }
  });
  await tab.send('Network.enable');
  const result = await tab.evaluate(`(async () => {
    const {prepareBrowserPage} = await import('/shell/browser-page.mjs');
    const {morphChildren} = await import('/shell/tilolang-view.mjs');
    const root = document.querySelector('main');
    const a = location.origin + '/one.html', b = location.origin + '/two.html';
    function render(url, submitted = null, record = 'first') {
      const tpl = document.createElement('template');
      if (url) {
        tpl.innerHTML = '<div class="w-webview" data-k="page"><iframe class="w-webview-frame" sandbox></iframe></div>';
        tpl.content.firstChild.dataset.record = record;
        tpl.content.querySelector('iframe').src = url;
      }
      prepareBrowserPage(root, tpl.content, submitted);
      morphChildren(root, tpl.content);
      return root.querySelector('iframe[src]');
    }
    async function submit(url) {
      const frame = render(url, url);
      if (!frame) throw Error('Address was not opened');
      await new Promise(resolve => frame.addEventListener('load', resolve, {once:true}));
      return frame;
    }
    const first = await submit(a);
    if (render(a) !== first) return 'unrelated render';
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
  })()`);
  assert.equal(result, 'passed');
  assert.deepEqual(requests, ['/one.html', '/two.html', '/one.html', '/one.html', '/two.html']);
});
