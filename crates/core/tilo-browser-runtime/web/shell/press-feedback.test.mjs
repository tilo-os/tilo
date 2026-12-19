import {appFeedback} from './host.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {parseMessages} from '../arrival.mjs';
import {createWorkspaceClient, failedInvocation} from './client.mjs';
import {directPressFeedback, pressVisible, pressOpening, pressReporter, pressRecipient, pressReports} from './tilolang-view.mjs';

for (const language of ['en-US', 'de-DE']) {
  const words = parseMessages(readFileSync(new URL(`../locales/${language}.ftl`, import.meta.url), 'utf8'));
  test(`direct press feedback uses only the ${language} outcome, never diagnostic text`, async () => {
    const detail = 'forbidden: private-fiction.epub record fiction-42';
    for (const [error, kind] of [
      [failedInvocation(detail, 'permission-denied'), 'permission'],
      [failedInvocation(detail, 'unknown-action'), 'unavailable'],
      [failedInvocation(detail, 'permission_denied'), 'permission'],
      [failedInvocation(detail, 'unknown_action'), 'unavailable'],
      [failedInvocation(detail, 'not_supported'), 'unavailable'],
      [failedInvocation(detail, 'cancelled'), 'cancelled'],
      [failedInvocation(detail, 'refused'), 'refused'],
      [new Error(detail), 'unconfirmed'],
    ]) {
      const shown = [];
      await pressReporter(() => true)({}, error, async () => words, item => shown.push(item));
      assert.ok(words.get('press-' + kind));
      assert.deepEqual(shown, [{title: words.get('press-' + kind), pressFailure: true}]);
      assert.equal(error.code, undefined);
      assert.equal(error.message, detail);
    }
  });
}

function fixture() {
  const peer = {userPublicKey:'reader', workspace:'library', actions:{retired:{aborted:false}},
    resourceScope:{origin:'fiction', workspace:'library', hostDevice:'desk'}};
  return {peer, workspace:'library'};
}

test('one report per press across batches, independent of wording and other owners', async () => {
  const shown = [], press = {invocation:'first'}, seen = pressReports();
  const emit = (report, p) => report(p, new Error(), async () => null, item => shown.push(item));
  const current = pressRecipient(fixture());
  await Promise.all([emit(pressReporter(current, seen), press), emit(pressReporter(current, seen), press)]);
  await emit(pressReporter(current, seen), {...press});
  assert.equal(shown.length, 1);
  await emit(pressReporter(current, seen), {invocation:'second'});
  const unnumbered = {};
  await emit(pressReporter(current, seen), unnumbered);
  await emit(pressReporter(current, seen), unnumbered);
  await emit(pressReporter(current, seen), {...unnumbered});
  await emit(pressReporter(pressRecipient(fixture())), press);
  assert.equal(shown.length, 5);
});

test('missing or inconsistent recipients cannot become eligible after capture', () => {
  for (const key of ['resourceScope', 'actions', 'userPublicKey', 'workspace']) {
    const client = fixture();
    const original = client.peer[key];
    client.peer[key] = undefined;
    const current = pressRecipient(client);
    client.peer[key] = original;
    assert.equal(current(), false);
  }
  const client = fixture();
  client.peer.resourceScope.workspace = 'other';
  const current = pressRecipient(client);
  client.peer.resourceScope.workspace = 'library';
  assert.equal(current(), false);
});

test('a stale response or recipient change during translation retires feedback', async () => {
  for (const change of [
    c => { c.peer.actions.retired.aborted = true; },
    c => { c.peer.userPublicKey = 'other'; },
    c => { c.peer.resourceScope = undefined; },
    c => { c.peer.resourceScope.hostDevice = 'other'; },
    c => { c.workspace = 'other'; },
    c => { c.peer.actions = {}; },
  ]) {
    const client = fixture();
    const report = pressReporter(pressRecipient(client));
    const fail = () => assert.fail('stale feedback');
    await report({}, new Error(), async () => { change(client); return null; }, fail);
    await report({}, new Error(), fail, fail);
  }
});

test('a ready press after cold open or reconnect cannot revive an earlier response', async () => {
  const client = fixture();
  const scope = client.peer.resourceScope;
  client.peer.resourceScope = undefined;
  const opening = pressOpening(client);
  const capture = () => pressReporter(pressRecipient(client, opening));
  const shown = [];
  const report = (send, id) => send({}, new Error(), async () => null, () => shown.push(id));
  const cold = capture();
  client.peer.resourceScope = scope;
  await report(cold, 'cold');
  await report(capture(), 'ready');
  const delayed = capture();
  client.peer.actions = {};
  await report(delayed, 'delayed');
  await report(capture(), 'reconnected');
  client.peer.userPublicKey = 'other';
  await report(capture(), 'different viewer');
  assert.deepEqual(shown, ['ready', 'reconnected']);
});

test('workspace client keeps rejected, unanswered and observed results distinct', async () => {
  const detail = 'fiction-42.epub';
  const reject = code => Object.assign(new Error(detail), {name:'ActionsError', code, refusal:null});
  const cases = [
    [reject('not_permitted'), 'permission'],
    [reject('unknown_action'), 'unavailable'],
    [reject('remote_actions_unavailable'), 'unavailable'],
    [reject('action_confirmation_required'), 'confirmation'],
    [reject('invalid_arguments'), 'refused'],
    [reject('stale_revision'), 'changed'],
    [reject('unknown_invocation'), 'refused'],
    [reject('invocation_conflict'), 'refused'],
    [reject('not_cancellable'), 'refused'],
    [reject('refused'), 'refused'],
    [reject('not_admitted'), 'refused'],
    [reject('not_ready'), 'unavailable'],
    [reject('signature_required'), 'signature'],
    [reject('key_revoked'), 'refused'],
    [reject('unanswered'), 'unconfirmed'],
    [Object.assign(new Error(detail), {name:'ActionsError', code:'unavailable'}), 'unconfirmed'],
    [{state:'cancelled', message:'declined'}, 'declined'],
    [{state:'failed', error:{code:'other'}}, 'failed'],
    [new Error(detail), 'unconfirmed'],
    [{state:'unknown', message:detail}, 'unconfirmed'],
    [{state:'cancelled'}, 'cancelled'],
    [{state:'accepted', invocation:'provider'}, 'permission'],
    [{state:'succeeded'}, null],
  ];
  const catalogues = ['en-US', 'de-DE'].map(lang =>
    parseMessages(readFileSync(new URL(`../locales/${lang}.ftl`, import.meta.url), 'utf8')));
  for (const [result, kind] of cases) {
    const {peer} = fixture();
    let calls = 0;
    peer.actions.once = async () => {
      calls++;
      if (result instanceof Error) throw result;
      return result;
    };
    peer.actions.observe = async id => {
      assert.equal(id, 'provider');
      return {state:'failed', error:{code:'not_permitted', message:detail}};
    };
    const client = createWorkspaceClient(peer);
    const shown = [];
    const report = pressReporter(pressRecipient(client));
    try {
      await client.invoke({provider:'fiction', address:{resource:'book', action:'read'}}, {});
    } catch (error) {
      for (const words of catalogues) {
        assert.ok(words.get('press-' + kind));
        await report({}, error, async () => words, item => shown.push(item.title));
      }
    }
    assert.equal(calls, 1);
    assert.deepEqual(shown, kind ? catalogues.map(words => words.get('press-' + kind)) : []);
  }
});

test('cached views and presses with their own feedback stay out of direct reporting', () => {
  const host = {style:{display:'flex'}};
  const surface = {isConnected:true, closest:() => null};
  assert.equal(pressVisible(host, surface, null), true);
  assert.equal(pressVisible(host, surface, {selected:() => false}), false);
  host.style.display = 'none';
  assert.equal(pressVisible(host, surface, null), false);
  for (const key of ['_entry', '_composer', '_question', '_startAssistant', 'call_id']) {
    assert.equal(directPressFeedback({[key]:'owned'}, null), false);
  }
  // A date picker submits its typed field without a text draft object.
  assert.equal(directPressFeedback({action:'edit-text', argument:{field:'day', value:'2027-01-09'}}, null), false);
  assert.equal(directPressFeedback({action:'open_library', argument:{section:'history'}}, null), true);
  assert.equal(directPressFeedback({}, {}), false);
  assert.equal(directPressFeedback({}, null), true);
});

test('direct feedback leaves the linked editor warning and unrelated Undo with their owners', () => {
  const live = new Set();
  function show(message) {
    live.add(message);
    return {close: () => live.delete(message)};
  }
  const undo = {title:'Archived', onClick:() => {}};
  show(undo);
  const warning = 'Copy your changes before leaving.';
  const editor = appFeedback(show, warning, 'Tasks');
  for (const [name, previous] of [['Tasks', editor], ['Books'], ['Calendar'], ['Tilo']]) {
    const message = {title:'That request was refused.', pressFailure:true};
    assert.equal(appFeedback(show, message, name, previous), previous);
    assert.deepEqual([...live].at(-1), {title:name, body:message.title, pressFailure:true});
    assert.ok(live.has(warning) && live.has(undo));
  }
  editor.close();
  assert.ok(!live.has(warning) && live.has(undo));
});
