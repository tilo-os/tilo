/**
 * Lifecycle guard, exponential backoff and circuit breaker for browser `WebTransport`.
 * Ensures WebKit UDP sockets are explicitly closed on failure, timeout, or page teardown,
 * caps active sockets, and enforces `haltOrigin` revocation blocks with zero socket allocations.
 */
import {backoffDelay} from './reconnect.mjs';

export const TRANSPORT_BACKOFF = Object.freeze({firstMs: 1000, factor: 2, capMs: 60_000, jitter: 0.2});
export const BREAKER_THRESHOLD = 5;
export const BREAKER_COOLDOWN_MS = 30_000;
export const BREAKER_MAX_COOLDOWN_MS = 300_000;
export const HANDSHAKE_TIMEOUT_MS = 20_000;
export const SHORT_LIVED_MS = 2_000;
export const MAX_ACTIVE_TRANSPORTS = 32;

const GUARD_SYMBOL = Symbol.for('tilo.webtransport.guard');

export function transportOrigin(url) {
  try { return new URL(String(url)).origin; } catch { return String(url ?? ''); }
}
const hostnameOf = origin => { try { return new URL(String(origin)).hostname; } catch { return ''; } };
const emptyState = () => ({failures: 0, nextAllowedAt: 0, openUntil: 0, trips: 0, halted: false});
const defineClose = (target, value) => {
  try { Object.defineProperty(target, 'close', {configurable: true, writable: true, value}); } catch {}
};

function rejectedTransport(code, message) {
  const error = Object.assign(new Error(message), {name: 'WebTransportError', code});
  const ready = Promise.reject(error), closed = Promise.reject(error);
  ready.catch(() => {}); closed.catch(() => {});
  return {ready, closed, protocol: '', maxDatagramSize: 0, close() {}};
}

const NOOP_GUARD = Object.freeze({
  activeCount: () => 0, closeOrigin: () => 0, haltOrigin: () => 0,
  allowOrigin: () => {}, resetOrigin: () => {}, closeAll: () => 0,
  stats: () => ({active: 0, ...emptyState()}), uninstall: () => {},
});

export function installWebTransportGuard({
  scope = globalThis, now = () => Date.now(),
  setTimer = (fn, ms) => globalThis.setTimeout(fn, ms),
  clearTimer = h => globalThis.clearTimeout(h),
  random = Math.random, backoff = TRANSPORT_BACKOFF,
  breakerThreshold = BREAKER_THRESHOLD, breakerCooldownMs = BREAKER_COOLDOWN_MS,
  breakerMaxCooldownMs = BREAKER_MAX_COOLDOWN_MS, handshakeTimeoutMs = HANDSHAKE_TIMEOUT_MS,
  shortLivedMs = SHORT_LIVED_MS, maxActive = MAX_ACTIVE_TRANSPORTS,
} = {}) {
  if (!scope || typeof scope.WebTransport !== 'function') return NOOP_GUARD;
  if (scope[GUARD_SYMBOL]) return scope[GUARD_SYMBOL];

  const NativeWebTransport = scope.WebTransport;
  const nativeClose = NativeWebTransport.prototype?.close;
  const active = new Set(), entriesByTransport = new WeakMap(), origins = new Map();

  if (NativeWebTransport.prototype && typeof nativeClose === 'function') {
    defineClose(NativeWebTransport.prototype, function close(info) {
      const tracked = entriesByTransport.get(this);
      if (tracked) { tracked.close(info); return; }
      return info === undefined ? nativeClose.call(this) : nativeClose.call(this, info);
    });
  }

  const originState = key => origins.get(key) ?? origins.set(key, emptyState()).get(key);
  const clearBackoff = s => { s.failures = 0; s.nextAllowedAt = 0; s.openUntil = 0; s.trips = 0; };
  const noteFailure = key => {
    const s = originState(key), t = now();
    s.failures += 1;
    s.nextAllowedAt = Math.max(s.nextAllowedAt, t + backoffDelay(s.failures - 1, random, backoff));
    if (s.failures >= breakerThreshold) {
      s.trips += 1;
      s.openUntil = Math.max(s.openUntil, t + Math.min(breakerMaxCooldownMs, breakerCooldownMs * (2 ** Math.min(s.trips - 1, 4))));
    }
  };
  const noteSuccess = key => { const s = origins.get(key); if (s && !s.halted) clearBackoff(s); };
  const closeMatching = (reason, match = () => true) => {
    let n = 0;
    for (const e of [...active]) if (match(e)) { e.close({closeCode: 0, reason}); n += 1; }
    return n;
  };
  const closeOrigin = o => { const k = transportOrigin(o); return closeMatching('closed', e => e.origin === k); };
  const closeAll = () => closeMatching('page closing');
  const haltOrigin = o => { const k = transportOrigin(o); originState(k).halted = true; return closeOrigin(k); };
  const resetMatching = (o, unhalt) => {
    const k = transportOrigin(o), host = hostnameOf(k);
    for (const [cand, s] of origins) {
      if ((cand === k || (host && hostnameOf(cand) === host)) && (unhalt || !s.halted)) {
        if (unhalt) s.halted = false;
        clearBackoff(s);
      }
    }
  };
  const allowOrigin = o => resetMatching(o, true);
  const resetOrigin = o => resetMatching(o, false);

  function GuardedWebTransport(url, options) {
    const key = transportOrigin(url), state = originState(key), current = now();
    if (state.halted) return rejectedTransport('device-revoked', `WebTransport halted for ${key}: device was revoked`);
    if (current < state.openUntil) return rejectedTransport('transport-circuit-open', `WebTransport circuit open for ${key}`);
    if (current < state.nextAllowedAt) return rejectedTransport('transport-backoff', `WebTransport backoff active for ${key}`);
    if (active.size >= maxActive) {
      closeMatching('stale handshake', e => !e.opened && current - e.createdAt >= handshakeTimeoutMs);
      if (active.size >= maxActive) return rejectedTransport('transport-limit', `WebTransport active socket limit (${maxActive}) reached`);
    }
    let transport;
    try { transport = options === undefined ? new NativeWebTransport(url) : new NativeWebTransport(url, options); }
    catch (err) { noteFailure(key); throw err; }

    let closed = false, closedByClient = false, opened = false, openedAt = 0, failureCounted = false;
    let handshakeTimer = null, stabilityTimer = null;
    const clearH = h => { if (h !== null) clearTimer(h); return null; };
    const markFailureOnce = () => { if (!failureCounted) { failureCounted = true; noteFailure(key); } };
    const rawClose = typeof nativeClose === 'function' ? nativeClose.bind(transport)
      : (typeof transport.close === 'function' ? transport.close.bind(transport) : null);
    const closeOnce = info => {
      if (closed) return;
      closed = true;
      handshakeTimer = clearH(handshakeTimer);
      stabilityTimer = clearH(stabilityTimer);
      active.delete(entry);
      if (rawClose) { try { info !== undefined ? rawClose(info) : rawClose(); } catch {} }
    };
    const clientClose = info => { closedByClient = true; closeOnce(info); };
    const entry = {origin: key, createdAt: current, get opened() { return opened; }, close: clientClose};
    active.add(entry);
    entriesByTransport.set(transport, entry);
    defineClose(transport, clientClose);

    if (handshakeTimeoutMs > 0) {
      handshakeTimer = setTimer(() => {
        handshakeTimer = null;
        if (!opened && !closed) { markFailureOnce(); closeOnce({closeCode: 0, reason: 'handshake timeout'}); }
      }, handshakeTimeoutMs);
    }
    transport.ready?.then?.(() => {
      if (closed) return;
      opened = true; openedAt = now(); handshakeTimer = clearH(handshakeTimer);
      if (shortLivedMs > 0) stabilityTimer = setTimer(() => { stabilityTimer = null; if (!closed) noteSuccess(key); }, shortLivedMs);
      else noteSuccess(key);
    }, () => { if (!closedByClient) markFailureOnce(); closeOnce(); });

    const onClosed = (rejected, info) => {
      const clean = !rejected && (closedByClient || (opened && (info?.closeCode ?? 0) === 0));
      const shortLived = !opened || (now() - openedAt) < shortLivedMs;
      if (!closedByClient && !clean && shortLived) markFailureOnce();
      else if (opened && (!rejected || !shortLived)) noteSuccess(key);
      closeOnce();
    };
    transport.closed?.then?.(info => onClosed(false, info), () => onClosed(true));
    return transport;
  }

  GuardedWebTransport.prototype = NativeWebTransport.prototype;
  Object.setPrototypeOf(GuardedWebTransport, NativeWebTransport);

  const onPageHide = e => { if (!e?.persisted) closeAll(); };
  const onBeforeUnload = () => { closeAll(); };
  const onOnline = () => { for (const [k, s] of origins) if (!s.halted) resetOrigin(k); };
  scope.addEventListener?.('pagehide', onPageHide);
  scope.addEventListener?.('beforeunload', onBeforeUnload);
  scope.addEventListener?.('online', onOnline);

  const guard = {
    activeCount: o => {
      if (o === undefined) return active.size;
      const k = transportOrigin(o);
      let n = 0;
      for (const e of active) if (e.origin === k) n += 1;
      return n;
    },
    closeOrigin, haltOrigin, allowOrigin, resetOrigin, closeAll,
    stats(o) {
      if (o === undefined) return {active: active.size, origins: Object.fromEntries([...origins].map(([k, s]) => [k, {...s}]))};
      const k = transportOrigin(o);
      return {active: guard.activeCount(k), ...(origins.get(k) ?? emptyState())};
    },
    uninstall() {
      closeAll();
      scope.removeEventListener?.('pagehide', onPageHide);
      scope.removeEventListener?.('beforeunload', onBeforeUnload);
      scope.removeEventListener?.('online', onOnline);
      if (NativeWebTransport.prototype && typeof nativeClose === 'function') {
        defineClose(NativeWebTransport.prototype, nativeClose);
      }
      if (scope.WebTransport === GuardedWebTransport) scope.WebTransport = NativeWebTransport;
      delete scope[GUARD_SYMBOL];
    },
  };
  scope.WebTransport = GuardedWebTransport;
  Object.defineProperty(scope, GUARD_SYMBOL, {value: guard, configurable: true});
  return guard;
}

export function webTransportGuard(scope = globalThis) {
  return scope?.[GUARD_SYMBOL] ?? installWebTransportGuard({scope});
}
