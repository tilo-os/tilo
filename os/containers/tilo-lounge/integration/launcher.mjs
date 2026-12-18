// Exercise the shipped shell and its actual WebAssembly event bindings without
// rebuilding the entry server or starting a workspace for a launcher edit.
import assert from 'node:assert/strict';
import {cpSync, mkdtempSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {launch, serve} from '../../../../tools/web/chrome.mjs';
import {key, searcher, until} from './shell.mjs';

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
  await key(tab, 'Escape');
  await until(tab, "!document.querySelector('dialog[open]')", 'the name form closing');

  // Permission can change after discovery. Choosing a cached command must
  // check again before it requests anyone's contact details.
  await tab.evaluate('window.allowed = false');
  await search(tab, 2, 'waiting', 'Waiting to join');
  await until(tab, "!!document.querySelector('.tilo-waiting .tilo-entry-error:not([hidden])')", 'the access refusal');
  assert.equal(await tab.evaluate('window.reads'), 0);
} finally {
  await browser?.close();
  await server?.close();
  rmSync(root, {recursive: true, force: true});
}
