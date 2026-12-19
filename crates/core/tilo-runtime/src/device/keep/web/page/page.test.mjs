// The page's handshake, byte for byte as the server's types encode it
// (`handshake.json`, which `tests.rs` checks against those types).
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {
  ack2, answeredInNoCall, blake3, browserNotices, browserPeerUrl, describePageProblem, hello, ownShellRecord,
  ownWorkspace, parseExact, quietCall, serverNonce, signedAct, signedOwnRecord,
} from './page.mjs';

const golden = JSON.parse(readFileSync(new URL('./handshake.json', import.meta.url), 'utf8'));
const bytes = text => Uint8Array.from(text.match(/../g) ?? [], pair => parseInt(pair, 16));
const hex = data => Array.from(data, b => b.toString(16).padStart(2, '0')).join('');

test('a hello carries the certificate exactly as it was issued', () => {
  for (const {certified, hello: expected} of golden.cases) {
    const {cert} = parseExact(certified);
    assert.equal(typeof cert.issued_at_ns, 'bigint', 'nanoseconds are read exactly');
    assert.equal(hex(hello(golden.protocol, cert, bytes(golden.nonce))), expected);
  }
});

test('the server\'s challenge is read past its certificate', () => {
  assert.equal(hex(serverNonce(bytes(golden.ack))), golden.server_nonce);
});

test('the device signs the server\'s challenge under the client tag', async () => {
  let signed;
  const answer = await ack2(async digest => { signed = digest; return new Uint8Array(64).fill(4); }, bytes(golden.server_nonce));
  assert.equal(hex(signed), golden.digest);
  assert.equal(hex(answer), `40${'04'.repeat(64)}`);
});

test('blake3 matches the reference across blocks and chunks', () => {
  for (const {len, hash} of golden.signing.hashes) {
    const input = Uint8Array.from({length: len}, (_, i) => i % 251);
    assert.equal(hex(blake3(input)), hash, `${len} bytes`);
  }
});

test('an act goes signed as the server checks it', async () => {
  const {act, message, call} = golden.signing;
  const {cert} = parseExact(golden.cases[0].certified);
  let signedOver;
  const sign = async digest => { signedOver = digest; return new Uint8Array(64).fill(4); };
  const made = await signedAct({cert, sign}, call.signed.workspace, 'notes', act,
    {invocation: call.signed.invocation, issuedAtNs: call.signed.issued_at_ns});
  assert.equal(hex(signedOver), message);
  assert.deepEqual(JSON.parse(JSON.stringify(made)), call);
});

test('a call on the own desktop goes signed as the person\'s devices check it, and nothing else does', async () => {
  const {desktop, asked, message, call} = golden.signing.own_record;
  const {cert} = parseExact(golden.cases[0].certified);
  assert.equal(ownWorkspace(Uint8Array.from(cert.user_public_key)), asked.workspace, 'the own workspace, derived from the root key');
  assert.equal(ownShellRecord(desktop), asked.record, 'the shell\'s record of the person for the page\'s workspace');
  let signedOver;
  const sign = async digest => { signedOver = digest; return new Uint8Array(64).fill(4); };
  const made = await signedOwnRecord({cert, sign}, desktop, asked,
    {invocation: call.signed.invocation, issuedAtNs: call.signed.issued_at_ns});
  assert.equal(hex(signedOver), message);
  assert.deepEqual(JSON.parse(JSON.stringify(made)), call);

});

test('the page signs a call on the own desktop exactly when the person\'s devices let it be brought', async () => {
  // Each case's verdict is the one allow-list's (`collab_types::persons_own_shell_record_call`).
  const {cert} = parseExact(golden.cases[0].certified);
  const {cases} = golden.signing.own_record;
  assert.ok(cases.some(({signs}) => signs) && cases.some(({signs}) => !signs), 'both kinds are asked');
  for (const {what, desktop, asked, signs} of cases) {
    let signedOver = null;
    const sign = async digest => { signedOver = digest; return new Uint8Array(64).fill(4); };
    if (signs) {
      await signedOwnRecord({cert, sign}, desktop, asked);
      assert.notEqual(signedOver, null, what);
    } else {
      await assert.rejects(() => signedOwnRecord({cert, sign}, desktop, asked), /signs only/, what);
      assert.equal(signedOver, null, `${what}: nothing was signed`);
    }
  }
});

test('the page never says what the entry page says', () => {
  // `data-entry` is the entry page's word for how it took the browser in
  // (`idle`, `refused`, `failed`), and the app's web view reads it to know it
  // is still at the entry. The page the server renders is past the entry: it
  // sets it never, so a view that is held on an app's page cannot read its
  // own page as an entry it has not left.
  const script = readFileSync(new URL('./page.mjs', import.meta.url), 'utf8');
  assert.ok(!/dataset\.entry\b/.test(script), 'the page sets no data-entry');
  assert.ok(!/data-entry/.test(script), 'the page names no data-entry');
});

// ---- The person's notifications, while the page is not in front ----

/** The browser's own notifications, as the page raises and closes them. */
class Raised {
  static all = [];
  static permission = 'granted';
  constructor(title, options) {
    this.title = title;
    this.options = options;
    this.closed = false;
    Raised.all.push(this);
  }
  close() {
    this.closed = true;
    this.onclose?.();
  }
}

/** A page's notifications, with the page in front until `hide()`. */
function notices() {
  Raised.all = [];
  Raised.permission = 'granted';
  const page = {hidden: false, focused: 0, answered: []};
  const shown = browserNotices({
    hidden: () => page.hidden,
    Notification: Raised,
    answer: id => page.answered.push(id),
    focus: () => {
      page.focused += 1;
      page.hidden = false;
    },
  });
  return {page, shown, raised: () => Raised.all.filter(notification => !notification.closed)};
}

const notice = (id, title, extra = {}) => ({
  id, app_name: 'Mail', title, body: '', urgency: 0, ...extra,
});

test('a notice is a browser notification only while the page is not in front', () => {
  const {page, shown, raised} = notices();
  const told = notice('7f', 'A message from Ada', {body: 'Lunch?', urgency: 2});
  // A page in front shows its own view: nothing is raised over it.
  shown.follow([told]);
  assert.deepEqual(raised(), []);

  page.hidden = true;
  shown.visibilityChanged();
  const [notification] = raised();
  assert.equal(notification.title, 'A message from Ada');
  assert.equal(notification.options.body, 'Lunch?');
  assert.equal(notification.options.tag, '7f', 'one per notice, however many pages raise it');
  assert.equal(notification.options.requireInteraction, true, 'an error stays until it is read');

  // The same set again raises nothing more.
  shown.follow([told]);
  assert.equal(raised().length, 1);

  // Back in front, the page's own view is what shows it.
  page.hidden = false;
  shown.visibilityChanged();
  assert.deepEqual(raised(), []);
  assert.deepEqual(page.answered, [], 'nobody dismissed it');
});

test('what the person dismisses in the browser answers it in the record', () => {
  const {page, shown, raised} = notices();
  page.hidden = true;
  shown.follow([notice('7f', 'A message from Ada')]);

  // The browser's own × is the person dismissing it: the record takes it off every device.
  const [notification] = raised();
  notification.closed = true;
  notification.onclose();
  assert.deepEqual(page.answered, ['7f']);
  assert.deepEqual(raised(), []);

  // The record shows it for another moment, while the answer is on its way: it stays dismissed.
  shown.follow([notice('7f', 'A message from Ada')]);
  assert.deepEqual(raised(), []);
  assert.deepEqual(page.answered, ['7f']);
});

test('a notice clicked brings the page in front and is answered', () => {
  const {page, shown, raised} = notices();
  page.hidden = true;
  shown.follow([notice('7f', 'A message from Ada'), notice('80', 'A reply', {urgency: 1})]);
  assert.equal(raised().length, 2);

  raised().find(notification => notification.options.tag === '80').onclick();
  assert.equal(page.focused, 1, 'the page comes forward');
  assert.deepEqual(page.answered, ['80'], 'and the notice leaves every device');
  assert.deepEqual(raised().map(notification => notification.options.tag), ['7f']);

  // The page is in front now: the rest goes too, without being answered.
  shown.visibilityChanged();
  assert.deepEqual(raised(), []);
  assert.deepEqual(page.answered, ['80']);
});

test('a notice that leaves the record is taken away without an answer', () => {
  const {page, shown, raised} = notices();
  page.hidden = true;
  shown.follow([notice('7f', 'A message from Ada'), notice('80', 'A reply')]);
  assert.equal(raised().length, 2);

  // Answered on another device of the person's, or run out: it is no longer shown.
  shown.follow([notice('80', 'A reply')]);
  assert.deepEqual(raised().map(notification => notification.options.tag), ['80']);
  assert.deepEqual(page.answered, [], 'the person here did not answer it');

  // The record reaches nothing here any more (the session ended).
  shown.follow([]);
  assert.deepEqual(raised(), []);
  assert.deepEqual(page.answered, []);
});

test('nothing is raised until the person lets the browser show them', () => {
  const {page, shown, raised} = notices();
  Raised.permission = 'default';
  page.hidden = true;
  shown.follow([notice('7f', 'A message from Ada')]);
  assert.deepEqual(raised(), [], 'a browser that was not let shows none');

  // They let it from a press of theirs: what the record holds is raised from then on.
  Raised.permission = 'granted';
  shown.visibilityChanged();
  assert.deepEqual(raised().map(notification => notification.options.tag), ['7f']);
});

test('every page refusal and connection failure yields concise copy, at most two actions, and technical details', () => {
  const address = {workspace: '9cd7d390-16b9-425a-bcf5-d2077dbfa9b9', app: 'chat', show: null};
  const link = {origin: 'https://link-eu1.tilo.sh:4443'};

  const unavail = describePageProblem('server_refusal', {
    refusal: {unavailable: 'sandbox failed to start'},
    address,
    link,
  });
  assert.equal(unavail.heading, 'Couldn’t open Chat');
  assert.doesNotMatch(unavail.body, /sandbox failed to start/, 'internal server details stay inside Technical details');
  assert.ok(unavail.actions.length <= 2);
  assert.ok(unavail.actions.some(a => a.action === 'retry'));
  assert.ok(unavail.actions.some(a => a.action === 'browser_peer' && a.href === `/#/w/${address.workspace}/so.tilo.chat`));
  assert.match(unavail.details, /reason: unavailable/);
  assert.match(unavail.details, /server: sandbox failed to start/);

  const notMember = describePageProblem('not_member', {address, link, triedDevices: 2});
  assert.match(notMember.heading, /access/i);
  assert.equal(notMember.actions.length, 1);
  assert.equal(notMember.actions[0].href, '/');
  assert.match(notMember.details, /devices tried: 2/);

  const conn = describePageProblem('connection_failed', {
    address,
    link,
    error: new Error('WebTransport handshake timed out'),
    triedDevices: 1,
  });
  assert.doesNotMatch(conn.body, /WebTransport handshake timed out/, 'raw JS errors stay inside Technical details');
  assert.match(conn.details, /WebTransport handshake timed out/);
  assert.ok(conn.actions.length <= 2);
  assert.ok(conn.actions.some(a => a.action === 'retry'));

  const signedOut = describePageProblem('not_signed_in', {address, link});
  assert.equal(signedOut.actions.length, 1);
  assert.ok(signedOut.actions.some(a => a.label === 'Sign in' && a.href === '/'));

  for (const refusal of ['stored_copy', 'elsewhere', 'no_such_app']) {
    const info = describePageProblem('server_refusal', {refusal, address, link});
    assert.ok(info.heading.length > 0 && info.body.length > 0 && info.actions.length > 0, refusal);
    assert.ok(info.actions.length <= 2, `${refusal} must offer at most two actions`);
    assert.ok(!info.actions.some(a => a.label === 'Open in browser'), `${refusal} must not say Open in browser`);
  }

  assert.equal(
    browserPeerUrl({workspace: 'w1', app: '', show: null}),
    '/#/w/w1',
  );
  assert.equal(
    browserPeerUrl({workspace: 'w1', app: 'assistant', show: 'thread-7'}, {base: '/open/'}),
    '/open/#/w/w1/so.tilo.assistant/-/thread-7',
  );

  const stored = describePageProblem('server_refusal', {refusal: 'stored_copy', address, link});
  assert.equal(stored.actions[0].label, 'Open on this device');
  assert.equal(stored.actions[0].primary, true);
  assert.equal(stored.actions[0].action, 'browser_peer');
  assert.equal(stored.actions[0].href, `/#/w/${address.workspace}/so.tilo.chat`);

  const noWt = describePageProblem('no_webtransport', {address, link});
  assert.equal(noWt.actions[0].label, 'Open on this device');
  assert.equal(noWt.actions[0].primary, true);
  assert.equal(noWt.actions[0].action, 'browser_peer');
  assert.equal(noWt.actions[0].href, `/#/w/${address.workspace}/so.tilo.chat`);

  const noApp = describePageProblem('server_refusal', {refusal: 'no_such_app', address: {...address, app: 'desktop'}, link});
  assert.equal(noApp.heading, 'This workspace isn’t on this server');
  assert.equal(noApp.actions[0].label, 'Open on this device');
  assert.equal(noApp.actions[0].href, `/#/w/${address.workspace}`);

  const storeErr = describePageProblem('device_store_failed', {address, link, error: new Error('the site answered 500')});
  assert.match(storeErr.heading, /sign-in key/);
  assert.doesNotMatch(storeErr.body, /the site answered 500/);
  assert.match(storeErr.details, /the site answered 500/);
  assert.ok(storeErr.actions.length <= 2);
  assert.ok(storeErr.actions.some(a => a.action === 'retry'));
  assert.ok(storeErr.actions.some(a => a.action === 'browser_peer' && a.href === `/#/w/${address.workspace}/so.tilo.chat`));
});

test('a page in no call answers every step but a join itself, so no live peer opens for it', () => {
  for (const op of ['watch', 'status', 'set_muted', 'show', 'leave']) {
    assert.deepEqual(
      answeredInNoCall({request_id: 3, command: {command: {op}}}),
      {request_id: 3, answer: {refused: 'this page carries no call'}},
      op,
    );
  }
  assert.equal(answeredInNoCall({request_id: 4, command: {command: {op: 'join', channel_id: 'standup'}}}), null);
});

test('a call the page keeps past its session is muted and shows nothing, each asked on its own', async () => {
  const asked = [];
  const call = {
    setMuted: muted => { asked.push(['muted', muted]); throw new Error('no microphone'); },
    setVideo: (source, on) => { asked.push([source, on]); return Promise.resolve(); },
  };
  const warned = console.warn;
  console.warn = () => {};
  try {
    await quietCall(call);
    await quietCall(null);
  } finally {
    console.warn = warned;
  }
  assert.deepEqual(asked, [['muted', true], ['camera', false], ['screen', false]]);
});
