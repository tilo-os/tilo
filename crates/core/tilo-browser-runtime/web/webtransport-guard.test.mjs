import assert from 'node:assert/strict';
import {test} from 'node:test';
import {installWebTransportGuard} from './webtransport-guard.mjs';

const URL_S = 'https://server.example:8443/session';
const URL_OTHER_PORT = 'https://server.example:9443/session';
const flush = () => new Promise(r => setImmediate(r));

function harness(options = {}) {
  let current = 1_000_000, nextTimer = 0;
  const timers = new Map(), created = [], listeners = new Map();
  class FakeWebTransport {
    constructor(url, init) {
      this.url = url; this.init = init; this.closedCalls = [];
      this.ready = new Promise((res, rej) => { this._resolveReady = res; this._rejectReady = rej; });
      this.closed = new Promise((res, rej) => { this._resolveClosed = res; this._rejectClosed = rej; });
      this.ready.catch(() => {}); this.closed.catch(() => {}); created.push(this);
    }
    close(info) { this.closedCalls.push(info ?? null); }
  }
  const scope = {
    WebTransport: FakeWebTransport,
    addEventListener: (t, fn) => (listeners.get(t) ?? listeners.set(t, new Set()).get(t)).add(fn),
    removeEventListener: (t, fn) => listeners.get(t)?.delete(fn),
    dispatch: (t, ev) => { for (const fn of [...(listeners.get(t) ?? [])]) fn(ev); },
  };
  const advance = ms => {
    const end = current + ms;
    for (;;) {
      const due = [...timers].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!due) break;
      timers.delete(due[0]); current = due[1].at; due[1].callback();
    }
    current = end;
  };
  const guard = installWebTransportGuard({
    scope, now: () => current, random: () => 0.5,
    setTimer: (callback, ms) => { const id = ++nextTimer; timers.set(id, {at: current + ms, callback}); return id; },
    clearTimer: id => timers.delete(id), ...options,
  });
  return {scope, guard, created, FakeWebTransport, advance};
}

test('closes on ready rejection, mid-flight drop, and handshake timeout without double-close', async () => {
  const {scope, guard, created, FakeWebTransport, advance} = harness({handshakeTimeoutMs: 5_000, backoff: {firstMs: 0, factor: 1, capMs: 0, jitter: 0}});
  const t1 = Reflect.construct(scope.WebTransport, [URL_S]);
  assert.ok(t1 instanceof FakeWebTransport);
  t1._rejectReady(new Error('QUIC handshake failed')); await flush();
  assert.deepEqual([created[0].closedCalls.length, guard.activeCount()], [1, 0]);
  const t2 = new scope.WebTransport(URL_S);
  t2._resolveReady(); await flush(); t2._rejectClosed(new Error('authenticated device was revoked')); await flush();
  assert.deepEqual([created[1].closedCalls.length, guard.stats(URL_S).failures], [1, 2]);
  const t3 = new scope.WebTransport(URL_S);
  advance(5_000); assert.equal(created[2].closedCalls.length, 1);
  t3._rejectReady(new Error('aborted')); await flush(); assert.equal(created[2].closedCalls.length, 1);
  guard.uninstall();
});

test('clean short-lived client or server close never trips backoff', async () => {
  const {scope, guard, created} = harness({backoff: {firstMs: 1000, factor: 2, capMs: 60_000, jitter: 0}});
  const t1 = new scope.WebTransport(URL_S);
  t1._resolveReady(); await flush();
  t1.close();
  t1._resolveClosed({closeCode: 0}); await flush();
  assert.equal(guard.stats(URL_S).failures, 0);
  // Server-initiated clean close (closeCode: 0) right after certification also does not trip backoff.
  const t2 = new scope.WebTransport(URL_S);
  t2._resolveReady(); await flush();
  t2._resolveClosed({closeCode: 0}); await flush();
  assert.equal(guard.stats(URL_S).failures, 0);
  assert.equal(created.length, 2);
  guard.uninstall();
});

test('backoff, circuit breaker, haltOrigin/allowOrigin across ports, socket cap, and pagehide cleanup', async () => {
  const {scope, guard, created, advance} = harness({breakerThreshold: 3, breakerCooldownMs: 30_000, maxActive: 2, backoff: {firstMs: 1000, factor: 2, capMs: 60_000, jitter: 0}});
  new scope.WebTransport(URL_S)._rejectReady(new Error('down')); await flush();
  await assert.rejects(new scope.WebTransport(URL_S).ready, {code: 'transport-backoff'});
  advance(1000); new scope.WebTransport(URL_S)._rejectReady(new Error('down')); await flush();
  advance(1999); await assert.rejects(new scope.WebTransport(URL_S).ready, {code: 'transport-backoff'});
  advance(1); new scope.WebTransport(URL_S)._rejectReady(new Error('down')); await flush();
  assert.equal(guard.stats(URL_S).trips, 1);
  advance(15_000); await assert.rejects(new scope.WebTransport(URL_S).ready, {code: 'transport-circuit-open'});
  assert.equal(created.length, 3);
  advance(15_000); const ok = new scope.WebTransport(URL_S); ok._resolveReady(); await flush(); advance(2_500);
  assert.deepEqual([guard.stats(URL_S).failures, guard.haltOrigin(URL_S)], [0, 1]);
  scope.dispatch('online');
  await assert.rejects(new scope.WebTransport(URL_S).ready, {code: 'device-revoked'});
  // Lifting guard via another port on the same hostname unhalts and clears backoff.
  guard.allowOrigin(URL_OTHER_PORT);
  new scope.WebTransport(URL_S).close();
  const a = new scope.WebTransport('https://a.example:8443/s'), b = new scope.WebTransport('https://b.example:8443/s');
  await assert.rejects(new scope.WebTransport('https://c.example:8443/s').ready, {code: 'transport-limit'});
  scope.dispatch('beforeunload', {defaultPrevented: false});
  assert.deepEqual([guard.activeCount(), a.closedCalls.length, b.closedCalls.length], [2, 0, 0]);
  scope.dispatch('pagehide', {persisted: true}); assert.equal(guard.activeCount(), 2);
  scope.dispatch('pagehide', {persisted: false});
  assert.deepEqual([guard.activeCount(), a.closedCalls.length, b.closedCalls.length], [0, 1, 1]);
  scope.dispatch('pagehide', {persisted: false});
  guard.uninstall();
  assert.deepEqual([guard.activeCount(), a.closedCalls.length, b.closedCalls.length], [0, 1, 1]);
});
