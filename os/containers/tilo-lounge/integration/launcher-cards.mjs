import assert from 'node:assert/strict';

// Only stage fixtures at open. The packaged engine draws each component, the
// host handles the keys and the workspace boundary records every invocation.
async function stage() {
  const {loadTilolangEngine, mountTilolangApp} = await import('/v/previous/shell/tilolang-view.mjs');
  document.body.style.cssText = 'height:100dvh;margin:0;display:flex';
  const engine = await loadTilolangEngine();
  const {mod, ensureAppFiles} = engine;
  const shelf = 'apps/tl/shelf';
  engine.ensureAppFiles = dir => dir === shelf ? mod.merge_files(JSON.stringify({
    'apps/tl/shelf/app.tl': `app so.tilo.shelf "Shelf" ()
type Book {
    page: Int
}
root Book
default view shelf for Book
action resume(b: Book) { b.page = 10 }
action restart(b: Book) { b.page = 1 }
action previous(b: Book, page: Int = b.page - 1) {
    require b.page > 1 "There is no earlier page"
    b.page = page
}
view shelf(b: Book) {
    stack {
        ui.Card(title: "Reading list") { ui.Text("Saved for later") }
        ui.Card(accessible_name: "Field guide") {
            on activate: resume(b)
            body: {
                row {
                    ui.Button("Previous page") { on press: previous(b) }
                    ui.Button("Start over") { on press: restart(b) }
                }
            }
        }
    }
}`,
  })) : ensureAppFiles(dir);
  const scenarios = {'apps/tl/shell': "an empty shell's start cards", 'apps/tl/files': 'a grid of files'};
  engine.mod = {...mod, web_open_app(files, dir, raw) {
    const options = JSON.parse(raw);
    if (scenarios[dir]) {
      delete options.root;
      options.scenario = scenarios[dir];
    }
    return mod.web_open_app(files, dir, JSON.stringify(options));
  }};
  window.calls = [];
  window.show = appDir => {
    window.pane?.dispose();
    delete document.body.dataset.ready;
    window.pane = mountTilolangApp({
      container: document.body, appDir, locale: 'en-US', onReady() { document.body.dataset.ready = appDir; },
      client: {
        onChanges() { return () => {}; },
        async read() { return {records: []}; },
        async invoke(app, action, arg) { calls.push([app, action, arg.card ?? arg.paths ?? null]); },
      },
    });
  };
}

export async function launcherCards(tab, url) {
  await tab.navigate(url + '/blank.html');
  await tab.waitFor('location.pathname === "/blank.html" && !!document.body');
  await tab.evaluate(`(${stage})()`);
  const show = async slug => {
    await tab.evaluate(`show('apps/tl/${slug}')`);
    await tab.waitFor('document.body.dataset.ready || !!document.querySelector(".w-empty-err")', {timeout: 8000});
    assert.equal(await tab.evaluate('document.body.dataset.ready'), 'apps/tl/' + slug, await tab.evaluate('document.body.innerText'));
  };
  const press = async (code, shift = false) => {
    const key = code === 'Space' ? ' ' : code;
    const text = code === 'Space' ? ' ' : code === 'Enter' ? '\r' : '';
    const data = {key, code, windowsVirtualKeyCode: {Tab:9, Enter:13, Space:32}[code], modifiers:shift ? 8 : 0};
    await tab.send('Input.dispatchKeyEvent', {type:'keyDown', ...data, text});
    await tab.send('Input.dispatchKeyEvent', {type:'keyUp', ...data});
  };
  const tree = async () => (await tab.send('Accessibility.getFullAXTree')).result.nodes.filter(n => !n.ignored);
  const flag = (n, name) => n.properties?.some(p => p.name === name && p.value.value === true);
  const focused = async (name, role = 'button') => {
    const node = (await tree()).find(n => flag(n, 'focused') && n.role.value !== 'RootWebArea');
    assert.deepEqual([node?.role.value, node?.name.value], [role, name]);
    assert.ok(flag(node, 'focusable') && !flag(node, 'disabled'));
    assert.ok(await tab.evaluate(`(() => {
      const el = document.activeElement, r = el.getBoundingClientRect();
      return el.matches(':focus-visible') && parseFloat(getComputedStyle(el).outlineWidth) > 0 &&
        el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    })()`), name);
  };
  const tabTo = async selector => {
    for (let i = 0; i < 40; i++) {
      await press('Tab');
      if (await tab.evaluate(`document.activeElement.matches('${selector}')`)) return;
    }
    assert.fail(`Unreachable by Tab: ${selector}`);
  };
  const activate = async (code, expected) => {
    await press(code);
    const calls = await tab.evaluate('new Promise(resolve => requestAnimationFrame(() => resolve(calls.splice(0))))');
    assert.deepEqual(calls, [expected], `${code} must send only the focused action`);
  };
  for (const [width, height] of [[390, 568], [1280, 800]]) {
    await tab.send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor:1, mobile:false});
    await show('shell');
    assert.equal(await tab.evaluate('document.body.innerText.includes("Write ideas down")'), width > 390);
    await tabTo('.w-grid > .w-card[aria-label="Notes"]');
    for (const name of ['Notes', 'Tasks']) {
      if (name === 'Tasks') await press('Tab');
      for (const code of ['Enter', 'Space']) {
        await focused(name);
        await activate(code, ['so.tilo.session', 'launchpad', name.toLowerCase()]);
      }
    }
    await press('Tab', true);
    await focused('Notes');

    await show('files');
    await tabTo('.w-card[aria-label="Originals"]');
    await focused('Originals', 'region');
    await press('Tab');
    await focused('Select Originals');
    await activate('Enter', ['so.tilo.file-explorer', 'choose', ['~/Workshop/Originals']]);
    await focused('Deselect Originals');
    await activate('Space', ['so.tilo.file-explorer', 'choose', []]);

    await show('shelf');
    const nodes = await tree();
    const inactive = nodes.find(n => n.name?.value === 'Reading list' && n.role.value === 'region');
    const disabled = nodes.find(n => n.name?.value === 'Previous page' && n.role.value === 'button');
    assert.ok(inactive && !flag(inactive, 'focusable'));
    assert.ok(disabled && flag(disabled, 'disabled') && !flag(disabled, 'focusable'), JSON.stringify(disabled));
    assert.equal(disabled.description?.value, 'There is no earlier page');
    await press('Tab');
    await focused('Field guide', 'region');
    await press('Tab');
    for (const code of ['Enter', 'Space']) {
      await focused('Start over');
      await activate(code, ['so.tilo.shelf', 'restart', null]);
    }
    console.log(`Cards ${width}×${height}: keyboard focus, roles and single activations passed`);
  }
}
