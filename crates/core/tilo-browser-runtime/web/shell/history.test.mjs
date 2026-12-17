import assert from 'node:assert/strict';
import test from 'node:test';
import {followHistory} from './tilolang-view.mjs';

const tick = () => new Promise(resolve => setImmediate(resolve));
const feed = {provider:'tilo.activity', address:{resource:'workspace.activity', action:'feed'}};

function fixture(t, invoke) {
  const replies = new Map(), cancelled = [];
  const actions = {
    invoke(target, query) {
      const id = replies.size + 1;
      replies.set(id, invoke(target, query));
      return {id, done:Promise.resolve({state:'accepted'}), cancel:() => cancelled.push(id)};
    },
    async observe(id) { return {state:'item', sequence:'1', value:await replies.get(id)}; },
  };
  const client = {workspace:'garden', peer:{actions}, catalogue:async () => ({rows:[feed]})};
  const readings = [];
  const mod = {
    page:'workspace.activity/feed~this~all-time~-~0',
    web_history_page:() => JSON.stringify({page:mod.page}),
    web_set_reading:(_, page, json) => {
      readings.push([page, JSON.parse(json)]);
      return JSON.stringify({ok:true, body:'history'});
    },
  };
  const view = followHistory(client, mod, 1, () => view.refresh());
  t.after(view.dispose);
  return {client, mod, readings, view, cancelled};
}

test('History reads the selected page once and drops a late answer after changing filters', async t => {
  const calls = [];
  let release;
  const {mod, readings, view, cancelled} = fixture(t, (target, query) => {
    calls.push([target, query]);
    if (calls.length === 1) return new Promise(resolve => { release = resolve; });
    return {entries:[{id:'garden'}]};
  });
  view.refresh();
  await tick();
  mod.page = 'workspace.activity/feed~all~week~notes~400~Garden/a~b';
  view.refresh();
  await tick();
  release({entries:[{id:'late'}]});
  await tick();
  assert.deepEqual(cancelled, [1]);
  assert.deepEqual(calls, [
    [feed, {scope:'this-workspace', period:'all-time', limit:0}],
    [feed, {scope:'all-workspaces', period:'week', lens:'notes', limit:400, path:'Garden/a~b'}],
  ]);
  assert.deepEqual(readings, [[mod.page, {feed:{entries:[{id:'garden'}]}}]]);
});

test('History distinguishes an empty feed from an unavailable one and clears stale results', async t => {
  const {client, mod, readings, view} = fixture(t, async () => ({entries:[]}));
  view.refresh();
  await tick();
  client.catalogue = async () => ({rows:[]});
  const initial = mod.page;
  mod.page = 'workspace.activity/feed~this~today~-~0';
  view.refresh();
  await tick();
  assert.deepEqual(readings, [[initial, {feed:{entries:[]}}], [mod.page, null]]);
});

test('History drops an in-flight answer when workspace access ends', async t => {
  let release;
  const {mod, readings, view} = fixture(t, () => new Promise(resolve => { release = resolve; }));
  view.refresh();
  await tick();
  view.changed([{app:'workspace/access', reason:'refused'}]);
  release({entries:[{id:'late'}]});
  await tick();
  assert.deepEqual(readings, [[mod.page, null]]);
});

test('History releases an accepted read even when the window closes before admission finishes', async t => {
  let accept, observed = 0, cancelled = 0;
  const {client, readings, view} = fixture(t, () => {});
  client.peer.actions.invoke = () => ({
    done:new Promise(resolve => { accept = resolve; }),
    cancel:() => { cancelled++; },
  });
  client.peer.actions.observe = () => { observed++; };
  view.refresh();
  await tick();
  view.dispose();
  accept({state:'accepted'});
  await tick();
  assert.equal(cancelled, 1);
  assert.equal(observed, 0);
  assert.deepEqual(readings, []);
});

test('History retires a populated view when the signed session ends', async t => {
  const controller = new AbortController();
  const {client, mod, readings, view, cancelled} = fixture(t, () => ({entries:[{id:'mint'}]}));
  view.dispose();
  client.peer.actions.retired = controller.signal;
  const next = followHistory(client, mod, 1, () => {});
  t.after(next.dispose);
  next.refresh();
  await tick();
  controller.abort();
  await tick();
  assert.deepEqual(cancelled, [1]);
  assert.deepEqual(readings, [[mod.page, {feed:{entries:[{id:'mint'}]}}], [mod.page, null]]);
});
