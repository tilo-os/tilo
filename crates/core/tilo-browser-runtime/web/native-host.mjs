// A native app that holds this page as its person's device (`TiloLive`, `EngineScript.swift`).
//
// Tilo's page in a system web view is a device of its person: its key, its session with the
// workspace's server, the documents it keeps in step. A native app around it draws views of its own
// and asks Tilo through the page. What its own code may ask as this device is handed to it here:
// once, and to nobody else. The page puts no handle on its session on a global, and it does not
// start to for a native host.
//
// A native app says it is there before any of the page's code runs: its document-start script
// defines `globalThis.tiloNativeHost` with a function `device`, and with `name` where it names
// its device itself (`deviceLabel` in `pairing.mjs`). A browser has none, so in a browser nothing
// is handed to anyone and the entry hands off to the server-rendered `/w/<workspace>` page as
// usual.
import {followRefusal, snapshotRevoked} from './session-refusal.mjs';
import {ACTION_TIMEOUT_MS, analysisFull, analysisTarget, settledAction, snapshotField} from './native-actions.mjs';
import {nativeAgentAction} from './native-agents.mjs';
import {nativeChatAction, nativeChatRows} from './native-chat.mjs';
import {nativeTaskAction} from './native-tasks.mjs';

// Only the private device entry may start these calls. A mounted document cannot supply a
// request to cancel, nor can it opt in through the page's general invokeAction entry.
const snapshotReasons = new Map([
  ['Review the model and destination again.', 'route_changed'],
  ['Review the sources again.', 'sources_changed'],
  ['The selected model cannot read images. Remove the image or choose a model with vision.', 'vision_unavailable'],
  ['Review the image again. It must be a valid JPEG within the image limits.', 'invalid_image'],
  ['The assistant has too little budget left for this assessment.', 'budget'],
  ['The assessment was cancelled.', 'cancelled'],
  ['The model could not ground its assessment in the reviewed sources.', 'invalid_response'],
  ['The model did not return a valid assessment.', 'invalid_response'],
]);
const snapshotCodes = new Set(['refused', 'unavailable', 'remote_actions_unavailable', 'unknown_action',
  'not_permitted', 'signature_required', 'key_revoked', 'stale_revision', 'invalid_request', 'invalid_arguments',
  'unanswered', ...snapshotReasons.values()]);

// Refusals can arrive as an immediate rejection or a later failed update. Only fixed codes
// cross into Swift. A provider's diagnostics (including details and cancellation text) may
// quote any part of the evidence or the answer.
function snapshotError(error) {
  const reason = typeof error?.message === 'string'
    ? error.message.replace(/^(?:remote actions are unavailable|invalid request|refused): /, '') : '';
  const code = snapshotReasons.get(reason) ?? (snapshotCodes.has(error?.code) ? error.code : 'unavailable');
  return Object.assign(new Error('The private assessment was not completed.'), {code});
}

async function snapshotAction(peer, entry, target, argument, options) {
  const action = target.address?.action;
  const field = snapshotField(target);
  const signal = options?.signal;
  const retired = entry?.actions.retired;
  if (!retired || field === undefined ||
      !(signal instanceof AbortSignal) || Object.keys(options).some(key => key !== 'signal')) {
    throw snapshotError({code: 'unknown_action'});
  }
  const keys = Object.keys(argument ?? {});
  if (field ? keys.length !== 1 || keys[0] !== field || typeof argument[field] !== 'string' : keys.length) {
    throw snapshotError({code: 'invalid_request'});
  }
  const here = () => {
    const status = peer.getSnapshot?.();
    return entry.person && entry.workspace && entry.person === peer.userPublicKey && entry.workspace === peer.workspace &&
      entry.actions === peer.actions && !retired.aborted && status?.phase === 'ready' &&
      status.health?.transport?.authenticated === true && status.health.admission?.phase === 'ready' &&
      !snapshotRevoked(status) && !connectionCut(status);
  };
  if (!here()) throw snapshotError({code: 'unavailable'});
  if (signal.aborted) throw snapshotError({code: 'cancelled'});
  let finish, reason;
  const stopped = new Promise(resolve => { finish = resolve; });
  const stop = code => { if (reason === undefined) { reason = code; finish(code); } };
  const cancel = () => stop('cancelled');
  const leave = () => stop('unavailable');
  const unsubscribe = peer.onStatus(() => { if (!here()) leave(); });
  signal.addEventListener('abort', cancel, {once: true});
  retired.addEventListener('abort', leave, {once: true});
  const timer = setTimeout(() => stop('unanswered'), ACTION_TIMEOUT_MS);
  try {
    // Dismiss immediately, including while waiting for admission. The transport can stop
    // the accepted invocation when its receipt arrives, even after this wait has ended.
    const current = () => reason === undefined && here();
    const until = stopped.then(code => (code === 'cancelled' || code === 'unanswered') ? here : null);
    const request = {provider: 'tilo.initiative', address: {resource: 'proposals', action}};
    const reply = await Promise.race([
      settledAction(peer, request, field ? {[field]: argument[field]} : {}, null, {current, until}),
      stopped,
    ]).catch(error => { throw snapshotError(reason ? {code: reason} : error); });
    if (!current()) throw snapshotError({code: reason ?? 'unavailable'});
    if (reply.state === 'failed') throw snapshotError(reply.error);
    if (reply.state === 'cancelled') throw snapshotError({code: 'cancelled'});
    if (reply.state !== 'succeeded') {
      stop('unanswered');
      throw snapshotError({code: 'unanswered'});
    }
    return {invocation: reply.invocation, state: reply.state, output: {value: reply.output?.value}};
  } finally {
    stop(null);
    clearTimeout(timer);
    unsubscribe();
    signal.removeEventListener('abort', cancel);
    retired.removeEventListener('abort', leave);
  }
}

// A full review is one signed decision. Only a fresh passive offer read can
// resolve an uncertain submit. Never use a retry ticket or a summary as proof.
const reasons = new Set(['unverifiedUpload', 'deltaUpload', 'changed', 'unavailable', 'paused', 'withdrawn',
  'alreadyAttempted', 'spendLimitRequired', 'budget', 'incomplete', 'expired']);
const sources = new Set(['profile', 'contacts', 'calendar', 'reminders', 'messages', 'notes', 'mail',
  'browsing', 'apps', 'files']);
const fields = (value, names) => value != null && typeof value === 'object' && !Array.isArray(value) &&
  Object.keys(value).length === names.length && names.every(name => Object.hasOwn(value, name));
const offerFields = ['state', 'version', 'generation', 'recordedAtMs', 'offerId', 'expiresAtMs',
  'parts', 'enabledSources', 'model', 'destination', 'dayLimitMicros', 'maxCalls', 'approval'];
const approvalFields = ['version', 'offerId', 'expiresAtMs', 'approval'];
const validOffer = value => typeof value.offerId === 'string' && /^[0-9a-f]{64}$/.test(value.offerId) &&
  Number.isSafeInteger(value.expiresAtMs) && value.expiresAtMs > Date.now();

// Generation is an opaque positive u64 in canonical decimal. Never round it
// through Number. "Saved on" is server content time, independent of capture.
function currentRecord(value) {
  const {generation, recordedAtMs} = value;
  return value.version === 3 && typeof generation === 'string' && /^[1-9][0-9]{0,19}$/.test(generation) &&
    (generation.length < 20 || generation <= '18446744073709551615') &&
    Number.isSafeInteger(recordedAtMs) && recordedAtMs > 0 && recordedAtMs < value.expiresAtMs &&
    Number.isFinite(new Date(recordedAtMs).getTime());
}

// An explicit unlimited offer requires its own disclosure. Never upgrade a
// finite approval, or infer the absence of a ceiling from a missing amount.
function analysisApproval({dayLimitMicros, approval}) {
  if (dayLimitMicros === 'unmetered') {
    return approval === 'learnFromSavedContextOnceUnmetered' || approval === 'retryFailedSavedContextOnceUnmetered';
  }
  return Number.isSafeInteger(dayLimitMicros) && dayLimitMicros > 0 &&
    (approval === 'learnFromSavedContextOnce' || approval === 'retryFailedSavedContextOnce');
}

function analysisValue(value, submit) {
  switch (value?.state) {
    case 'notStarted': return submit && fields(value, ['state', 'reason']) &&
      reasons.has(value.reason) && value.reason !== 'alreadyAttempted';
    case 'held': return fields(value, ['state', 'reason']) && reasons.has(value.reason);
    case 'consumed': return fields(value, ['state']);
    case 'learned': return fields(value, ['state', 'facts']) &&
      Number.isInteger(value.facts) && value.facts > 0 && value.facts <= 0xffffffff;
    case 'fullOffered': {
      if (!Array.isArray(value.enabledSources) || !value.enabledSources.length) return false;
      const notes = value.enabledSources.includes('notes');
      return fields(value, notes ? [...offerFields, 'notesScope'] : offerFields) &&
        (!notes || value.notesScope === 'mixedSavedExcerpts') &&
        analysisApproval(value) && validOffer(value) && currentRecord(value) && value.maxCalls === 7 &&
        Number.isInteger(value.parts) && value.parts > 0 && value.parts <= 0xffffffff &&
        typeof value.model === 'string' && value.model.trim().length > 0 &&
        typeof value.destination === 'string' && value.destination.trim().length > 0 &&
        value.enabledSources.every(source => sources.has(source)) &&
        new Set(value.enabledSources).size === value.enabledSources.length;
    }
    default: return false;
  }
}

function analysisDevice(peer, entry) {
  const {actions, person, workspace} = entry;
  const retired = actions.retired;
  const scope = peer.resourceScope;
  if (!scope?.hostDevice || !scope.origin || typeof actions[analysisFull] !== 'function' ||
      !retired || typeof actions.observe !== 'function' ||
      typeof peer.onStatus !== 'function' || !person || !workspace) return null;
  const deviceId = peer.getSnapshot?.()?.deviceId;
  const here = () => {
    const status = peer.getSnapshot?.();
    const live = peer.resourceScope;
    return live?.origin === scope.origin && peer.origin === scope.origin && live.workspace === workspace &&
      live.hostDevice === scope.hostDevice && actions[analysisFull](person, workspace, scope) &&
      actions === peer.actions && actions.retired === retired && !retired.aborted &&
      person === peer.userPublicKey && workspace === peer.workspace && status?.phase === 'ready' &&
      status.deviceId === deviceId &&
      status.health?.transport?.authenticated === true && status.health.admission?.phase === 'ready' &&
      !snapshotRevoked(status) && !connectionCut(status);
  };
  if (!here()) return null;
  let offer, latestRead;
  // A missing receipt may conceal a spend.
  let spent = false;
  let pending;
  const refused = new Set();
  return async (target, args, options) => {
    const fail = () => Object.assign(new Error('The analysis could not be verified.'), {code: 'unanswered'});
    const invocation = options?.invocation;
    const submit = target.address.action === 'analyze-once';
    const sync = target.address.action === 'sync';
    const readback = target.address.action === 'status';
    const context = readback || sync;
    if (!here() || !fields(options, ['strict', 'invocation']) || options.strict !== true ||
        typeof invocation !== 'string' || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(invocation) ||
        entry.device.analysisFullVersion !== 3) throw fail();
    const probe = !submit && !context && fields(args, ['version', 'checkNoteOrigin']) &&
      args.checkNoteOrigin === 'appleNotes';
    if (sync) {
      if (!deviceId || args?.platform !== 'macos' || Object.hasOwn(args, 'baseHash') ||
          (Object.hasOwn(args, 'scanRevision') && (typeof args.scanRevision !== 'string' ||
            !/^[0-9a-f]{64}$/.test(args.scanRevision)))) throw fail();
    } else if (readback ? args != null && !fields(args, [])
      : args?.version !== 3 || (!probe && !fields(args, submit ? approvalFields : ['version']))) throw fail();
    if (submit && (spent || !offer?.armed || args.approval !== offer.approval || !validOffer(args) ||
        args.offerId !== offer.id || args.expiresAtMs !== offer.expires)) throw fail();

    // Disarm before dispatch, including a disconnect before the first receipt.
    if (!context && !probe) {
      if (submit) {
        spent = true;
        pending = invocation;
        latestRead = undefined;
      } else latestRead = invocation;
      if (offer) offer.armed = false;
    }
    const deadline = Date.now() + ACTION_TIMEOUT_MS;
    let stop, stopped = false;
    const lost = new Promise(resolve => { stop = () => { stopped = true; resolve(); }; });
    const current = () => !stopped && Date.now() < deadline && here() &&
      (probe ? actions.analysisNoteOrigin === true : context || submit || latestRead === invocation);
    const unsubscribe = peer.onStatus(() => { if (!current()) stop(); });
    retired.addEventListener('abort', stop, {once: true});
    const timer = setTimeout(stop, ACTION_TIMEOUT_MS);
    try {
      if (!current()) throw fail();
      const reply = await Promise.race([lost, settledAction(peer, target, args,
        {invocation, strict: true, [analysisFull]: true}, {current})]);
      if (!current() || reply?.invocation !== invocation) throw fail();
      // Status and sync have the same typed result. Neither can arm or consume an offer.
      const value = reply?.output?.value;
      if (context) {
        if (value?.state === 'notStarted') throw fail();
        if (sync && (reply.state !== 'succeeded' || !value || reply.error != null)) throw fail();
        return reply;
      }
      if (reply.state !== 'succeeded') throw fail();
      if (probe) {
        // A legacy held response says nothing about preserving origin in a
        // signed upload. Never issue or consume an approval during this check.
        if (!fields(value, ['state', 'version', 'noteOrigin']) || value.state !== 'noteOriginSupported' ||
            value.version !== 3 || value.noteOrigin !== 'appleNotes') throw fail();
        return {invocation, state: 'succeeded', output: {value}};
      }
      if (!analysisValue(value, submit)) throw fail();
      // The host confirms only matching, durably saved facts. The native caller
      // reads the ordinary briefing separately before finishing onboarding.
      if (value.state === 'consumed' || value.state === 'learned' || value.reason === 'alreadyAttempted') {
        pending = undefined;
        spent = true;
      }
      if (value.state === 'notStarted') {
        // A concurrent spent receipt wins. A read begun before this
        // refusal may not restore the old offer or arm its replacement.
        if (pending !== invocation) throw fail();
        refused.add(offer.id);
        latestRead = pending = undefined;
        spent = false;
      }
      if (value.state === 'fullOffered') {
        if (submit || refused.has(value.offerId)) throw fail();
        // The signed ID binds all disclosed terms. Re-reading the same offer
        // is fine, but a change of terms needs a new ID, even after a reset.
        const terms = JSON.stringify(offerFields.map(name => value[name]));
        if (offer?.id === value.offerId && offer.terms !== terms) {
          refused.add(value.offerId);
          throw fail();
        }
        if (!spent) {
          if (offer && offer.id !== value.offerId) refused.add(offer.id);
          offer = {id: value.offerId, expires: value.expiresAtMs, approval: value.approval, terms, armed: true};
        }
      }
      return {invocation, state: 'succeeded', output: {value}};
    } catch {
      throw fail();
    } finally {
      stopped = true;
      clearTimeout(timer);
      retired.removeEventListener('abort', stop);
      unsubscribe();
    }
  };
}

// The native client has two entry points. Both use the admitted peer. Only
// an unrecognized address falls through. Never retry a refused operation.
async function nativeInvocation(peer, target, argument, options, entry) {
  const review = analysisTarget(target, options?.strict === true);
  // Refuse a missing strict option or a mixed page whose action module
  // doesn't understand strict uploads. Neither may fall through to once.
  const upload = target?.provider === 'so.tilo.assistant' && target.address?.resource === 'assistant.context' &&
    target.address.action === 'sync' && (options?.strict === true || Object.hasOwn(argument ?? {}, 'scanRevision'));
  if (review || upload || (options?.strict === true &&
      ['analysis-offer', 'analyze-once'].includes(target?.address?.action))) {
    if (!entry?.analysis || !review) throw Object.assign(new Error('Analysis unavailable.'), {code: 'unavailable'});
    return entry.analysis(target, argument, options);
  }
  if (snapshotField(target) !== undefined || (target?.provider === 'tilo.initiative' && options?.signal)) {
    return snapshotAction(peer, entry, target, argument, options);
  }
  const person = peer.userPublicKey;
  const workspace = peer.workspace;
  const check = () => {
    if (peer.userPublicKey !== person || peer.workspace !== workspace) {
      throw Object.assign(new Error('The workspace changed.'), {code: 'unavailable'});
    }
  };
  for (const serve of [nativeAgentAction, nativeChatAction, nativeTaskAction]) {
    const answer = await serve(peer, target, argument, options);
    check();
    if (answer != null) return answer;
  }
  // New Apple clients follow their own handoff receipts. For the original
  // personal actions a single response must include the terminal state.
  if (target?.provider === 'so.tilo.assistant' || target?.provider === 'tilo.initiative') {
    return settledAction(peer, target, argument, options);
  }
  return peer.actions.once(target, argument, options);
}

/** Whether a native host (e.g. `TiloLive`) is present in this document. */
export function nativeHostPresent(host = globalThis.tiloNativeHost) {
  return typeof host?.device === 'function';
}

/**
 * The entry of the device `peer` is, or `null` for a page whose workspace has no host to ask:
 *
 * - `person` and `workspace`: whom this device is certified as (root key, hex) and the workspace
 *   this page is in.
 * - `catalogue(query)`: what the host offers this person (`CatalogueQuery`).
 * - `invoke(target, argument, {confirmation, invocation})`: run one action and answer what the
 *   host said of it, `{invocation, state, output?, error?}`. No retry ticket is kept in the page.
 * - `status(invocation)`: what became of one the host accepted and still runs (long-polled).
 * - `analysisFullVersion`: 3 supports a passive review and a separate explicit decision
 *   for this saved version. The daily cap is neither a price quote nor a remaining balance.
 * - `analysisOwnerSync`: this entry follows a strict owner upload on the same admitted peer.
 * - `snapshotCancellation`: this entry can follow protected proposals with a private
 *   `AbortSignal` passed to `invoke`. Only the entry chooses the invocation id.
 * - `ownWorkspace()`: the person's own workspace on this host, made the first time it is asked
 *   for, with this device in it: `{id, name, origin}`.
 * - `changed({of, after, waitMs})`: which of the documents `of` names changed in the workspace
 *   since `after`, held until one did or `waitMs` passed (`following` below):
 *   `{changed: [{app, document}], cursor}`. A word that something is to be read again, and
 *   nothing of what it reads as.
 * - `put` / `link`: content upload steps and signed download link minting when offered.
 */
export function deviceEntry({peer, ownWorkspace}, pace = {}) {
  const actions = peer?.actions;
  if (!actions || typeof actions.once !== 'function') return null;
  const entry = {actions, person: peer.userPublicKey ?? null, workspace: peer.workspace ?? null};
  entry.analysis = analysisDevice(peer, entry);
  const follow = typeof actions.changes === 'function' && typeof actions.landed === 'function'
    ? following(actions, pace) : null;
  entry.device = Object.freeze({
    person: entry.person,
    workspace: entry.workspace,
    snapshotCancellation: Boolean(actions.retired),
    ...(entry.analysis ? {analysisFullVersion: 3, analysisOwnerSync: true} : {}),
    catalogue: query => actions.catalogue(query),
    invoke: (target, argument, options) => nativeInvocation(peer, target, argument, options, entry),
    status: invocation => actions.observe(invocation, {waitMs: 10_000}),
    ownWorkspace: () => {
      if (typeof ownWorkspace !== 'function') throw new Error('unknown_action: This page cannot ask for the person\'s own workspace');
      return ownWorkspace();
    },
    changed: async asked => {
      if (!follow) throw new Error('unknown_action: This page cannot tell when a document changed');
      return follow(asked);
    },
    ...(actions.put ? {put: actions.put} : {}),
    ...(typeof actions.link === 'function' ? {link: actions.link} : {}),
  });
  return entry.device;
}

/** How long one ask for changes is held at most: as long as the server holds its own. */
const HOLD_MS = 10_000;
/** Changes of one document within this time are one word, and the server's feed is read once in it at most. */
const SETTLE_MS = 1_000;
/** How many things one ask may name. */
const MOST_FOLLOWED = 32;

/** Whether a document is among what `of` names: `{app}` every document the app keeps in the
 * workspace, `{app, document}` that one. Throws for anything else, before anyone is asked. */
function followed(of) {
  const named = text => typeof text === 'string' && text.length > 0 && text.length <= 512;
  if (!Array.isArray(of) || of.length === 0 || of.length > MOST_FOLLOWED
    || !of.every(one => named(one?.app) && (one.document === undefined || one.document === null || typeof one.document === 'string'))) {
    throw new TypeError(`of is one to ${MOST_FOLLOWED} of {app, document?}`);
  }
  const wanted = of.map(one => ({app: one.app, document: one.document ?? null}));
  return change => wanted.some(one => one.app === change.app && (one.document === null || one.document === change.document));
}

function following(actions, {holdMs = HOLD_MS, settleMs = SETTLE_MS} = {}) {
  let out = false;
  let lastRead = -Infinity;
  const pause = ms => new Promise(done => setTimeout(done, ms));
  const read = async cursor => {
    const early = lastRead + settleMs - Date.now();
    if (early > 0) await pause(early);
    lastRead = Date.now();
    let timer;
    const none = new Promise((_, refuse) => {
      timer = setTimeout(() => refuse(new Error('unanswered: The workspace\'s server did not say what changed')), holdMs);
    });
    try {
      return await Promise.race([actions.changes(cursor), none]);
    } finally {
      clearTimeout(timer);
    }
  };
  return async function changed({of, after = null, waitMs = 0} = {}) {
    const wanted = followed(of);
    if (out) throw new Error('busy: One ask for changes is out already');
    out = true;
    try {
      let cursor = typeof after === 'string' && after ? after : null;
      if (!cursor) return {changed: [], cursor: (await read(null)).cursor};
      const end = Date.now() + Math.min(Math.max(Number(waitMs) || 0, 0), holdMs);
      for (;;) {
        // Listened for before the feed is read: a write between the read and the wait still wakes it.
        const left = end - Date.now();
        const wait = left > 0 ? actions.landed(left) : null;
        let page;
        try {
          page = await read(cursor);
        } catch (error) {
          wait?.release();
          throw error;
        }
        cursor = page.cursor;
        const named = page.changed.filter(wanted);
        if (named.length) {
          wait?.release();
          // What else changes of these while the answer settles is in this same word.
          const more = await read(cursor);
          const told = new Map([...named, ...more.changed.filter(wanted)]
            .map(one => [`${one.app}\n${one.document}`, {app: one.app, document: one.document}]));
          return {changed: [...told.values()], cursor: more.cursor};
        }
        if (!wait || !(await wait.woke)) return {changed: [], cursor};
      }
    } finally {
      out = false;
    }
  };
}

/**
 * Hand this page's device entry to the native host in the document, when one does.
 * Answers whether one took it. Nothing is put where another script finds it.
 */
export function handToNativeHost({peer, ownWorkspace, openLive}, host = globalThis.tiloNativeHost) {
  if (!nativeHostPresent(host)) return false;
  const entry = deviceEntry({peer, ownWorkspace});
  if (!entry) return false;
  try {
    host.device(openLive ? Object.freeze({...entry, openLive}) : entry);
  } catch (error) {
    console.warn('the native host did not take this device\'s entry', error);
    return false;
  }
  return true;
}

/** Whether a peer snapshot means the session to the host is cut (matches `TiloEngine.cut`). */
function connectionCut(snapshot) {
  if (!snapshot) return false;
  if (snapshot.phase === 'failed' || snapshot.phase === 'closed') return true;
  const transport = snapshot.health?.transport?.phase;
  return transport === 'offline' || transport === 'failed' || transport === 'closed';
}

/**
 * Bind an admitted `peer` to a native `TiloLive` host (`EngineScript.swift` & `Engine.swift`) so
 * the page stays on `/app/` instead of redirecting to the server-rendered `/w/` page:
 * - hands `deviceEntry` to `tiloNativeHost.device(entry)`;
 * - exposes `globalThis.tiloChannels` (`() => peer.channelDiagnostics()`);
 * - exposes a lightweight `globalThis.tiloMount` shim backed by `peer.actions` (catalogue & once);
 * - mirrors connection loss (`data-connection="offline"`), refusals (`data-refusal`), look
 *   (`data-look`), `data-entry="open"` and `data-arrival="done"` on `document.documentElement`.
 *
 * Returns `null` when no native host is present; otherwise `{dispose}`.
 */
export function attachNativeHost({
  peer,
  ownWorkspace,
  route = null,
  onRefused = null,
  document = globalThis.document,
  scope = globalThis,
  host = scope?.tiloNativeHost,
} = {}) {
  if (!peer || !nativeHostPresent(host)) return null;
  const editors = new AbortController();
  const {actions, userPublicKey: person, workspace} = peer;
  // Only the native document-start bridge receives this function. A script
  // calling the page's public action shim cannot obtain a workspace client.
  const openLive = async (element, what) => {
    const {openNativeEditor} = await import('./shell/native-editor.mjs');
    return openNativeEditor({element, what, peer, person, workspace, actions, signal: editors.signal});
  };
  handToNativeHost({peer, ownWorkspace, openLive}, host);
  const root = document?.documentElement?.dataset;
  const defaultApp = route?.target?.app ?? null;
  const defaultProvider = defaultApp ? `record:${defaultApp}:` : (peer.workspace ? `workspace:${peer.workspace}` : null);
  const chatRows = defaultApp === 'so.tilo.chat' ? nativeChatRows() : [];
  let cachedRows = chatRows;
  const refreshCatalogue = async () => {
    if (typeof peer.actions?.catalogue !== 'function') return;
    try {
      const provider = defaultApp ?? defaultProvider;
      const reply = await peer.actions.catalogue(provider ? {provider} : {});
      const rows = Array.isArray(reply?.rows)
        ? reply.rows.filter(row => row?.action?.address && row.provider === provider)
          .map(row => ({...row.action, provider: row.provider}))
        : Array.isArray(reply?.actions) ? reply.actions : [];
      cachedRows = [...rows, ...chatRows];
    } catch { /* refreshed on next change or invoke */ }
  };
  void refreshCatalogue();

  const updateConnection = snapshot => {
    if (connectionCut(snapshot) || snapshotRevoked(snapshot) || actions !== peer.actions ||
        person !== peer.userPublicKey || workspace !== peer.workspace) editors.abort();
    if (!root) return;
    if (connectionCut(snapshot)) root.connection = 'offline';
    else delete root.connection;
  };
  const unsubscribeStatus = peer.onStatus?.(updateConnection) ?? peer.subscribe?.(updateConnection) ?? (() => {});
  updateConnection(peer.getSnapshot?.());

  const stopRefusal = followRefusal({
    peer,
    canRejoin: () => false,
    rejoin: async () => {},
    refuse: async code => {
      if (root) root.refusal = code;
      try { await onRefused?.(code); } catch {}
    },
  });

  const channelsFn = () => peer.channelDiagnostics?.() ?? '';
  scope.tiloChannels = channelsFn;
  if (root && !root.look && typeof scope.matchMedia === 'function') {
    root.look = scope.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }
  let mount;
  const dispose = async () => {
    editors.abort();
    unsubscribeStatus();
    stopRefusal();
    if (scope.tiloMount === mount) delete scope.tiloMount;
    if (scope.tiloChannels === channelsFn) delete scope.tiloChannels;
    await peer.dispose?.();
  };
  mount = {
    actions(resource) {
      if (typeof resource !== 'string' || !resource) return cachedRows;
      return cachedRows.filter(row => {
        const at = String(row?.address?.resource ?? '');
        return at === resource || at.startsWith(`${resource}/`);
      });
    },
    async invokeAction(resource, action, args = {}, {confirm = false} = {}) {
      if (typeof peer.actions?.once !== 'function') {
        throw Object.assign(new Error('This peer offers no actions'), {code: 'unavailable'});
      }
      const matched = cachedRows.find(row => row?.address?.resource === resource && row?.address?.action === action);
      const provider = matched?.provider ?? defaultProvider;
      if (!provider) throw Object.assign(new Error(`no action addressed by (${resource}, ${action})`), {code: 'unknown_action'});
      return nativeInvocation(peer,
        {provider, address: {resource, action}},
        args && Object.keys(args).length ? args : null,
        {confirmation: confirm ? {kind: 'confirmed'} : null},
      );
    },
    state: () => ({phase: 'ready', record: route?.target?.record ?? null}),
    cleanup: dispose,
  };
  if (root) {
    root.entry = 'open';
    root.arrival = 'done';
  }
  scope.tiloMount = mount;
  return {mount, dispose};
}
