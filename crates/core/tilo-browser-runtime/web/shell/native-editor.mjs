// A document window in TiloLive uses the same renderer and admitted peer as
// the web shell. It has no launcher, platform readings or cross-app routes.
import {createWorkspaceClient} from './client.mjs';
import {loadTilolangEngine, mountTilolangApp} from './tilolang-view.mjs';

const refused = () => Object.assign(new Error('This editor is unavailable.'), {code: 'not_permitted'});
const primary = '@tilo:package-primary';

export async function openNativeEditor({element, what, peer, person, workspace, actions, signal, isActive, onToast, locale}) {
  const {app, record, onStatus} = what;
  const here = () => !signal.aborted && element.isConnected && person && workspace &&
    peer.userPublicKey === person && peer.workspace === workspace && actions === peer.actions &&
    (!isActive || isActive()) && !actions?.retired?.aborted && peer.getSnapshot?.()?.phase === 'ready';
  if (!here() || typeof actions?.read !== 'function' || typeof onStatus !== 'function' ||
      typeof app !== 'string' || !/^so\.tilo\.[a-z0-9.-]+$/.test(app) ||
      typeof record !== 'string' || (record !== primary && !/^root-[a-z0-9-]+(?:\/[a-zA-Z0-9_-]+)*$/.test(record))) {
    throw refused();
  }
  const engine = await loadTilolangEngine();
  const matches = engine.apps.filter(entry => entry.appId === app);
  if (!here() || matches.length !== 1 || !/^apps\/tl\/[a-zA-Z0-9_-]+$/.test(matches[0].dir)) throw refused();
  const {dir, title} = matches[0];
  let connected = true;
  const current = () => connected && here();
  let state = {phase: 'opening', app, record: null};
  let listed = new Set();
  const received = new Set();
  const changed = document => {
    // The shared renderer can keep its old copy through a transport failure.
    // A mixed refresh cannot certify which record that copy was showing.
    const complete = listed.size > 0 && received.size === listed.size;
    const shown = current() && complete && document?.app === app ? document : null;
    state = {
      phase: current() ? 'presented' : 'failed',
      app,
      record: shown?.record ?? null,
      windowTitle: shown?.windowTitle || title,
      revision: shown?.revision ?? null,
      updatedAt: shown?.updatedAt ?? null,
    };
    onStatus(state);
  };

  // Never fall back to an app's default document after a refused, incomplete
  // or superseded read. Only hydrate keys listed for this exact package.
  const checked = async request => {
    if (!current()) throw refused();
    const result = await request();
    if (!current()) throw refused();
    return result;
  };
  const client = createWorkspaceClient({
    userPublicKey: person, workspace, member: peer.member,
    // The scoped client must lose its editing scope with the original session.
    get resourceScope() {
      if (!isActive || !current()) return undefined;
      const scope = peer.resourceScope;
      return scope?.workspace === workspace ? scope : undefined;
    },
    actions: {
      async read(provider, key, options) {
        if (provider === 'store:' + app && key === '' && options.answer === 'listing') {
          listed.clear();
          received.clear();
          const result = await checked(() => actions.read(provider, key, options));
          if (!Array.isArray(result?.records) || result.records.some(row =>
            (row.app && row.app !== app) || typeof row.record !== 'string' || !row.record)) throw refused();
          listed = new Set(result.records.map(row => row.record));
          return result;
        }
        if (provider !== app || !listed.has(key) || options.answer !== 'document') throw refused();
        const result = await checked(() => actions.read(provider, key, options));
        const row = result?.records?.[0];
        if (result?.records?.length !== 1 || row?.record !== key || (row.app && row.app !== app)) throw refused();
        if (row.absent === true || (typeof row.document === 'string' && row.document)) received.add(key);
        return result;
      },
      catalogue: query => checked(() => actions.catalogue({...query, provider: app})),
      once(target, argument, options) {
        const resource = target?.address?.resource;
        if (target?.provider !== app || typeof resource !== 'string' ||
            (resource !== 'tl:' + app && !resource.startsWith('tl:' + app + ':'))) throw refused();
        return checked(() => actions.once(target, argument, options));
      },
      observe: (...args) => checked(() => actions.observe(...args)),
      ...(actions.changes && actions.landed ? {
        changes: cursor => checked(() => actions.changes(cursor)),
        landed: time => actions.landed(time),
      } : {}),
    },
    live: peer.live?.onDurable ? {onDurable: receive => peer.live.onDurable(receive)} : null,
  });

  return new Promise((resolve, reject) => {
    let pane;
    const cleanup = () => {
      if (!connected) return;
      connected = false;
      changed(null);
      signal.removeEventListener('abort', failed);
      client.dispose();
      pane?.dispose();
    };
    const failed = () => { cleanup(); reject(refused()); };
    signal.addEventListener('abort', failed, {once: true});
    try {
      pane = mountTilolangApp({
        container: element, client, appDir: dir, appId: app, appLabel: title, locale,
        onToast: message => { if (current()) onToast?.(message); },
        dark: element.ownerDocument.documentElement.dataset.look !== 'light',
        documentView: {record: record === primary ? null : record, changed, failed},
        onReady: () => {
          if (!current() || (record !== primary && state.record !== record)) { failed(); return; }
          if (state.phase === 'opening') changed(null);
          resolve({state: () => state, cleanup, hasUnconfirmedEdits: pane.hasUnconfirmedEdits,
            setTheme: dark => pane.setTheme(dark), setLocale: language => pane.setLocale(language)});
        },
      });
      pane.host.style.height = '100%';
    } catch { failed(); }
  });
}
