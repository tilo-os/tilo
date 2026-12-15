import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
const read = (name) => readFileSync(new URL(name, import.meta.url), 'utf8');
const { sourceViews, reviewSource } = runInNewContext(read('source.js') + ';({sourceViews,reviewSource})');
function importView(src, name) {
  const parsed = sourceViews(src);
  const tree = parsed.tree(parsed.views.find((v) => v.name === name));
  const edits = {};
  function visit(n) {
    edits[n.id] = {
      fields: Object.fromEntries(Object.entries(n.fields).map(([key, t]) => [key, t.value])),
      order: n.kids.map((k) => k.id),
    };
    n.kids.forEach(visit);
  }
  visit(tree);
  return { tree, edits, review: () => reviewSource(src, tree, edits) };
}
test('Quick Settings edits keep every real device binding and action', () => {
  const src = read('../../apps/tl/shell/quick.tl');
  const { tree, edits, review } = importView(src, 'levels');
  assert.equal(review().result, src);
  const volume = tree.kids[1].kids[1];
  assert.equal(volume.kind, 'Slider');
  edits[volume.id].fields.label = 'Sound level';
  assert.equal(review().result, src.replace('label: "Volume"', 'label: "Sound level"'));
});
test('move source calls with actions and edit their labels together', () => {
  const src = 'view v() { row(gap: .related) { ui.Button("Next") { on press: go() } ui.Text(user.name) } }';
  const { tree, edits, review } = importView(src, 'v');
  const row = tree.kids[0];
  edits[row.id].direction = 'stack';
  edits[row.id].order.reverse();
  edits[row.id].fields.gap = 12;
  edits[row.kids[0].id].fields[0] = 'Go';
  assert.equal(
    review().result,
    'view v() { stack(gap: .sibling) { ui.Text(user.name) ui.Button("Go") { on press: go() } } }',
  );
});
test('reject crossing conditions, missing children and expression injection', () => {
  const { tree, edits, review } = importView(
    'view v() { stack { ui.Text("Now") if shown { ui.Text("Here") } } }',
    'v',
  );
  const stack = tree.kids[0],
    order = edits[stack.id].order;
  order.reverse();
  assert.throws(review, /adjacent/);
  order.reverse();
  edits[stack.kids[0].id].fields[0] = '{evil()}';
  assert.throws(review, /literal/);
  order.pop();
  assert.throws(review, /removed/);
});
