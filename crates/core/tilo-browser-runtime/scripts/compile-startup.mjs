// Compile the first workspace with the same engine the site serves. Apps
// share many imports, so ship each module once with each root's load order.
import {existsSync, readdirSync, readFileSync, writeFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {appTitles, EXTRA_EMBED_PACKAGES} from '../web/shell/tilolang-view.mjs';

const out = resolve(process.argv[2]);
const engine = await import(pathToFileURL(`${out}/tilolang_web.js`));
engine.initSync({module: readFileSync(`${out}/tilolang_web_bg.wasm`)});
const index = JSON.parse(readFileSync(`${out}/apps-index.json`, 'utf8'));
// The launcher must find a translated name before its lazy package is opened.
for (const app of index) {
  const dir = resolve(app.dir, 'locales');
  if (!existsSync(dir)) continue;
  const files = readdirSync(dir).filter(file => file.endsWith('.ftl')).sort();
  app.titles = appTitles(app.appId, files.map(file => [file, readFileSync(resolve(dir, file), 'utf8')]));
}
const files = {};
const modules = new Map();
const roots = {};
for (const slug of ['shell', 'assistant', ...EXTRA_EMBED_PACKAGES]) {
  const app = index.find(item => item.slug === slug);
  if (!app) throw new Error(`Missing startup app: ${slug}`);
  const source = readFileSync(`${out}/apps/${slug}.json`, 'utf8');
  const result = JSON.parse(engine.build_startup_package(source, app.dir));
  if (!result.ok) throw new Error(`${slug}: ${result.message}`);
  Object.assign(files, JSON.parse(source));
  roots[app.dir] = result.modules.map(module => {
    const prev = modules.get(module.dir);
    if (prev && (prev.wasm !== module.wasm || prev.ids !== module.ids)) {
      throw new Error(`Conflicting builds of ${module.dir}`);
    }
    modules.set(module.dir, module);
    return module.dir;
  });
  app.startup = true;
}
writeFileSync(`${out}/startup.json`, JSON.stringify({files, modules: [...modules.values()], roots}));
writeFileSync(`${out}/apps-index.json`, JSON.stringify(index));
