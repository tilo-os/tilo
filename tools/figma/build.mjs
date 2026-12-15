import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
const read = (name) => readFileSync(new URL(name, import.meta.url), 'utf8');
const id = process.argv[2];
if (!id || !/^[a-zA-Z0-9-]+$/.test(id)) throw Error('Pass the relaunch command from the Figma manifest.');
const dir = new URL('../../target/figma/', import.meta.url);
mkdirSync(dir, { recursive: true });
const demo = read('../../apps/tl/shell/quick.tl').match(/^view levels\(\) \{[^]*?^\}/m)[0];
const names = JSON.parse(read('../../crates/ui/ui-graph/components.json')).components.map((c) => c.name);
const data = (value) => JSON.stringify(value).replaceAll('<', '\\u003c');
const html = read('ui.html')
  .replace('/*SOURCE*/', () => read('source.js'))
  .replace('__DEMO__', () => data(demo))
  .replace('__CATALOG__', () => data(names));
writeFileSync(new URL('ui.html', dir), html);
writeFileSync(new URL('code.ts', dir), read('code.ts').replace('__RELAUNCH__', id));
