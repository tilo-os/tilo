// Run from the repository root. No Figma credentials or network access needed.
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';

const scenarios = [
  ['Canvas', 'files and selection preview'],
  ['Windows', 'the windows preset'],
  ['macOS', 'the macos preset'],
  ['Strips', 'a window of several places'],
];

// This function runs inside use_figma. Match generated references by name so
// annotations and links to the original nodes survive a refresh.
async function targets(figma, shots) {
  const name = '15   Native shells';
  const page = figma.root.children.find(node => node.name === name) ?? figma.createPage();
  page.name = name;
  await figma.setCurrentPageAsync(page);
  const nodeIds = shots.map(({name, width, height}, index) => {
    const existing = page.children.find(node => node.name === name);
    if (existing && existing.type !== 'RECTANGLE') throw new Error('Name in use: ' + name);
    const node = existing ?? figma.createRectangle();
    if (!existing) {
      node.name = name;
      node.x = (index % 2) * (width + 80);
      node.y = Math.floor(index / 2) * (height + 100);
    }
    node.resize(width, height);
    return node.id;
  });
  return {currentPageId: page.id, nodeIds};
}

const args = process.argv.slice(2);
if (args.length && (args.length !== 2 || args[0] !== '--from')) {
  throw new Error('Usage: node tools/figma/shells.mjs [--from shot-directory]');
}
const dir = args.length ? resolve(args[1]) : mkdtempSync(join(tmpdir(), 'tilo-shells-'));
const files = [];
const shots = [];
for (const [label, scenario] of scenarios) {
  if (!args.length) {
    execFileSync(process.env.TILOLANG || 'target/debug/tilolang', [
      'shot', 'apps/tl/shell', '--search', 'apps/tl', '--scenario', scenario,
      '--viewport', '1280x800', '--output', dir,
    ], {stdio: ['ignore', 'ignore', 'inherit']});
  }
  for (const theme of ['light', 'dark']) {
    const path = join(dir, '1280x800', 'shell-' + scenario.replaceAll(' ', '-') + '-' + theme + '.png');
    const png = readFileSync(path);
    const width = png.readUInt32BE(16);
    const height = png.readUInt32BE(20);
    if (png.readUInt32BE(0) !== 0x89504e47 || width !== 1280 || height !== 800) {
      throw new Error('Unexpected capture: ' + path);
    }
    files.push({path, sha256: createHash('sha256').update(png).digest('hex')});
    shots.push({name: label + ' / ' + theme, width, height});
  }
}
const code = 'return await (' + targets.toString() + ')(figma,' + JSON.stringify(shots) + ')';
console.log(JSON.stringify({files, code}));
