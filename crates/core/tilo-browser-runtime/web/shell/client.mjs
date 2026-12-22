/**
 * Typed workspace client for the Tilo Web Shell.
 *
 * Talks directly to the admitted workspace peer (`peer.actions`, `peer.live`,
 * `peer.voice`) over WebTransport — zero fakes, zero server-rendered HTML pages.
 * Every read goes through `ResourceRead`, every mutation goes through a signed
 * typed `Invoke` + `Observe`, and live updates flow through `landed` + `changes`
 * + `peer.live` presence and durable notifications.
 */

const TERMINAL = new Set(['succeeded', 'failed', 'cancelled']);

// Presentation only. Leave the error and its public code unchanged for all callers.
const failureKinds = new WeakMap();

// Only the view holding these fresh options can inspect this lookup. No
// tracking fields go to the peer, and a failed lookup is not a missing offer.
const lookups = new WeakMap();
export function trackLookup(options, press, app) {
  lookups.set(options, {press, app});
  return options;
}

export function lookupFor(options, press) {
  const lookup = lookups.get(options);
  return lookup?.press === press ? lookup.state : null;
}

function failureKind(code, fallback) {
  const kind = String(code ?? '').toLowerCase().replaceAll('_', '-');
  if (['not-permitted', 'permission-denied', 'forbidden', 'denied'].includes(kind)) return 'permission';
  if (['unknown-action', 'not-offered', 'not-supported'].includes(kind)) return 'unavailable';
  if (['remote-actions-unavailable', 'unavailable', 'not-ready'].includes(kind)) return 'unavailable';
  if (['action-confirmation-required', 'awaiting-approval'].includes(kind)) return 'confirmation';
  if (kind === 'signature-required') return 'signature';
  if (kind === 'declined') return 'declined';
  if (kind === 'stale-revision') return 'changed';
  if (['refused', 'invalid-arguments', 'unknown-invocation', 'invocation-conflict', 'not-cancellable',
    'key-revoked', 'not-admitted', 'not-on-this-server', 'hosts-none-for-people'].includes(kind)) return 'refused';
  if (kind === 'cancelled') return 'cancelled';
  if (kind === 'unanswered') return 'unconfirmed';
  return fallback;
}

export function failedInvocation(message, code) {
  const error = new Error(message);
  failureKinds.set(error, failureKind(code, 'failed'));
  return error;
}

export function invocationFailureKind(error) {
  // The peer throws a decoded Rejected receipt before once returns a state.
  // Transport errors also have codes, but do not carry this refusal field.
  if (error?.name === 'ActionsError' && Object.hasOwn(error, 'refusal')) {
    return failureKind(error.code, 'unconfirmed');
  }
  return failureKinds.get(error) ?? 'unconfirmed';
}

export function isAuthoritativeAccessRefusal(err) {
  const code = String(err?.code ?? '').toLowerCase();
  const msg = String(err?.message ?? err ?? '').toLowerCase();
  return (
    code === 'refused'
    || code === 'permission-denied'
    || code === 'denied'
    || code === 'forbidden'
    || /not a member|revoked|permission|denied|forbidden|unauthori[sz]ed/.test(msg)
  );
}

export function normalizeActionName(name) {
  return String(name ?? '').trim().replace(/_/g, '-');
}

export function normalizeAppId(appId) {
  const raw = String(appId ?? '').trim();
  if (!raw) return '';
  const tlMatch = raw.match(/^tl:([^:]+):/);
  if (tlMatch) return normalizeAppId(tlMatch[1]);
  const slashIdx = raw.indexOf('/');
  return slashIdx >= 0 ? raw.slice(0, slashIdx) : raw;
}

function decodeJsonValue(val) {
  if (typeof val !== 'string') return val;
  const trimmed = val.trim();
  if (!trimmed) return val;
  const first = trimmed[0];
  if (
    first !== '{'
    && first !== '['
    && first !== '"'
    && trimmed !== 'true'
    && trimmed !== 'false'
    && trimmed !== 'null'
  ) {
    return val;
  }
  try {
    return JSON.parse(trimmed);
  } catch {
    return val;
  }
}

function decodeOutput(output) {
  if (output == null) return output;
  if (typeof output === 'string') return decodeJsonValue(output);
  if (typeof output === 'object' && 'value' in output && typeof output.value === 'string') {
    const decoded = decodeJsonValue(output.value);
    if (decoded !== output.value) {
      return {...output, value: decoded};
    }
  }
  return output;
}

function normalizeMember(raw) {
  if (!raw || typeof raw !== 'object') return null;
  const colour = raw.colour ?? raw.color ?? '';
  return {
    publisher: raw.publisher ?? '',
    label: raw.label ?? raw.name ?? '',
    agent: Boolean(raw.agent),
    activity: raw.activity ?? null,
    focus: raw.focus ?? null,
    place: raw.place ?? null,
    call: raw.call ?? null,
    pointer: raw.pointer ?? null,
    wave: raw.wave ?? null,
    colour,
    color: colour,
    device: raw.device ?? '',
    user: raw.user ?? '',
    availability: raw.availability ?? null,
  };
}

function presenceSignature(members) {
  return JSON.stringify(members.map(m => [
    m.publisher,
    m.label,
    m.device,
    m.agent,
    m.activity,
    m.focus,
    m.place,
    m.call,
    m.wave,
    m.colour,
  ]));
}

export function createWorkspaceClient(peer, {route = null, entry = null} = {}) {
  const listeners = new Set();
  const changeListeners = new Set();
  const presenceListeners = new Set();
  let catalogueCache = null;
  let cataloguePromise = null;
  let disposed = false;
  let watchLoopRunning = false;
  let activeLanded = null;
  let wakeVisibility = null;
  let cursor = null;
  let lastPresenceSig = '';
  let unsubPeerPresence = null;
  let unsubLiveState = null;

  const actions = () => peer?.actions;

  function emit(event) {
    for (const fn of listeners) {
      try { fn(event); } catch (err) { console.error('shell listener error:', err); }
    }
  }

  const providerCatalogueCache = new Map();
  const providerCataloguePromises = new Map();

  /** Fetch and cache the workspace's action catalogue (optionally scoped to one provider / parent resource). */
  async function catalogue({refresh = false, provider = null, parent = null} = {}) {
    const api = actions();
    if (!api) return {providers: [], rows: [], actions: []};
    if (provider) {
      const cacheKey = parent ? `${provider}\0${parent}` : provider;
      if (!refresh && providerCatalogueCache.has(cacheKey)) {
        return providerCatalogueCache.get(cacheKey);
      }
      if (!refresh && providerCataloguePromises.has(cacheKey)) {
        return providerCataloguePromises.get(cacheKey);
      }
      const p = (async () => {
        try {
          const query = parent
            ? {provider, parent_resource: parent, max_results: 256}
            : {provider, max_results: 256};
          const page = await api.catalogue(query);
          const out = page ?? {providers: [], rows: [], actions: []};
          providerCatalogueCache.set(cacheKey, out);
          return out;
        } finally {
          providerCataloguePromises.delete(cacheKey);
        }
      })();
      providerCataloguePromises.set(cacheKey, p);
      return p;
    }
    if (!refresh && catalogueCache) return catalogueCache;
    if (!refresh && cataloguePromise) return cataloguePromise;
    cataloguePromise = (async () => {
      try {
        const page = await api.catalogue({max_results: 2000});
        catalogueCache = page ?? {providers: [], rows: [], actions: []};
        return catalogueCache;
      } finally {
        cataloguePromise = null;
      }
    })();
    return cataloguePromise;
  }

  /**
   * Resolve a typed action target `{provider, address: {resource, action}}`
   * from the live workspace catalogue, falling back to the canonical app id.
   */
  async function resolveTarget(appId, actionName, {resource = null} = {}) {
    const rawApp = String(appId ?? '').trim();
    const canonicalApp = normalizeAppId(rawApp);
    const normAction = normalizeActionName(actionName);
    // Find addresses a page, Library its root. Do not substitute another
    // record or a cached package if this command is unavailable.
    const browserCommand = canonicalApp === 'so.tilo.browser' && ['find-page-text', 'find-in-page',
      'open-library', 'set-library-filter', 'clear-library-filter'].includes(normAction);
    // A child record (a channel, note, task, …) need not appear in the
    // top-level catalogue. Its action already has a receiver. A package
    // action with the same name can require a different argument or target.
    if (browserCommand || (typeof resource === 'string' && resource.startsWith('tl:') && resource.includes('/'))) {
      const byName = browserCommand && !resource && !normAction.startsWith('find-');
      if (!byName && (typeof resource !== 'string' || !resource.startsWith(`tl:${canonicalApp}:`))) return null;
      const api = actions();
      const lookup = byName ? {action:actionName} : {target:{resource, action:actionName}};
      const page = await api?.catalogue({provider:canonicalApp, ...lookup, max_results:1});
      if (browserCommand && (api !== actions() || api?.retired?.aborted || page?.unavailable != null ||
          page?.stale_cursor || page?.budget_exhausted || page?.next_cursor?.length ||
          page?.exhausted === false || page?.rows?.length !== 1)) return null;
      for (const row of page?.rows ?? []) {
        const provider = row.target?.provider ?? row.provider;
        const address = row.target?.address ?? row.action?.address ?? row.address;
        const matches = byName ? address?.resource?.startsWith(`tl:${canonicalApp}:`) : address?.resource === resource;
        if (provider === canonicalApp && matches && address.action === actionName) {
          const availability = row.action?.contract?.availability;
          if (browserCommand && availability && availability.state !== 'available') {
            if (availability.code === 'not_allowed') throw failedInvocation('Permission denied', 'permission-denied');
            return null;
          }
          return {provider, address};
        }
      }
      return null;
    }
    const cat = await catalogue();
    let list = cat.rows ?? cat.actions ?? [];
    if (canonicalApp) {
      try {
        const scoped = await catalogue({provider: canonicalApp});
        const scopedRows = scoped?.rows ?? scoped?.actions ?? [];
        if (scopedRows.length > 0) {
          list = [...scopedRows, ...list];
        }
      } catch {}
    }

    const extractTarget = entry => {
      if (entry?.target) return entry.target;
      const prov = entry?.provider || canonicalApp || rawApp;
      if (prov && entry?.action?.address) {
        return {provider: prov, address: entry.action.address};
      }
      if (prov && entry?.address) {
        return {provider: prov, address: entry.address};
      }
      return null;
    };

    const entryAddr = entry => {
      const target = entry?.target ?? entry;
      return target?.address ?? entry?.action?.address ?? {};
    };

    const matchesAction = (addr, entry) => {
      const a = String(addr?.action ?? '');
      if (a === actionName || normalizeActionName(a) === normAction) return true;
      const effects = entry?.action?.contract?.effects ?? entry?.contract?.effects;
      if (Array.isArray(effects)) {
        return effects.some(eff => {
          const v = String(eff?.verb ?? '');
          return v === actionName || normalizeActionName(v) === normAction;
        });
      }
      return false;
    };

    const matchesApp = (target, addr) => {
      const provider = String(target?.provider ?? '');
      const addrRes = String(addr?.resource ?? '');
      if (provider === canonicalApp || (rawApp && provider === rawApp)) return true;
      if (provider.endsWith(`:${canonicalApp}`) || (rawApp && provider.endsWith(`:${rawApp}`))) return true;
      if (rawApp && provider.endsWith(`.${rawApp}`)) return true;
      if (addrRes === canonicalApp || (rawApp && addrRes === rawApp)) return true;
      if (addrRes === `tl:${canonicalApp}` || (rawApp && addrRes === `tl:${rawApp}`)) return true;
      if (addrRes.startsWith(`tl:${canonicalApp}:`) || (rawApp && addrRes.startsWith(`tl:${rawApp}:`))) return true;
      if (addrRes.startsWith(`${canonicalApp}/`) || (rawApp && addrRes.startsWith(`${rawApp}/`))) return true;
      return false;
    };

    // 1. Exact resource + action match in the live catalogue
    if (resource) {
      const exactRes = list.find(entry => {
        const target = entry?.target ?? entry;
        const addr = entryAddr(entry);
        return matchesApp(target, addr) && matchesAction(addr, entry) && addr.resource === resource;
      });
      const resolved = extractTarget(exactRes);
      if (resolved) return resolved;
    }

    // 2. Provider/app + action match in the live catalogue (preserving instance resource when given)
    const exactApp = list.find(entry => {
      const target = entry?.target ?? entry;
      const addr = entryAddr(entry);
      return matchesApp(target, addr) && matchesAction(addr, entry);
    });
    const resolvedApp = extractTarget(exactApp);
    if (resolvedApp) {
      const targetIsPackage = /^tl:[^:]+$/.test(String(resolvedApp.address?.resource || ''));
      if (resource && resolvedApp.address?.resource !== resource && !targetIsPackage) {
        return {
          provider: resolvedApp.provider,
          address: {
            ...resolvedApp.address,
            resource,
          },
        };
      }
      return resolvedApp;
    }

    // 3. Targeted lookup for child-resource actions (e.g. `delete_thread`, `fork_thread`,
    //    `rename_thread`, `archive_thread`) that are not returned in the default root catalogue page.
    if (canonicalApp && !canonicalApp.startsWith('tilo.')) {
      const api = actions();
      const candidateProviderSet = new Set();
      if (canonicalApp) candidateProviderSet.add(canonicalApp);
      if (rawApp && rawApp !== canonicalApp) candidateProviderSet.add(rawApp);
      const providers = Array.isArray(cat?.providers) ? cat.providers : [];
      for (const p of providers) {
        const pid = String(p?.provider ?? p?.id ?? p ?? '').trim();
        if (pid && (pid === canonicalApp || pid.endsWith(`:${canonicalApp}`) || pid.endsWith(`.${rawApp}`))) {
          candidateProviderSet.add(pid);
        }
      }
      const actionVariants = [...new Set([actionName, normAction].filter(Boolean))];
      for (const prov of candidateProviderSet) {
        if (resource) {
          for (const act of actionVariants) {
            try {
              const targeted = await api.catalogue({
                provider: prov,
                target: {resource, action: act},
                max_results: 16,
              });
              const rows = targeted?.rows ?? targeted?.actions ?? [];
              const hit = rows.find(entry => matchesAction(entryAddr(entry), entry)) ?? rows[0];
              const resolved = extractTarget(hit);
              if (resolved) return resolved;
            } catch {}
          }
        }
        for (const act of actionVariants) {
          try {
            const byAction = await api.catalogue({
              provider: prov,
              app_id: canonicalApp,
              action: act,
              max_results: 64,
            });
            const rows = byAction?.rows ?? byAction?.actions ?? [];
            const exact = resource
              ? rows.find(entry => entryAddr(entry)?.resource === resource && matchesAction(entryAddr(entry), entry))
              : null;
            const hit = exact ?? rows.find(entry => matchesAction(entryAddr(entry), entry));
            const resolved = extractTarget(hit);
            if (resolved) {
              const targetIsPackage = /^tl:[^:]+$/.test(String(resolved.address?.resource || ''));
              if (resource && resolved.address?.resource !== resource && !targetIsPackage) {
                return {provider: resolved.provider, address: {...resolved.address, resource}};
              }
              return resolved;
            }
          } catch {}
        }
      }
    }

    // 4. Action published under workspace governance (`tilo.workspace`, e.g. agents/models/vault/accounts).
    // Governance children (`workspace.permissions:<id>/agents`, `/models`, `/vault`, `/accounts`) live under
    // the workspace's root governance resource, so query its children when not in the top-level page.
    if (canonicalApp.startsWith('tilo.')) {
      try {
        const wsScoped = await catalogue({provider: 'tilo.workspace'});
        const wsRows = wsScoped?.rows ?? wsScoped?.actions ?? [];
        const sub = canonicalApp === 'tilo.workspace'
          ? (resource ? `/${String(resource).replace(/^\/+/, '')}` : '')
          : `/${canonicalApp.slice('tilo.'.length)}`;
        const findGov = rows => {
          if (sub) {
            const bySub = rows.find(entry => {
              const addr = entryAddr(entry);
              return String(addr?.resource ?? '').endsWith(sub) && matchesAction(addr, entry);
            });
            if (bySub) return bySub;
          }
          if (canonicalApp === 'tilo.workspace') {
            return rows.find(entry => matchesAction(entryAddr(entry), entry));
          }
          return null;
        };
        let govMatch = findGov(wsRows);
        if (!govMatch) {
          const rootIds = [...new Set(
            wsRows
              .map(entry => String(entryAddr(entry)?.resource ?? entry?.resource?.id ?? ''))
              .filter(id => id.startsWith('workspace.permissions:') && !id.includes('/')),
          )];
          for (const parent of rootIds) {
            const childPage = await catalogue({provider: 'tilo.workspace', parent});
            const childRows = childPage?.rows ?? childPage?.actions ?? [];
            govMatch = findGov(childRows);
            if (govMatch) break;
          }
        }
        const resolvedGov = extractTarget(govMatch);
        if (resolvedGov) return resolvedGov;
      } catch {}
    }

    // Not offered in this caller's live catalogue: never fabricate a synthetic target.
    return null;
  }

  /**
   * Invoke a typed workspace action and await its terminal result.
   * Accepts either a full target `{provider, address: {resource, action}}`
   * or `(appId, actionName, argument, opts)`.
   */
  async function invoke(targetOrApp, actionOrArg, maybeArg, maybeOpts) {
    const api = actions();
    if (!api) throw new Error('Workspace actions are not connected');
    let target;
    let argument;
    let opts;
    if (typeof targetOrApp === 'string') {
      const lookup = lookups.get(maybeOpts);
      target = await resolveTarget(targetOrApp, actionOrArg, maybeOpts);
      if (lookup?.app === targetOrApp && lookup.press.argument === maybeArg && lookup.press.action === actionOrArg &&
          lookup.press.resource === maybeOpts.resource) {
        if (!target) lookup.state = 'unsent';
        else if (target.provider === targetOrApp && target.address?.resource === maybeOpts.resource &&
            target.address.action === actionOrArg) lookup.state = 'matched';
      }
      if (!target) {
        throw failedInvocation(`Action "${actionOrArg}" is not offered on "${targetOrApp}" for this caller`, 'not-offered');
      }
      argument = maybeArg ?? {};
      opts = maybeOpts ?? {};
    } else {
      target = targetOrApp;
      argument = actionOrArg ?? {};
      opts = maybeArg ?? {};
    }
    const receipt = await api.once(target, argument, opts);
    if (receipt.state === 'unknown') {
      throw new Error(receipt.message || 'Action status unknown on host');
    }
    if (TERMINAL.has(receipt.state)) {
      if (receipt.state === 'failed') {
        const msg = receipt.error?.message || receipt.error?.code || 'Action failed';
        const code = String(receipt.error?.code ?? '').toLowerCase();
        // Never replay a failed mutation automatically; only invalidate cached
        // catalogue entries when the host reports a stale or missing action so a
        // subsequent user action refreshes the catalogue.
        if (
          typeof targetOrApp === 'string'
          && (
            code === 'unknown-action'
            || /no such action|unknown action|no action|action .* not found/i.test(String(msg))
          )
        ) {
          catalogueCache = null;
          providerCatalogueCache.clear();
        }
        throw failedInvocation(msg, code);
      }
      if (receipt.state === 'cancelled') {
        throw failedInvocation(receipt.message || 'Action cancelled',
          receipt.message === 'declined' ? 'declined' : 'cancelled');
      }
      const output = decodeOutput(receipt.output);
      emit({type: 'action', target, output});
      return output;
    }
    // Follow accepted invocation until it settles (up to 60s).
    const deadline = Date.now() + (opts.timeoutMs ?? 60_000);
    while (!disposed && Date.now() < deadline) {
      const waitMs = Math.min(10_000, Math.max(500, deadline - Date.now()));
      const update = await api.observe(receipt.invocation, opts.strict ? {waitMs, strict:true} : {waitMs});
      if (update.state === 'succeeded') {
        const output = decodeOutput(update.output);
        emit({type: 'action', target, output});
        return output;
      }
      if (update.state === 'failed') {
        throw failedInvocation(update.error?.message || update.error?.code || 'Action failed', update.error?.code);
      }
      if (update.state === 'cancelled') {
        throw failedInvocation(update.message || 'Action cancelled',
          update.message === 'declined' ? 'declined' : 'cancelled');
      }
    }
    if (disposed) {
      throw new Error('Workspace session closed');
    }
    throw new Error('Action timed out waiting for result');
  }

  const inFlightReads = new Map();

  /** Read a workspace app's CRDT record as structured JSON (deduplicates identical in-flight reads). */
  async function read(app, record = '', opts = {}) {
    const api = actions();
    if (!api?.read) return null;
    const {answer = 'reading', after = null, waitMs = 0, joined = false} = opts;
    const key = JSON.stringify([app, record, answer, after, waitMs, joined]);
    // Share only the transport request. Each caller chooses how to handle a refusal.
    let pending = opts.noDedupe ? undefined : inFlightReads.get(key);
    try {
      if (!pending) {
        pending = Promise.resolve(api.read(app, record, opts));
        if (!opts.noDedupe) inFlightReads.set(key, pending);
      }
      return await pending;
    } catch (err) {
      if (opts.throwOnError) throw err;
      return null;
    } finally {
      if (!opts.noDedupe && inFlightReads.get(key) === pending) inFlightReads.delete(key);
    }
  }

  /** List all readable resources in the workspace (or one app). */
  async function listResources(app = '') {
    const api = actions();
    if (!api?.listResources) return [];
    try {
      const res = await api.listResources(app);
      return Array.isArray(res) ? res : (res?.resources ?? res?.items ?? []);
    } catch {
      return [];
    }
  }

  /** Upload a browser File/Blob into the workspace content store. */
  async function uploadFile(file, {current = () => true, progress} = {}) {
    const api = actions();
    if (!api?.put) throw new Error('File upload is not available');
    const {upload} = await api.put.begin(file.size);
    if (upload == null) throw new Error('Upload could not start');
    const CHUNK = 64 * 1024;
    const SUB = 8 * 1024;
    try {
      for (let offset = 0; offset < file.size; offset += CHUNK) {
        const slice = new Uint8Array(await file.slice(offset, offset + CHUNK).arrayBuffer());
        if (!current()) throw new Error('Workspace changed');
        const parts = [];
        for (let i = 0; i < slice.length; i += SUB) {
          parts.push(String.fromCharCode.apply(null, slice.subarray(i, Math.min(i + SUB, slice.length))));
        }
        await api.put.append(upload, offset, btoa(parts.join('')));
        progress?.(offset + slice.byteLength);
      }
      if (!current()) throw new Error('Workspace changed');
      const {content} = await api.put.finish(upload);
      return content;
    } catch (err) {
      try { await api.put.abort?.(upload); } catch {}
      throw err;
    }
  }

  /** Create a temporary download URL for a content reference. */
  async function downloadLink(contentRef, name) {
    const api = actions();
    if (!api?.link) throw new Error('Download links are not available');
    const {path} = await api.link(contentRef, name);
    if (!path) throw new Error('No download link returned');
    let base = globalThis.location?.origin ?? '';
    if (peer?.origin) {
      try { base = new URL(peer.origin).origin; } catch {}
    }
    return path.startsWith('http') ? path : `${base}${path}`;
  }

  /** Background reactive loop: wakes whenever any workspace record changes. */
  function startWatching() {
    if (watchLoopRunning || disposed) return;
    const api = actions();
    if (!api?.changes || !api?.landed) return;
    watchLoopRunning = true;
    void (async () => {
      let notifiedAccessRefusal = false;
      function publish(changed) {
        catalogueCache = null;
        providerCatalogueCache.clear();
        for (const fn of changeListeners) {
          try { fn(changed); } catch (err) { console.error('change listener error:', err); }
        }
        emit({type: 'changes', changed});
      }
      function reportRefusal(err) {
        if (disposed || notifiedAccessRefusal || !isAuthoritativeAccessRefusal(err)) return;
        notifiedAccessRefusal = true;
        publish([{app: 'workspace/access', reason: 'refused'}]);
      }
      try {
        const init = await api.changes(null);
        cursor = init.cursor;
      } catch (err) {
        cursor = null;
        reportRefusal(err);
      }
      let retryDelay = 1500;
      const doc = globalThis.document;
      while (!disposed) {
        if (doc?.visibilityState === 'hidden') {
          await new Promise(resolve => {
            const onVis = () => {
              if (disposed || doc.visibilityState !== 'hidden') {
                doc.removeEventListener('visibilitychange', onVis);
                wakeVisibility = null;
                resolve();
              }
            };
            wakeVisibility = () => {
              doc.removeEventListener('visibilitychange', onVis);
              wakeVisibility = null;
              resolve();
            };
            doc.addEventListener('visibilitychange', onVis);
          });
          if (disposed) break;
        }
        try {
          activeLanded = api.landed(6000);
          await activeLanded.woke;
          activeLanded = null;
          if (disposed) break;
          const delta = await api.changes(cursor);
          retryDelay = 1500;
          notifiedAccessRefusal = false;
          cursor = delta.cursor || cursor;
          if (delta.changed.length > 0) publish(delta.changed);
        } catch (err) {
          activeLanded = null;
          if (disposed) break;
          reportRefusal(err);
          await new Promise(r => setTimeout(r, retryDelay));
          retryDelay = Math.min(30_000, Math.round(retryDelay * 1.8));
        }
      }
      watchLoopRunning = false;
    })();
  }

  function onChanges(fn) {
    changeListeners.add(fn);
    startWatching();
    return () => changeListeners.delete(fn);
  }

  function onEvent(fn) {
    listeners.add(fn);
    return () => listeners.delete(fn);
  }

  /** Online members from `peer.live.presenceMembers()`, normalizing `colour` -> `color`. */
  function onlineMembers() {
    try {
      const raw = peer?.live?.presenceMembers?.() ?? [];
      if (!Array.isArray(raw)) return [];
      return raw.map(normalizeMember).filter(Boolean);
    } catch {
      return [];
    }
  }

  /** Publish presence fields to `peer.live.publishPresence(partial)`. */
  function publishPresence(partial) {
    if (disposed || !partial) return;
    try {
      peer?.live?.publishPresence?.(partial);
    } catch {}
  }

  function notifyPresenceIfChanged() {
    if (disposed || presenceListeners.size === 0) return;
    const members = onlineMembers();
    const sig = presenceSignature(members);
    if (sig === lastPresenceSig) return;
    lastPresenceSig = sig;
    for (const fn of [...presenceListeners]) {
      try { fn(members); } catch (err) { console.error('presence listener error:', err); }
    }
  }

  function ensurePresenceSubscribed() {
    if (!unsubPeerPresence && typeof peer?.subscribe === 'function') {
      unsubPeerPresence = peer.subscribe(() => notifyPresenceIfChanged());
    }
    if (!unsubLiveState && typeof peer?.live?.onState === 'function') {
      unsubLiveState = peer.live.onState(() => notifyPresenceIfChanged());
    }
  }

  /** Subscribe reactively to live presence changes (diffed to avoid redundant renders). */
  function onPresence(fn) {
    presenceListeners.add(fn);
    ensurePresenceSubscribed();
    return () => {
      presenceListeners.delete(fn);
      if (presenceListeners.size === 0) {
        unsubPeerPresence?.();
        unsubPeerPresence = null;
        unsubLiveState?.();
        unsubLiveState = null;
      }
    };
  }

  /** Subscribe to durable record notifications from `peer.live.onDurable`. */
  function onDurable(fn) {
    if (typeof peer?.live?.onDurable === 'function') {
      return peer.live.onDurable(fn);
    }
    return () => {};
  }

  function dispose() {
    disposed = true;
    activeLanded?.release?.();
    wakeVisibility?.();
    unsubPeerPresence?.();
    unsubPeerPresence = null;
    unsubLiveState?.();
    unsubLiveState = null;
    listeners.clear();
    changeListeners.clear();
    presenceListeners.clear();
  }

  return {
    peer,
    route,
    entry,
    get voice() { return peer?.voice ?? null; },
    get workspace() { return peer?.workspace ?? route?.target?.scope?.workspace ?? ''; },
    get workspaceName() { return peer?.workspaceName || 'Workspace'; },
    get member() {
      const m = peer?.member ?? {};
      const colour = m.colour ?? m.color ?? '';
      return {label: m.label || 'You', colour, color: colour};
    },
    catalogue,
    async hasAction(appId, actionName, opts = {}) {
      try {
        return Boolean(await resolveTarget(appId, actionName, opts));
      } catch {
        return false;
      }
    },
    resolveTarget,
    invoke,
    read,
    listResources,
    uploadFile,
    downloadLink,
    onlineMembers,
    publishPresence,
    onPresence,
    onDurable,
    onChanges,
    onEvent,
    dispose,
  };
}

/**
 * Format a user prompt with structured context from a right-click target or selection
 * so the workspace Assistant knows the exact resource, path, and excerpt.
 */
export function formatContextPrompt(promptText, ctx) {
  if (!ctx || typeof ctx !== 'object') return promptText;
  const parts = [];
  if (ctx.kind) parts.push(`type: ${ctx.kind}`);
  if (ctx.title) parts.push(`title: "${ctx.title}"`);
  if (ctx.app) parts.push(`app: ${ctx.app}`);
  if (ctx.resource) parts.push(`resource: ${ctx.resource}`);
  if (ctx.path) parts.push(`path: ${ctx.path}`);
  const header = parts.length ? `[Context: ${parts.join(' · ')}]` : '';
  const excerpt = ctx.excerpt
    ? `\n> ${String(ctx.excerpt).trim().slice(0, 600).replace(/\n/g, '\n> ')}`
    : '';
  return [header, excerpt, '', promptText].filter((s, i) => i === 3 || s).join('\n').trim();
}
