/**
 * Getting in again after a host did not let the page in yet: the one
 * reconnect screen of the entry page, for every reason it waits.
 *
 * - `unreachable`: the host does not answer (restarting, or the network
 *   between);
 * - `refused`: the host turned this browser away at its entry, and the page
 *   comes again as a new device of the person (`workspaces.mjs`);
 * - `offline`: the browser itself is offline;
 * - `busy`: the host has no workspace for the page now.
 *
 * Between tries the page waits with exponential backoff and jitter
 * (`backoffDelay`), paused while the tab is hidden or the browser offline
 * and resumed when it is back. "Try now" skips only the page's backoff,
 * never a wait the host asked for. "Stop retrying" or Escape leaves the
 * next try to the person, even if the network comes back. The screen
 * says what happened in plain words, counts down to the next try and keeps
 * the technical details (`reconnectDetails`, never a token, key or
 * certificate) folded below, to copy.
 */
import {localized} from './arrival.mjs';
import {deviceRemoved, permanentRefusal} from './session-refusal.mjs';

/** The first wait, the factor each next one grows by, the longest wait and
 * the share of a wait that is random either way. */
export const BACKOFF = {firstMs: 2000, factor: 2, capMs: 5 * 60 * 1000, jitter: 0.2};

/** `start`, `factor`, `capMs` and `jitter` of a wait series, shaped like
 * [`BACKOFF`]. */
const shape = start => ({
  firstMs: start.firstMs, factor: start.factor, capMs: start.capMs, jitter: start.jitter ?? BACKOFF.jitter,
});

/** How long to wait before try `attempt` (0 for the first wait): exponential
 * from `start.firstMs` (by default [`BACKOFF`]), ±`jitter`, never past
 * `capMs`. The wait is random so a workspace full of pages that lost one host do
 * not all come back in the same tick. */
export function backoffDelay(attempt, random = Math.random, start = BACKOFF) {
  const {firstMs, factor, capMs, jitter} = shape(start);
  const steps = Math.max(0, Math.floor(attempt));
  const base = Math.min(capMs, firstMs * factor ** steps);
  const jittered = base * (1 + jitter * (2 * random() - 1));
  return Math.round(Math.min(capMs, jittered));
}

/** Why the page waits, from the last `error` and whether the browser is
 * `online`: `offline`, `refused`, `busy` or `unreachable`. */
export function reconnectReason(error, {online = true} = {}) {
  if (deviceRemoved(error)) return 'device-revoked';
  if (online === false) return 'offline';
  if (error?.code === 'refused') return 'refused';
  if (['full', 'too-many'].includes(error?.code) || error?.status === 429) return 'busy';
  return 'unreachable';
}

/** Long hex or base64url runs (keys, tokens, certificates, signatures) and
 * secret link parameters, as they could appear in an error's words. */
const SECRETS = [
  /([?&#](?:invite|token|ticket|pair|install|link|key|secret|wait-list-confirm|wait-list-remove)=)[^&\s"']+/gi,
  /\b[0-9a-f]{32,}\b/gi,
  /[A-Za-z0-9_-]{32,}={0,2}/g,
];

/** `text` with anything that could be a secret replaced by `[redacted]`. */
export function redact(text) {
  let out = String(text ?? '').replace(/(https?:\/\/)[^/\s?#]*@/gi, '$1[redacted]@');
  out = out.replace(SECRETS[0], '$1[redacted]');
  for (const pattern of SECRETS.slice(1)) out = out.replace(pattern, '[redacted]');
  return out;
}

/** An error in one line: its name and words, and the codes the host gave. */
export function describeError(error) {
  if (error == null) return 'none';
  const parts = [`${error.name ?? 'Error'}: ${error.message ?? String(error)}`];
  if (error.code) parts.push(`code ${error.code}`);
  if (error.status) parts.push(`HTTP ${error.status}`);
  if (error.retryAfter) parts.push(`retry after ${error.retryAfter} s`);
  if (error.reason && error.reason !== error.message) parts.push(`host said: ${error.reason}`);
  if (error.phase) parts.push(`session ${error.phase}${error.connected ? ', connected' : ''}`);
  if (error.sessionError) parts.push(`session said: ${error.sessionError}${error.sessionErrorCode ? ` (${error.sessionErrorCode})` : ''}`);
  return redact(parts.join(' · '));
}

/** The host's address as a screen names it: `host[:port]`, no scheme. */
export function hostName(origin) {
  try { return new URL(origin).host; } catch { return null; }
}

/** Whether `origin` is a machine's own address (an IP address, `localhost`
 * or a local network name) rather than a public name: only such a host can
 * serve a certificate this browser was never told to trust. */
export function localHost(origin) {
  let host;
  try { host = new URL(origin).hostname; } catch { return false; }
  return /^\[?[0-9a-f:.]+\]?$/i.test(host) && /[.:]/.test(host)
    || host === 'localhost' || /\.(localhost|local|lan|internal|home\.arpa)$/i.test(host);
}

/** The origin of `url` alone (no path, no query, no fragment), or `unknown`. */
function originOnly(url) {
  try { return new URL(url).origin; } catch { return 'unknown'; }
}

/**
 * The technical details of the wait, as text to read or copy: the last
 * error, how many tries failed since when, the host's origin and the page's
 * build. Never a token, key or certificate.
 */
export function reconnectDetails({reason, error, attempt, since, origin, build}) {
  return [
    `Reason: ${reason}`,
    `Last error: ${describeError(error)}`,
    `Failed tries: ${attempt + 1}`,
    `Failing since: ${since ? new Date(since).toISOString() : 'unknown'}`,
    `Host: ${originOnly(origin)}`,
    `Page build: ${redact(build ?? 'unknown')}`,
  ].join('\n');
}

/** `ms` as the countdown says it: seconds under a minute, else minutes and
 * seconds. */
export function countdownText(ms) {
  const seconds = Math.max(0, Math.ceil(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const rest = seconds % 60;
  return rest ? `${Math.floor(seconds / 60)} min ${String(rest).padStart(2, '0')} s` : `${seconds / 60} min`;
}

/**
 * The reconnect wait, driving `view` (`{show(state), hide()}`). `wait(...)`
 * resolves once the page should try again: after the backoff, on
 * "Try now" (`tryNow()`), when the browser comes back online, or when the
 * tab is shown again after its time passed. While the page tries, the view
 * says so (`trying`); `done()` hides it once the page got in.
 */
export function createReconnect({view, window = globalThis, document = globalThis.document, now = () => Date.now(),
  schedule = (run, ms) => setTimeout(run, ms), cancel = clearTimeout, random = Math.random} = {}) {
  let current = null;
  const online = () => window?.navigator?.onLine !== false;
  const hidden = () => document?.visibilityState === 'hidden';
  const render = () => {
    if (!current) return;
    const waiting = current.trying ? 'trying' : current.stopped ? 'stopped' : !online() ? 'offline' : 'counting';
    view.show({...current.info, reason: online() ? current.info.reason : 'offline', waiting,
      stopped: current.stopped, held: now() < current.earliest, remainingMs: Math.max(0, current.deadline - now())});
  };
  const clear = () => {
    if (!current) return;
    cancel(current.timer);
    current.detach();
    current = null;
  };
  const tick = (immediate = false) => {
    if (!current || current.trying) return;
    cancel(current.timer);
    // Paused: nothing is tried while the tab is hidden or the browser offline.
    if (current.stopped || hidden() || !online()) { render(); return; }
    const remaining = current.deadline - now();
    if (remaining <= 0 || (immediate && now() >= current.earliest)) {
      // A foreground setup or consent screen owns the page. A background
      // reload must not discard a wait-list form being filled in.
      if (view.covered?.()) { current.stopped = true; render(); return; }
      current.trying = true;
      current.detach();
      render();
      current.resolve();
      return;
    }
    render();
    current.timer = schedule(tick, Math.min(1000, remaining % 1000 || 1000));
  };
  const onOnline = () => tick(true);
  const onOffline = () => tick();
  const onVisible = () => { if (!hidden()) tick(); };
  window?.addEventListener?.('online', onOnline);
  window?.addEventListener?.('offline', onOffline);
  document?.addEventListener?.('visibilitychange', onVisible);
  return {
    /** Wait before try `attempt` (0 for the first wait), the last one having
     * failed with `error`; `retryAfterMs` is the least wait the host asked
     * for. Rejects when `signal` aborts. */
    wait({reason, error, attempt = 0, since = now(), origin, build, retryAfterMs = 0, signal} = {}) {
      // Stopping while a request is in flight prevents any *further*
      // automatic attempts. It cannot take back a request already sent.
      // Setup and the wait list can outlive an attempt. A press there
      // authorizes one try, even if its answer changes the reason to wait.
      const stopped = current?.stopped || view.manual?.() || false;
      clear();
      // Never wait or retry after a deliberate revocation or permanent refusal.
      if (permanentRefusal(error) || ['device-revoked', 'device_revoked', 'workspace-deleted'].includes(reason)) {
        current = null;
        view.hide();
        return Promise.reject(error ?? Object.assign(new Error('This device was removed from your devices.'), {code: reason ?? 'device-revoked'}));
      }
      return new Promise((resolve, reject) => {
        const abort = () => {
          clear();
          view.hide();
          reject(signal.reason);
        };
        const start = now();
        const earliest = start + Math.max(0, retryAfterMs ?? 0);
        current = {info: {reason: reason ?? reconnectReason(error), error, attempt, since, origin, build},
          earliest, deadline: Math.max(start + backoffDelay(attempt, random), earliest), stopped, trying: false,
          resolve, timer: null, detach: () => signal?.removeEventListener('abort', abort)};
        if (signal?.aborted) { abort(); return; }
        signal?.addEventListener('abort', abort, {once: true});
        tick();
      });
    },
    /** Cancel the countdown. Only an explicit resume can start it again. */
    stop() {
      if (!current) return;
      cancel(current.timer);
      current.stopped = true;
      render();
    },
    /** Resume the same wait, without starting another join or changing identity. */
    tryNow() {
      if (!current || current.trying || hidden() || view.covered?.()) return;
      current.stopped = false;
      tick(true);
    },
    /** The page got an answer. Hand the screen to the workspace or its refusal. */
    done() {
      clear();
      view.hide();
    },
    /** Stop listening to the window; the screen stays as it is. */
    dispose() {
      clear();
      view.dispose?.();
      window?.removeEventListener?.('online', onOnline);
      window?.removeEventListener?.('offline', onOffline);
      document?.removeEventListener?.('visibilitychange', onVisible);
    },
  };
}

/** What the screen says for each reason: [heading, heading without the
 * workspace's name, body], each a locale message id and its English. */
const COPY = {
  unreachable: [['arrival-reconnect-unreachable', 'Can’t reach { $workspace }'], ['arrival-reconnect-unreachable-unnamed', 'Can’t reach the workspace'],
    ['arrival-reconnect-unreachable-body', 'It may be restarting. Check your connection or try again later.']],
  refused: [['arrival-reconnect-refused', 'Couldn’t join { $workspace }'], ['arrival-reconnect-refused-unnamed', 'Couldn’t join the workspace'],
    ['arrival-reconnect-refused-body', 'The workspace hasn’t let this browser in.']],
  offline: [['arrival-reconnect-offline', 'You’re offline'], ['arrival-reconnect-offline', 'You’re offline'],
    ['arrival-reconnect-offline-body', 'Check your network connection.']],
  busy: [['arrival-reconnect-busy', '{ $workspace } is busy'], ['arrival-reconnect-busy-unnamed', 'The workspace is busy'],
    ['arrival-reconnect-busy-body', 'The workspace can’t accept another connection yet.']],
};

/**
 * The reconnect screen in `document` (index.html `#arrival-reconnect`),
 * worded from `messages()` (the locale's), naming `workspace()`. Shown
 * while `data-reconnect` is on the root. Only this screen handles Escape
 * while it is in front. A countdown tick never takes focus from a control.
 */
export function domReconnectView({document = globalThis.document, messages = () => new Map(), workspace = () => null,
  onTryNow = () => {}, onStop = () => {}, clipboard = globalThis.navigator?.clipboard} = {}) {
  const $ = id => document.getElementById(id);
  const root = document.documentElement;
  const say = (id, english, args) => localized(messages(), id, english, args);
  const set = (id, text) => { const element = $(id); if (element && element.textContent !== text) element.textContent = text; };
  let details = '';
  let announced = null;
  const panel = $('arrival-reconnect');
  const button = $('arrival-reconnect-now');
  const stop = $('arrival-reconnect-stop');
  const disclosure = $('arrival-reconnect-details');
  const covered = () => panel?.getClientRects?.().length === 0;
  const manual = () => 'firstScreen' in root.dataset || 'front' in root.dataset;
  // Skip can finish setup long after the countdown stopped underneath it.
  // Move focus when the reconnect screen actually takes over, never away
  // from a person typing in the wait list.
  let setup;
  const focusOnReveal = () => {
    if (covered()) return;
    setup?.disconnect();
    if (!('front' in root.dataset)) $('arrival-reconnect-heading')?.focus?.();
  };
  const escape = event => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.repeat || covered()) return;
    if (disclosure?.open) {
      disclosure.open = false;
      $('arrival-reconnect-summary')?.focus();
    } else if (stop && !stop.hidden) onStop();
    else return;
    event.preventDefault();
  };
  const dispose = () => {
    setup?.disconnect();
    document.removeEventListener?.('keydown', escape);
  };
  button?.addEventListener('click', () => { if (!button.disabled && !covered()) onTryNow(); });
  stop?.addEventListener('click', () => { if (!stop.hidden && !covered()) onStop(); });
  $('arrival-reconnect-copy')?.addEventListener('click', async () => {
    const button = $('arrival-reconnect-copy');
    const copyLabel = say('arrival-reconnect-copy', 'Copy details');
    const copiedLabel = say('arrival-reconnect-copied', 'Copied');
    try {
      if (!clipboard?.writeText) throw new Error('Clipboard unavailable');
      await clipboard.writeText(details);
      if (button) {
        button.textContent = copiedLabel;
        setTimeout(() => { if (button.textContent === copiedLabel) button.textContent = copyLabel; }, 3000);
      }
    } catch {
      if (button) button.textContent = say('arrival-reconnect-copy-failed', 'Couldn’t copy. Select the text instead.');
    }
  });
  return {
    covered, manual, dispose,
    show(state) {
      const opening = !('reconnect' in root.dataset);
      const named = workspace();
      const [heading, unnamed, body] = COPY[state.reason] ?? COPY.unreachable;
      const title = named ? say(heading[0], heading[1], {workspace: named}) : say(unnamed[0], unnamed[1]);
      // A host on a machine's own address that never answers may be one
      // whose certificate this browser refuses: waiting does not fix that,
      // and only the browser can say which it is.
      const host = originOnly(state.origin);
      const local = state.reason === 'unreachable' && localHost(host) && host.startsWith('https://') && host !== document.location?.origin;
      const words = local
        ? say('arrival-reconnect-unreachable-local-body', '{ $host } may be restarting, or this browser doesn’t trust its certificate. Open it to check.', {host: hostName(host)})
        : say(body[0], body[1]);
      const opener = $('arrival-reconnect-host');
      if (opener) {
        opener.hidden = !local;
        if (local) {
          opener.href = host;
          opener.textContent = say('entry-failure-open-host', 'Open { $server }', {server: hostName(host)});
        } else opener.removeAttribute?.('href');
      }
      const trying = state.waiting === 'trying';
      const next = state.stopped ? trying
        ? say('arrival-reconnect-finishing', 'This attempt is still running. Automatic retries are off.')
        : manual() ? say('arrival-reconnect-manual', 'Automatic retries are off.')
          : say('arrival-reconnect-stopped', 'Automatic retries are off. You can close this tab.')
        : trying ? say('arrival-reconnect-trying', 'Trying now…')
        : state.waiting === 'offline' ? say('arrival-reconnect-waiting-online', 'Waiting for the network…')
          : say('arrival-reconnect-next', 'Trying again in { $time }', {time: countdownText(state.remainingMs)});
      set('arrival-reconnect-heading', title);
      set('arrival-reconnect-body', words);
      set('arrival-reconnect-next', next);
      // Said to screen readers when the case or the step changes, not on
      // every second of the countdown.
      const said = `${title}. ${words}`;
      const announcement = trying ? next : state.stopped ? `${said} ${next}` : said;
      if (announced !== announcement) {
        announced = announcement;
        set('arrival-reconnect-said', announcement);
      }
      const focused = document.activeElement;
      if (button) {
        button.disabled = trying || (!state.stopped && (state.waiting === 'offline' || Boolean(state.held)));
        button.setAttribute('aria-busy', String(trying));
      }
      if (stop) stop.hidden = Boolean(state.stopped);
      set('arrival-reconnect-stop', say('arrival-reconnect-stop', 'Stop retrying'));
      set('arrival-reconnect-now-label', state.stopped && !trying
        ? manual() ? say('arrival-retry', 'Try again') : say('arrival-reconnect-resume', 'Resume retries')
        : say('arrival-reconnect-try-now', 'Try now'));
      set('arrival-reconnect-summary', say('arrival-reconnect-details', 'Technical details'));
      if (details !== (details = reconnectDetails(state))) {
        set('arrival-reconnect-text', details);
        set('arrival-reconnect-copy', say('arrival-reconnect-copy', 'Copy details'));
      }
      root.dataset.reconnect = state.reason;
      if (opening) {
        document.addEventListener?.('keydown', escape);
        if ('firstScreen' in root.dataset && covered() && document.defaultView?.MutationObserver) {
          setup = new document.defaultView.MutationObserver(focusOnReveal);
          setup.observe(root, {attributeFilter: ['data-first-screen']});
        }
        focusOnReveal();
      } else if ((focused === stop && stop?.hidden) || (focused === button && button?.disabled)
        || (focused === opener && opener?.hidden)) {
        // The action that just disappeared may be far below the heading.
        // Let the browser scroll its replacement into view.
        const nextFocus = !button?.disabled ? button : !stop?.hidden ? stop : $('arrival-reconnect-summary');
        nextFocus?.focus?.();
      }
    },
    hide() {
      dispose();
      if (disclosure) disclosure.open = false;
      delete root.dataset.reconnect;
      announced = null;
    },
  };
}
