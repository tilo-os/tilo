/**
 * Boot of the web entry pages: `index.html` and `app/index.html`. The page:
 * 1. takes the secrets the inline scrubber moved out of the address bar
 *    (a machine to set up, `install`, is handed back for the page to offer);
 * 2. parses the link with the runtime's Rust grammar under its entry (a bare
 *    entry under a home workspace needs no grammar, so admission starts
 *    while the runtime still loads)
 *    (`entry.json` beside the page, written by the web host: `home` is the
 *    workspace a bare entry opens, `tickets` names where guest tickets are
 *    redeemed; under a home, a bare entry reopens the workspace the person
 *    last chose instead, `deps.chosenWorkspace`);
 * 3. gets into the workspace (`admission.mjs`), which makes this browser a
 *    device of it;
 * 4. hands the browser to the page the server renders of that workspace
 *    (`/w/<workspace>/<app>`), unless a first visit's first screen holds it
 *    until its setup is done (`deps.holdFirstScreen`).
 */
import {readEntry} from './entry-config.mjs';
export {readEntry};
import {admit} from './admission.mjs';
import {takeLinkSecrets} from './link-secrets.mjs';
import {nameSiteServer} from './site-host.mjs';
import {listedWorkspaces, workspaceAt} from './workspaces.mjs';

/** Browser-local device preference (`'browser'` | `'server'`). Unset follows
 * the site's `entry.json` default (`'server'` on tilo.sh, `'browser'` on
 * static bundles). */
export const PEER_PREFERENCE_KEY = 'tilo-web-peer';

/** Workspaces that automatically fell back to browser-as-peer in this session
 * (e.g. store-only E2EE workspaces or missing WebTransport), kept in
 * `sessionStorage` so URLs stay clean canonical Tilo links. */
export const BROWSER_PEER_WORKSPACES_KEY = 'tilo-browser-peer-workspaces';

function safeStorage(given, name) {
  if (given !== undefined) return given;
  try { return globalThis[name] ?? null; } catch { return null; }
}

/** Set of workspace ids recorded as needing browser-as-peer in `storage`. */
export function readBrowserPeerWorkspaces(storage) {
  const store = safeStorage(storage, 'sessionStorage');
  try {
    const raw = JSON.parse(store?.getItem?.(BROWSER_PEER_WORKSPACES_KEY) ?? '[]');
    return new Set(Array.isArray(raw) ? raw.filter(item => typeof item === 'string' && item) : []);
  } catch {
    return new Set();
  }
}

/** Read the person's device-local peer preference (`'browser'` | `'server'` | `null`). */
export function readPeerPreference(storage) {
  const store = safeStorage(storage, 'localStorage');
  try {
    const value = store?.getItem?.(PEER_PREFERENCE_KEY);
    return value === 'browser' || value === 'server' ? value : null;
  } catch {
    return null;
  }
}

/** Read query parameter `name` from `location` (tolerating mocks without `.search`). */
function queryParam(location, name) {
  if (typeof location?.search === 'string') return new URLSearchParams(location.search).get(name);
  try {
    return new URL(location?.href ?? '').searchParams.get(name);
  } catch {
    return null;
  }
}

/**
 * Which peer runs the workspace for this visit:
 * - `'server'`: hand off to the server-rendered `/w/<workspace>[/<app>]` page
 *   (zero WASM; browser authenticates and signs every action with its device key);
 * - `'browser'`: run the peer in this browser tab (`mountWebShell`).
 *
 * Decided by deployment capability (`entry.json`), per-workspace fallback
 * (`sessionStorage`), and this browser's own device preference (`localStorage`)
 * — never requiring execution-mode parameters in user-facing URLs.
 * Embeds and native web-view hosts always stay on the entry page (`'browser'`).
 */
export function resolvePeerMode({
  entry,
  location,
  workspace = null,
  localStorage,
  sessionStorage,
  embed = false,
  nativeHost = false,
} = {}) {
  if (embed || nativeHost) return 'browser';
  const hasServer = Boolean(entry?.peer === 'server' || entry?.peer === 'browser' || entry?.home);
  // Diagnostic/test override only; user-facing navigation uses device preference
  // and per-workspace fallback storage instead of query parameters.
  const requested = queryParam(location, 'peer');
  if (requested === 'browser') return 'browser';
  if (requested === 'server' && hasServer) return 'server';
  if (workspace && readBrowserPeerWorkspaces(sessionStorage).has(workspace)) return 'browser';
  const preferred = readPeerPreference(localStorage);
  if (preferred === 'browser') return 'browser';
  if (preferred === 'server' && hasServer) return 'server';
  return entry?.peer === 'server' ? 'server' : 'browser';
}

/**
 * The server-rendered page URL (`/w/<workspace>[/<app>[/<resource>]]`) for
 * `route` under `entry`, or `null` when `route` names no workspace hosted by
 * this site (external servers stay on browser-as-peer).
 */
export function serverPageUrl({entry, route} = {}) {
  const scope = route?.target?.scope;
  if (!entry?.base || scope?.kind !== 'workspace' || !scope.workspace) return null;
  const scopeHost = originOf(scope.host);
  const siteOrigin = originOf(entry.base);
  const homeOrigin = originOf(entry.home?.host?.origin);
  if (scopeHost && scopeHost !== siteOrigin && scopeHost !== homeOrigin) return null;
  const workspace = encodeURIComponent(scope.workspace);
  const appSlug = route.target.app ? String(route.target.app).split('.').pop() : '';
  const app = appSlug ? `/${encodeURIComponent(appSlug)}` : '';
  const resource = typeof route.target.resource === 'string'
    ? route.target.resource : route.target.resource?.id;
  const show = app && resource ? `/${encodeURIComponent(resource)}` : '';
  return `${entry.base}w/${workspace}${app}${show}`;
}

/** `{parse, format}` over the runtime's Rust grammar under `entry`. */
export function grammar(runtime, entry) {
  // The grammar knows the entry's base; the rest is the page's.
  const json = JSON.stringify({base: entry.base});
  return {
    parse: url => JSON.parse(runtime.parseLink(url, json)),
    format: route => runtime.formatLink(JSON.stringify(route), json),
    /** The link to `route` that lets anyone who has it in with `invitation`. */
    invite: (route, invitation) => runtime.formatInviteLink(JSON.stringify(route), json, invitation),
    native: route => runtime.nativeLink(JSON.stringify(route)),
  };
}

/** Whether `location` is a bare entry: one whose fragment names no route. */
export const bareEntry = location => ['', '#', '#/'].includes(location.hash);

/** A bare entry's address (`bareEntry`) as the grammar reads one:
 * without its empty fragment, since `#/` alone reads there as a route with an
 * empty part. */
const bareHref = location => location.href.replace(/#\/?$/, '');

/** A bare entry under a web host's home workspace: its route, read without
 * the runtime's grammar; `null` for any other link. */
export function homeRoute({location, mode, home = null}) {
  const bare = bareEntry(location);
  if (!bare || !home) return null;
  const host = originOf(home.host?.origin);
  if (!host) return null;
  const scope = {kind: 'workspace', host, workspace: home.workspace ?? null};
  // `home.app` is the app in front: on the desktop among the workspace's
  // other apps, or full tab under an app entry. Without one, the desktop.
  const target = home.app ? {scope, app: home.app} : {scope};
  return {mode: home.app ? mode : 'desktop', target};
}

/** A bare desktop entry under a web host's home workspace, when the person
 * last chose another of their workspaces (`chosen`, `{origin, workspace}`):
 * that workspace's route; `null` otherwise, and always in an embed. */
export function chosenRoute({location, mode, home = null, chosen = null}) {
  const bare = bareEntry(location);
  if (!bare || !home || mode !== 'desktop' || !chosen?.workspace) return null;
  const host = originOf(chosen.origin);
  if (!host) return null;
  return {mode, target: {scope: {kind: 'workspace', host, workspace: chosen.workspace}}};
}

/** `route` with a workspace its link names no server for at the server the site names
 * (`entry.home`): the link grammar reads a link without one as the page's own site, and a site
 * that names its home workspace's server at another origin keeps no workspace itself. A link
 * carrying an invitation, a ticket or a pairing is left as it reads: what it carries names its
 * server. */
export function atSiteServer(route, entry, secrets = {}) {
  const scope = route?.target?.scope;
  const home = originOf(entry?.home?.host?.origin);
  const site = originOf(entry?.base);
  if (scope?.kind !== 'workspace' || !home || !site || home === site || originOf(scope.host) !== site) return route;
  if (secrets.invite || secrets.ticket || secrets.pair) return route;
  return {...route, target: {...route.target, scope: {...scope, host: home}}};
}

/** `url`'s origin, or `null` for no URL. */
function originOf(url) {
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
}

/** The route the page was opened with. A bare entry opens the web host's
 * home workspace (its workspace is learned on admission), or else, on the
 * desktop, the person's own desktop. */
export function initialRoute({link, location, mode, home = null}) {
  const toHome = homeRoute({location, mode, home});
  if (toHome) return toHome;
  const bare = bareEntry(location);
  if (bare && mode === 'desktop') {
    try {
      return link.parse(bareHref(location));
    } catch (error) {
      if (error?.code === 'no-route') return {mode, target: {scope: {kind: 'own'}}};
      throw error;
    }
  }
  return link.parse(bare ? bareHref(location) : location.href);
}

// A later boot can supersede a slow connection even at the same address.
const openings = new WeakMap();

/**
 * Boot an entry page. `deps` supplies the runtime (`loadRuntime`) and the
 * admission entries; the page wires the real ones. `onStep` hears the steps
 * of getting in: `join` while a host's entry is asked, `open` once admitted.
 * Resolves to `null` once the page the server renders took over (or, in an
 * embed, while nothing joined yet).
 */
export async function boot({mode, window = globalThis, status, deps, onStep = () => {}}) {
  const opening = {href: window.location.href};
  try { opening.key = window.navigation?.currentEntry?.key; } catch { /* No navigation API. */ }
  openings.set(window, opening);
  const say = text => { if (status) status.textContent = text; };
  // The page's own loading note, which admission progress replaces only
  // while it lasts.
  const loading = status?.textContent ?? '';
  // A machine to set up, or an account to link, is not admission.
  const {install: _install, link: _link, ...secrets} = takeLinkSecrets(window);
  const localStore = deps.localStorage !== undefined ? deps.localStorage : safeStorage(undefined, 'localStorage');
  const sessionStore = deps.sessionStorage !== undefined ? deps.sessionStorage : safeStorage(undefined, 'sessionStorage');
  // Returning server-as-peer visits on a bare entry can hand straight off to
  // `/w/<workspace>` once `entry.json` is read, without downloading WASM. For
  // every other visit, start loading the runtime immediately in parallel with
  // `entry.json`.
  const mayFastServer = typeof deps.fastServerPage === 'function'
    && Object.keys(secrets).length === 0
    && bareEntry(window.location)
    && !deps.embed
    && !deps.nativeHost
    && queryParam(window.location, 'peer') !== 'browser'
    && readPeerPreference(localStore) !== 'browser';
  let loaded = mayFastServer ? null : deps.loadRuntime();
  const entry = await readEntry({mode, location: window.location, fetch: deps.fetch});
  // The server the site names with its home workspace: the page dials it as named.
  nameSiteServer(entry.home);
  const peerMode = resolvePeerMode({
    entry,
    location: window.location,
    localStorage: localStore,
    sessionStorage: sessionStore,
    embed: Boolean(deps.embed),
    nativeHost: Boolean(deps.nativeHost),
  });
  if (mayFastServer && peerMode === 'server') {
    const fast = deps.fastServerPage({entry, mode});
    const fastMode = fast?.workspace
      ? resolvePeerMode({
        entry,
        location: window.location,
        workspace: fast.workspace,
        localStorage: localStore,
        sessionStorage: sessionStore,
        embed: Boolean(deps.embed),
        nativeHost: Boolean(deps.nativeHost),
      })
      : peerMode;
    if (fast?.url && fastMode === 'server') {
      say(loading);
      onStep('open');
      window.location.replace(fast.url);
      return null;
    }
  }
  loaded ??= deps.loadRuntime();
  const linked = loaded.then(runtime => grammar(runtime, entry));
  // Awaited below; a failure is the first entry's to report.
  void linked.catch(() => {});
  let route, choice;
  try {
    choice = chosenRoute({location: window.location, mode, home: entry.home, chosen: deps.chosenWorkspace?.() ?? null});
    route = choice
        ?? homeRoute({location: window.location, mode, home: entry.home})
        ?? atSiteServer(initialRoute({link: await linked, location: window.location, mode, home: entry.home}), entry, secrets);
  } catch (error) {
    say(error?.message ?? String(error));
    throw error;
  }
  // A link whose workspace reads but whose document (or item, or view) is
  // damaged names that workspace: it opens without the damaged part.
  const {damaged: _damaged, ...named} = route;
  route = named;
  const workspaces = listedWorkspaces({home: entry.home, stored: deps.storedWorkspaces?.() ?? []});
  // The page hears which workspace it is getting into, under which entry,
  // and how its links read once the runtime is in, before admission.
  deps.onScope?.({scope: route.target.scope, entry, link: linked});
  const {peer, idle, own: ownFirst = false} = await admit({
    scope: route.target.scope, deep: route.target.app != null, secrets, tickets: entry.tickets, runtime: await loaded,
    home: entry.home ? workspaceAt(workspaces, entry.home.host?.origin) ?? entry.home : null,
    deps: {...deps, workspaceAt: origin => workspaceAt(workspaces, origin)},
    onProgress: event => {
      onStep('join');
      say(event.phase === 'pairing' ? 'Asking to pair this device…'
          : event.phase === 'asking' ? 'Asking to join…' : event.phase === 'joining' ? 'Joining…' : 'Connecting…');
    },
  });
  // Nothing to mount: an embed shows its site's fallback until the visitor
  // does something (`entry-page.mjs`).
  if (idle) return null;
  // The page hears it was let in before anything is handed over; it may ask
  // the person something first (the 24 recovery words, shown once), so its
  // answer is awaited.
  if (peer) await deps.onAdmitted?.(peer);
  // A wait-list invitation that opened the person's own workspace in place of
  // the one its link names: from here on the page is in that one, as a link
  // to it says.
  const peerOrigin = originOf(peer?.origin);
  const ownAdmitted = Boolean(ownFirst && peer && peerOrigin);
  if (ownAdmitted) {
    route = {mode: 'desktop', target: {scope: {kind: 'workspace', host: peerOrigin, workspace: peer.workspace}}};
  }
  // An invitation whose server only it names (one reached over iroh alone) admits at that
  // server: the link from here on names it, so the next visit comes back to it.
  const admittedElsewhere = !ownAdmitted && Boolean(peerOrigin) && route.target.scope.kind === 'workspace'
    && peerOrigin !== route.target.scope.host;
  if (admittedElsewhere) {
    route = {...route, target: {...route.target, scope: {...route.target.scope, host: peerOrigin}}};
  }
  say(loading);
  onStep('open');
  // A link that named no workspace is in the one its server's entry admitted to.
  if (peer && route.target.scope.kind === 'workspace' && (ownAdmitted || admittedElsewhere || !route.target.scope.workspace)) {
    route = {...route, target: {...route.target, scope: {...route.target.scope, workspace: peer.workspace}}};
  }
  if (peer && route.target.scope.kind === 'workspace' && route.target.scope.workspace) {
    deps.onPageFirst?.(peer);
    const effectivePeerMode = resolvePeerMode({
      entry,
      location: window.location,
      workspace: route.target.scope.workspace,
      localStorage: localStore,
      sessionStorage: sessionStore,
      embed: Boolean(deps.embed),
      nativeHost: Boolean(deps.nativeHost),
    });
    const url = effectivePeerMode === 'server' ? serverPageUrl({entry, route}) : null;
    if (deps.holdFirstScreen?.({url, workspace: route.target.scope.workspace, entry, peer, route, peerMode: effectivePeerMode})) return null;
    if (url) {
      window.location.replace(url);
      return null;
    }
    // Keep the admitted choice in this tab even if another tab changes
    // the default. A home visit may first learn its workspace on admission.
    if (mode === 'desktop' && entry.home && !entry.home.app && !route.target.app && !deps.embed && !deps.nativeHost &&
        !_install && !_link && !Object.keys(secrets).length && bareEntry(window.location)) {
      try {
        const selected = choice ?? chosenRoute({location: window.location, mode, home: entry.home,
          chosen: deps.chosenWorkspace?.()});
        const scope = selected?.target.scope;
        if (scope && peer.workspace === scope.workspace && originOf(peer.origin) === scope.host) {
          const link = await linked;
          const address = new URL(opening.href);
          address.hash = new URL(link.format(selected)).hash;
          const parsed = !bareEntry(address) && atSiteServer(link.parse(address.href), entry);
          const target = parsed?.target;
          if (parsed?.mode === mode && !parsed.damaged && !target?.app && target?.scope?.kind === 'workspace' &&
              target.scope.workspace === scope.workspace && originOf(target.scope.host) === scope.host &&
              openings.get(window) === opening && window.location.href === opening.href &&
              window.navigation?.currentEntry?.key === opening.key) {
            window.history.replaceState(window.history.state, '', address.href);
          }
        }
      } catch { /* An optional address update must never undo admission. */ }
    }
    return {peer, route, entry, peerMode: 'browser'};
  }
  throw new Error('This link opens no workspace. Open one of your workspaces to use Tilo on the web.');
}
