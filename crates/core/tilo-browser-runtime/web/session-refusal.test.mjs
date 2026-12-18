import assert from 'node:assert/strict';
import {test} from 'node:test';

import {followRefusal, hostUnreachable, reachedHost, REJOIN_WINDOW_MS, REJOINED, refusalText, rejoinedName, rejoinedRecently, retryUnreachable, UNREACHED} from './session-refusal.mjs';
import {deviceRemoved, permanentRefusal, snapshotRevoked} from './session-refusal.mjs';

/** A peer whose snapshots the test sends; records recover requests. */
function fakePeer({recover = async () => {}} = {}) {
  const listeners = new Set();
  const recovered = [];
  return {
    recovered,
    send: snapshot => { for (const listener of [...listeners]) listener(snapshot); },
    listening: () => listeners.size,
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    getSnapshot: () => ({phase: 'ready'}),
    async recover(request) { recovered.push(request.kind); return recover(request); },
  };
}

function memoryStorage() {
  const map = new Map();
  return {getItem: key => map.get(key) ?? null, setItem: (key, value) => { map.set(key, String(value)); }, removeItem: key => { map.delete(key); }, map};
}

const failed = errorCode => ({phase: 'failed', errorCode});
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

function follow({peer, canRejoin = () => true, storage = memoryStorage(), now = () => 1_000_000}) {
  const seen = {rejoined: [], refused: []};
  const stop = followRefusal({peer, canRejoin, storage, now, displayName: () => 'Brave Otter',
    rejoin: async code => { seen.rejoined.push(code); },
    refuse: async code => { seen.refused.push(code); }});
  return {seen, stop, storage};
}

test('a host that forgot the person, or was set up again, is joined again through its entry, once', async () => {
  for (const code of ['not-admitted', 'host-changed']) {
    const peer = fakePeer();
    const {seen, storage} = follow({peer});
    peer.send(failed(code));
    await settle();
    assert.deepEqual(seen, {rejoined: [code], refused: []});
    assert.deepEqual(JSON.parse(storage.map.get(REJOINED)), {at: 1_000_000, name: 'Brave Otter'});
    assert.equal(rejoinedName({storage, now: 1_000_001}), 'Brave Otter', 'the reloaded page joins under the same name');
    assert.equal(peer.listening(), 0, 'stops following once it acts');
  }
});

test('a page refused again soon after joining again by itself is told, not looped', async () => {
  const storage = memoryStorage();
  storage.setItem(REJOINED, JSON.stringify({at: 1_000_000 - REJOIN_WINDOW_MS + 1}));
  const peer = fakePeer();
  const {seen} = follow({peer, storage});
  peer.send(failed('not-admitted'));
  await settle();
  assert.deepEqual(seen, {rejoined: [], refused: ['not-admitted']});
  assert.ok(rejoinedRecently({storage, now: 1_000_000}));
  assert.ok(!rejoinedRecently({storage, now: 1_000_000 + REJOIN_WINDOW_MS}));
  assert.equal(rejoinedName({storage, now: 1_000_000}), null);
});

test('a page with no entry to come back through, and a revoked device, are told what happened', async () => {
  const peer = fakePeer();
  const {seen} = follow({peer, canRejoin: () => false});
  peer.send(failed('not-admitted'));
  await settle();
  assert.deepEqual(seen, {rejoined: [], refused: ['not-admitted']});
  const revoked = fakePeer();
  const told = follow({peer: revoked});
  revoked.send(failed('device-revoked'));
  await settle();
  assert.deepEqual(told.seen, {rejoined: [], refused: ['device-revoked']});
});

test('a workspace its owner deleted is said, and never joined again', async () => {
  const peer = fakePeer();
  const {seen} = follow({peer, canRejoin: () => true});
  peer.send(failed('workspace-deleted'));
  await settle();
  assert.deepEqual(seen, {rejoined: [], refused: ['workspace-deleted']});
  assert.match(refusalText('workspace-deleted', 'Acme'), /^Acme was deleted by its owner/);
});

test('a certificate the host did not take is issued again once, then said', async () => {
  const peer = fakePeer();
  const {seen} = follow({peer});
  peer.send(failed('certificate-rejected'));
  await settle();
  assert.deepEqual(peer.recovered, ['reauthenticate']);
  assert.deepEqual(seen, {rejoined: [], refused: []});
  peer.send(failed('certificate-rejected'));
  await settle();
  assert.deepEqual(peer.recovered, ['reauthenticate']);
  assert.deepEqual(seen.refused, ['certificate-rejected']);
  const failing = fakePeer({recover: async () => { throw new Error('locked'); }});
  const again = follow({peer: failing});
  failing.send(failed('certificate-rejected'));
  await settle();
  // Certifying again did not work: the browser is not connected, and the person is told so,
  // not that the workspace turned them away.
  assert.deepEqual(again.seen.refused, ['not-connected']);
  assert.equal(failing.listening(), 0, 'stops following once it told');
  assert.equal(refusalText('not-connected', 'Acme'),
    'This browser isn’t connected to Acme anymore. Reload the page to connect again.');
  assert.doesNotMatch(refusalText('not-connected'), /certificate|session|peer/i);
});

test('reachability and other failures are left to the session', async () => {
  const peer = fakePeer();
  const {seen} = follow({peer});
  for (const snapshot of [failed('transport-unavailable'), {phase: 'incomplete', errorCode: 'not-admitted'}, {phase: 'ready'}]) {
    peer.send(snapshot);
  }
  await settle();
  assert.deepEqual(seen, {rejoined: [], refused: []});
  assert.equal(peer.listening(), 1);
});

test('what the person is told names the workspace and never asks them to certify anything', () => {
  for (const code of ['not-admitted', 'host-changed', 'device-revoked', 'certificate-rejected']) {
    const text = refusalText(code, 'Lounge');
    assert.match(text, /Lounge/);
    assert.doesNotMatch(text, /certif/i);
  }
  assert.match(refusalText('device-revoked'), /removed from your devices/);
});

test('a host that does not answer before the page got in counts its tries across reloads, without end', () => {
  const storage = memoryStorage();
  const tries = Array.from({length: 12}, (_, index) => retryUnreachable({storage, now: 10 + index * 60_000}));
  assert.deepEqual(tries.map(t => t.attempt), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], 'it never gives up');
  assert.ok(tries.every(t => t.since === 10), 'failing since the first');
  assert.deepEqual(retryUnreachable({storage, now: 11 * 60_000 + 10 + 10 * 60 * 1000}), {attempt: 0, since: 11 * 60_000 + 10 + 10 * 60 * 1000},
    'a try long after the last starts over');
  reachedHost({storage});
  assert.equal(storage.getItem(UNREACHED), null, 'getting in starts them over');
});

test('only a host not answering at all is unreachable, never its refusal', () => {
  assert.ok(hostUnreachable(new TypeError('Failed to fetch')));
  assert.ok(hostUnreachable(new Error('fetch failed')));
  assert.ok(hostUnreachable(new TypeError('NetworkError when attempting to fetch resource.')));
  assert.ok(hostUnreachable(Object.assign(new Error('join: HTTP 503'), {name: 'HostAdmissionError', code: 'unavailable'})));
  // A session that never got through to its host (`hostUnreached` in peer.mjs).
  assert.ok(hostUnreachable(Object.assign(new Error('connection refused or lost before https://h answered'), {code: 'unanswered'})));
  assert.ok(!hostUnreachable(Object.assign(new Error('needs an invitation'), {name: 'HostAdmissionError', code: 'invitation-only'})));
  assert.ok(!hostUnreachable(Object.assign(new Error('refused'), {name: 'AdmissionError', code: 'refused'})));
  for (const [name, code] of [['HostAdmissionError', 'invitation-only'], ['HostAdmissionError', 'refused'],
    ['AdmissionError', 'no-access'], ['DeviceRefusal', 'refused'], ['Error', 'device-revoked']]) {
    assert.equal(hostUnreachable(Object.assign(new Error('Failed to fetch'), {name, code})), false, code);
  }
  assert.ok(!hostUnreachable(null));
});

test('a browser removed from its person’s devices is known by its session’s code, never by an error’s words', () => {
  // What a session that stopped for it before the page got in rejects with (`whenReady` in peer.mjs).
  const removed = Object.assign(new Error('This device was removed from your devices.'), {code: 'device-revoked'});
  assert.ok(deviceRemoved(removed));
  assert.ok(!deviceRemoved(Object.assign(new Error('connection refused or lost before https://h answered'), {code: 'unanswered'})));
  assert.ok(!deviceRemoved(new Error('This device was removed from your devices.')), 'its code says it, never its words');
  assert.ok(!deviceRemoved(null));
  assert.equal(refusalText('device-revoked', 'Lounge'), 'This browser was removed from your devices, so it can’t open Lounge anymore.');
});

test('revocation is detected from underscore code, protocol violation text, snapshots, and permanentRefusal', () => {
  assert.ok(deviceRemoved(Object.assign(new Error('revoked'), {code: 'device_revoked'})));
  assert.ok(deviceRemoved(new Error('peer protocol violation: authenticated device was revoked')));
  assert.ok(permanentRefusal(Object.assign(new Error('revoked'), {code: 'device-revoked'})));
  assert.ok(!permanentRefusal(new Error('network blip')));
  assert.ok(snapshotRevoked({phase: 'incomplete', error: 'peer protocol violation: authenticated device was revoked'}));
  assert.ok(snapshotRevoked({phase: 'admitting', entry: {outcome: 'refused', code: 'device_revoked'}}));
  assert.ok(!snapshotRevoked({phase: 'incomplete', error: 'connection reset'}));
  const peer = fakePeer();
  const {seen, stop} = follow({peer});
  peer.send({phase: 'incomplete', error: 'peer protocol violation: authenticated device was revoked', errorCode: 'transport-ended'});
  assert.deepEqual(seen.refused, ['device-revoked']);
  assert.equal(peer.recovered.length, 0);
  stop();
});
