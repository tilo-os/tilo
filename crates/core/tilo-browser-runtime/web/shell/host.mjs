/**
 * Pure `tilo-ui -> web` runtime host.
 *
 * Zero manual HTML UI, zero manual CSS. Mounts the real `apps/tl/shell` (`so.tilo.shell:web`)
 * alongside the active `apps/tl/*` app via `tilolang-web` WebAssembly, wired live to the
 * workspace `peer` via `client.mjs`.
 */

import {createWorkspaceClient} from './client.mjs';
import {loadTilolangEngine, mountTilolangApp} from './tilolang-view.mjs';

const THEME_KEY = 'tilo-theme';

function resolveInitialDark() {
  try {
    const saved = globalThis.localStorage?.getItem(THEME_KEY);
    if (saved === 'light') return false;
    if (saved === 'dark') return true;
  } catch {}
  return globalThis.matchMedia?.('(prefers-color-scheme: light)')?.matches ? false : true;
}

/**
 * Mount the real `apps/tl/shell` (`so.tilo.shell:web`) and the active workspace app
 * into `document.body`, using only `tilo-ui`'s own `PAGE_CSS` and `theme_css`.
 */
export function mountWebShell({peer, route = null, entry = null}) {
  const doc = globalThis.document;
  if (!doc?.body) return null;

  const client = createWorkspaceClient(peer);
  let dark = resolveInitialDark();
  let locale = (globalThis.navigator?.language || 'en-US').trim() || 'en-US';
  let overlayHere = 'none';
  const queryApp = (() => {
    try {
      const p = new URLSearchParams(globalThis.location?.search || '').get('app');
      return p && /^[a-z0-9-]+$/i.test(p) ? p.toLowerCase() : null;
    } catch { return null; }
  })();
  const storedApp = (() => {
    try {
      const s = globalThis.sessionStorage?.getItem('tilo-active-app');
      return s && /^[a-z0-9-]+$/i.test(s) ? s.toLowerCase() : null;
    } catch { return null; }
  })();
  let activeSlug = queryApp
    || (route?.app ? route.app.replace(/^so\.tilo\./, '').replace(/_/g, '-') : null)
    || storedApp
    || 'assistant';
  const MAX_MOUNTED_APPS = 8;
  const mountedApps = new Map(); // slug -> handle (insertion order = LRU)
  let shellHandle = null;
  let activeVoiceChannel = null;
  let resizeRaf = 0;

  const isCompact = () => (globalThis.innerWidth || 1280) <= 768;

  function applyThemeChrome(isDark) {
    doc.documentElement.dataset.theme = isDark ? 'dark' : 'light';
    doc.documentElement.style.colorScheme = isDark ? 'dark' : 'light';
    const bg = isDark ? '#121214' : '#f7f7f9';
    doc.body.style.background = bg;
    doc.body.style.color = isDark ? '#ececf0' : '#18181b';
    for (const meta of doc.querySelectorAll('meta[name="theme-color"]')) {
      meta.setAttribute('content', bg);
    }
  }

  // Minimal full-viewport 2-column (or compact bottom-bar) layout container; all visuals come from tilo-ui
  doc.documentElement.style.cssText = 'margin:0;padding:0;height:100%;overflow:hidden;';
  doc.body.style.cssText = 'margin:0;padding:0;height:100%;overflow:hidden;display:flex;flex-direction:row;';
  applyThemeChrome(dark);
  doc.body.innerHTML = '';

  const railSlot = doc.createElement('div');
  railSlot.className = 'tilo-web-rail';
  railSlot.style.cssText = 'flex:none;width:52px;height:100%;display:flex;flex-direction:column;overflow:visible;z-index:30;border-right:1px solid var(--tilo-border,rgba(255,255,255,0.08));background:var(--tilo-sidebar,var(--tilo-ground));';

  const appSlot = doc.createElement('div');
  appSlot.style.cssText = 'flex:1;min-width:0;min-height:0;height:100%;display:flex;flex-direction:column;position:relative;overflow:hidden;';

  const toastHost = doc.createElement('div');
  toastHost.setAttribute('aria-live', 'polite');
  toastHost.style.cssText = 'position:fixed;right:16px;bottom:16px;z-index:300;display:flex;flex-direction:column;gap:8px;max-width:min(380px,calc(100vw - 32px));pointer-events:none;';

  doc.body.append(railSlot, appSlot, toastHost);

  function showToast(message) {
    const text = String(message ?? '').trim();
    if (!text) return;
    // Don't stack duplicate active toasts with identical text.
    if ([...toastHost.children].some(el => el.dataset.toastText === text)) return;
    const item = doc.createElement('div');
    item.dataset.toastText = text;
    item.setAttribute('role', 'status');
    item.style.cssText = 'pointer-events:auto;display:flex;align-items:center;gap:10px;padding:10px 14px;border-radius:10px;background:var(--tilo-overlay,#1e1f24);color:var(--tilo-text,#ececf0);box-shadow:0 8px 28px rgba(0,0,0,0.36),inset 0 0 0 1px var(--tilo-border,rgba(255,255,255,0.12));font-size:13px;line-height:1.4;backdrop-filter:blur(16px);';
    const span = doc.createElement('span');
    span.style.cssText = 'flex:1;min-width:0;';
    span.textContent = text;
    const close = doc.createElement('button');
    close.type = 'button';
    close.textContent = '×';
    close.setAttribute('aria-label', 'Dismiss');
    close.style.cssText = 'all:unset;cursor:pointer;padding:2px 6px;border-radius:6px;opacity:0.7;font-size:15px;line-height:1;';
    close.addEventListener('click', () => item.remove());
    item.append(span, close);
    toastHost.appendChild(item);
    while (toastHost.children.length > 4) toastHost.firstElementChild?.remove();
    let timer = setTimeout(() => { item.remove(); }, 5000);
    const pause = () => { clearTimeout(timer); timer = 0; };
    const resume = () => { if (!timer) timer = setTimeout(() => { item.remove(); }, 3000); };
    item.addEventListener('mouseenter', pause);
    item.addEventListener('focusin', pause);
    item.addEventListener('mouseleave', resume);
    item.addEventListener('focusout', resume);
  }

  function updateRailWidth() {
    const compact = isCompact();
    if (overlayHere !== 'none') {
      railSlot.style.position = 'fixed';
      railSlot.style.inset = '0';
      railSlot.style.width = '100%';
      railSlot.style.height = '100%';
      railSlot.style.overflow = 'visible';
      railSlot.style.zIndex = '50';
      railSlot.style.borderRight = '';
      railSlot.style.borderTop = '';
    } else if (compact) {
      doc.body.style.flexDirection = 'column-reverse';
      railSlot.style.position = '';
      railSlot.style.inset = '';
      railSlot.style.width = '100%';
      railSlot.style.height = '56px';
      railSlot.style.overflow = 'visible';
      railSlot.style.zIndex = '30';
      railSlot.style.borderRight = '0';
      railSlot.style.borderTop = '1px solid var(--tilo-border,rgba(255,255,255,0.08))';
      appSlot.style.height = 'auto';
      toastHost.style.bottom = '72px';
    } else {
      doc.body.style.flexDirection = 'row';
      railSlot.style.position = '';
      railSlot.style.inset = '';
      railSlot.style.width = '52px';
      railSlot.style.height = '100%';
      railSlot.style.overflow = 'visible';
      railSlot.style.zIndex = '30';
      railSlot.style.borderRight = '1px solid var(--tilo-border,rgba(255,255,255,0.08))';
      railSlot.style.borderTop = '0';
      appSlot.style.height = '100%';
      toastHost.style.bottom = '16px';
    }
  }
  updateRailWidth();

  // Pure headless voice controller bridging Chat `.tl` join/leave & `.tilo-call[data-live]` tiles to `peer.voice`
  const voiceController = {
    async joinChannel({app = 'so.tilo.chat', record = '', label = 'Voice channel'} = {}) {
      const voice = client.voice;
      if (!voice) throw new Error('Voice is not connected');
      const channel = record || label || 'voice';
      if (typeof voice.call?.join === 'function') {
        await voice.call.join(channel);
      } else if (typeof voice.join === 'function') {
        await voice.join({app, record: channel, label});
      }
      activeVoiceChannel = {app, record: channel, label};
      syncLiveReading();
    },
    async leave() {
      const voice = client.voice;
      if (typeof voice?.call?.leave === 'function') {
        await voice.call.leave();
      } else if (typeof voice?.leave === 'function') {
        await voice.leave();
      }
      activeVoiceChannel = null;
      syncLiveReading();
    },
    setMuted(on) {
      const voice = client.voice;
      if (typeof voice?.call?.setMuted === 'function') {
        voice.call.setMuted(Boolean(on));
      }
    },
    attachTile(el) {
      const voice = client.voice;
      if (typeof voice?.attachTile === 'function') {
        voice.attachTile(el);
      }
    },
  };

  function syncLiveReading() {
    const rows = activeVoiceChannel
      ? [{
        key: activeVoiceChannel.record || 'voice',
        resource: '',
        app: activeVoiceChannel.app || 'so.tilo.chat',
        source: 'Chat',
        here: true,
        device: '',
        since: '',
        title: activeVoiceChannel.label || 'Voice channel',
        subtitle: 'Connected',
        icon: 'headphones',
        value: 'Live',
        playing: true,
        controls: [],
        collapsed: false,
        kind: 'call',
        progress: null,
        elapsed: '',
        remaining: '',
        artwork: '',
        floats: false,
        expanded: false,
        card: false,
        place: 0,
        x: null,
        y: null,
        drawn: false,
        drawn_width: 0,
        drawn_height: 0,
      }]
      : [];
    shellHandle?.setReading('session:live', {rows});
  }

  function syncPeopleReading(members) {
    const list = Array.isArray(members) ? members : client.onlineMembers();
    shellHandle?.setReading('session:people', {
      online: list.map(m => ({
        key: m.publisher || m.user || m.label,
        name: m.label || 'Member',
        agent: Boolean(m.agent),
        colour: m.colour || m.color || '',
      })),
      may_invite: true,
    });
  }

  function setOverlay(surface) {
    overlayHere = overlayHere === surface ? 'none' : surface;
    updateRailWidth();
    shellHandle?.setReading('desktop:overlays', {here: overlayHere, spotlight: ''});
  }

  const appDirById = new Map();
  let installedApps = [];
  let lastSearchRows = [];
  let searchSeq = 0;

  async function runLauncherSearch(rawQuery) {
    const q = String(rawQuery ?? '');
    const seq = ++searchSeq;
    shellHandle?.setReading('desktop:overlays', {here: overlayHere, spotlight: q});
    const needle = q.trim().toLowerCase();
    if (!needle) {
      lastSearchRows = [];
      shellHandle?.setReading('session:search', {
        open: false, query: '', searching: false, kinds: [], chosen: [], selected: '', groups: [],
      });
      return;
    }

    const appHits = installedApps.filter(
      a => a.name.toLowerCase().includes(needle) || a.key.toLowerCase().includes(needle),
    );
    const rows = [];
    const groups = [];
    if (appHits.length > 0) {
      const appRows = appHits.slice(0, 8).map(a => {
        const index = rows.length;
        rows.push({kind: 'app', app: a.key});
        return {key: `app:${a.key}`, index, title: a.name, subtitle: a.key, facts: []};
      });
      groups.push({kind: 'Apps', icon: 'layout-grid', rows: appRows});
    }
    lastSearchRows = rows;
    shellHandle?.setReading('session:search', {
      open: true,
      query: q,
      searching: true,
      kinds: groups.map(g => g.kind),
      chosen: [],
      selected: '',
      groups,
    });

    try {
      const resources = await client.listResources('');
      if (seq !== searchSeq) return;
      const resHits = [];
      for (const r of resources) {
        const title = String(r?.title || r?.name || r?.record || r?.id || '');
        const app = String(r?.app || '');
        if (!title && !app) continue;
        if (title.toLowerCase().includes(needle) || app.toLowerCase().includes(needle)) {
          const index = rows.length;
          rows.push({kind: 'resource', app, record: r?.record || r?.id || ''});
          resHits.push({key: `res:${index}`, index, title: title || app, subtitle: app, facts: []});
          if (resHits.length >= 10) break;
        }
      }
      if (resHits.length > 0) {
        groups.push({kind: 'Workspace', icon: 'file-text', rows: resHits});
      }
      lastSearchRows = rows;
      shellHandle?.setReading('session:search', {
        open: true,
        query: q,
        searching: false,
        kinds: groups.map(g => g.kind),
        chosen: [],
        selected: '',
        groups,
      });
    } catch {
      if (seq !== searchSeq) return;
      shellHandle?.setReading('session:search', {
        open: true,
        query: q,
        searching: false,
        kinds: groups.map(g => g.kind),
        chosen: [],
        selected: '',
        groups,
      });
    }
  }

  function resolveAppDir(appKeyOrSlug) {
    const raw = String(appKeyOrSlug || 'assistant').trim();
    if (appDirById.has(raw)) return appDirById.get(raw);
    const slug = raw
      .replace(/^apps\/tl\//, '')
      .replace(/^so\.tilo\./, '')
      .replace(/_/g, '-');
    if (slug === 'file-explorer') return 'apps/tl/files';
    return `apps/tl/${slug}`;
  }

  function openApp(appKeyOrSlug) {
    const appDir = resolveAppDir(appKeyOrSlug);
    const slug = appDir.replace(/^apps\/tl\//, '');
    if (!slug) return;
    if (overlayHere !== 'none') {
      overlayHere = 'none';
      shellHandle?.setReading('desktop:overlays', {here: 'none', spotlight: ''});
    }
    const activeAppId = slug === 'files' ? 'so.tilo.file-explorer' : `so.tilo.${slug}`;
    shellHandle?.setReading('session:windows', {
      all: [{
        key: 'web-active',
        title: slug,
        origin_app: slug,
        app_key: activeAppId,
        icon: iconForApp(slug),
        strip: '',
        strip_key: '',
        workspace: entry?.workspaceName || 'Workspace',
        workspace_key: peer?.workspace || '',
        group_key: 'web-active',
        tab_index: 0,
        share: 1.0,
        elsewhere: false,
        device: '',
        device_name: '',
        place: 1,
        recency: 0,
        focused: true,
        preview: 'live',
        width: 0,
        height: 0,
        not_responding: false,
        attention: false,
        busy: false,
        modified: false,
        presence: [],
        fullscreen: false,
        floating: false,
        renameable: false,
        opens_tabs: false,
        controls_desktop: false,
        display_id: 'web',
        bar_location: '',
        resource: '',
        bar_field: '',
        bar_typing: false,
        find: null,
        bar: null,
        author: null,
        ended: null,
      }],
    });
    updateRailWidth();
    activeSlug = slug;
    const matchedApp = installedApps.find(a => resolveAppDir(a.key) === appDir);
    const niceTitle = matchedApp?.name || slug.replace(/-/g, ' ').replace(/\b\w/g, c => c.toUpperCase());
    if (doc) doc.title = `${niceTitle} — Tilo`;
    try {
      globalThis.sessionStorage?.setItem('tilo-active-app', slug);
      if (globalThis.location && globalThis.history?.replaceState) {
        const params = new URLSearchParams(globalThis.location.search || '');
        if (params.has('app') && params.get('app') !== slug) {
          params.set('app', slug);
          const nextSearch = params.toString();
          globalThis.history.replaceState(
            globalThis.history.state,
            '',
            `${globalThis.location.pathname}${nextSearch ? `?${nextSearch}` : ''}${globalThis.location.hash || ''}`,
          );
        }
      }
    } catch {}
    for (const [k, h] of mountedApps) {
      h.setVisible(k === slug);
    }
    if (mountedApps.has(slug)) {
      // Refresh LRU position
      const existing = mountedApps.get(slug);
      mountedApps.delete(slug);
      mountedApps.set(slug, existing);
    } else {
      const h = mountTilolangApp({
        container: appSlot,
        client,
        appDir,
        appId: '',
        appLabel: slug,
        dark,
        locale,
        onToast: showToast,
        onSessionAction: handleSessionAction,
        voiceController,
        onReady: slug === 'settings' ? async ({setReading}) => {
          setReading('host-info', {
            hostname: 'This browser',
            pretty_name: 'Web',
            kernel: 'web',
            arch: 'wasm32',
            uptime: 'unknown',
            model: '',
            cpu: 'unknown',
            memory_bytes: 0,
            firmware: '',
          });
          // Populate `session:devices` with this browser and all reachable workspace/identity devices
          const wsKey = client.workspace || 'current';
          const wsName = client.workspaceName || 'Workspace';
          let deviceList = [];
          try {
            const devRead = await client.read('tilo.devices');
            if (Array.isArray(devRead?.devices)) {
              deviceList = devRead.devices;
            }
          } catch {}
          if (deviceList.length === 0) {
            const seen = new Set();
            for (const m of client.onlineMembers()) {
              const id = String(m.device || m.publisher || '').trim();
              if (!id || seen.has(id)) continue;
              seen.add(id);
              deviceList.push({
                id,
                label: m.label || `Device ${id.slice(0, 8)}`,
                online: true,
                nearby: false,
                local: false,
                display: true,
                wakeable: false,
                audio_output: false,
                seen_ms: Date.now(),
                storage: [],
              });
            }
          } else {
            deviceList = deviceList.map(d => ({
              id: String(d.id ?? ''),
              label: String(d.label ?? d.name ?? 'Device'),
              online: Boolean(d.online ?? true),
              nearby: Boolean(d.nearby ?? false),
              local: Boolean(d.local ?? false),
              display: Boolean(d.display ?? true),
              wakeable: Boolean(d.wakeable ?? false),
              audio_output: Boolean(d.audio_output ?? false),
              seen_ms: Number(d.seen_ms ?? Date.now()),
              storage: Array.isArray(d.storage) ? d.storage : [],
            }));
          }
          setReading('session:devices', {
            devices: deviceList,
            access: [],
            playing: null,
            chosen: null,
            sounds: [],
            routes: [],
            asks: [],
            signed_in: true,
            workspace: wsKey,
            workspaces: [{key: wsKey, name: wsName}],
            refused: '',
          });
        } : null,
      });
      mountedApps.set(slug, h);
      while (mountedApps.size > MAX_MOUNTED_APPS) {
        const oldestKey = mountedApps.keys().next().value;
        if (!oldestKey || oldestKey === slug) break;
        const oldest = mountedApps.get(oldestKey);
        mountedApps.delete(oldestKey);
        oldest?.dispose?.();
      }
    }
  }

  function handleSessionAction(pressed) {
    const action = String(pressed?.action || '').replace(/_/g, '-');
    const arg = pressed?.argument ?? {};
    if (action === 'open-app' || action === 'open') {
      const target = arg.app || arg.slug || arg.id || '';
      if (target) {
        openApp(target);
        return true;
      }
    }
    if (action === 'open-settings' || action === 'workspace-settings') {
      openApp('settings');
      return true;
    }
    if (action === 'switch-workspace' && arg.workspace) {
      const rawBase = String(entry?.base ?? '/');
      const base = rawBase.endsWith('/') ? rawBase : `${rawBase}/`;
      globalThis.location?.assign?.(`${base}w/${encodeURIComponent(arg.workspace)}`);
      return true;
    }
    if (action === 'show-surface') {
      const surface = String(arg.surface || 'launcher');
      if (surface === 'toggle-theme') {
        api.setTheme(!dark);
        return true;
      }
      setOverlay(surface);
      return true;
    }
    if (action === 'hide-surface' || action === 'close-surface') {
      overlayHere = 'none';
      updateRailWidth();
      shellHandle?.setReading('desktop:overlays', {here: 'none', spotlight: ''});
      return true;
    }
    if (action === 'learn-control-hint') {
      return true;
    }
    if (action === 'set-spotlight' || action === 'launcher-query') {
      const q = String(arg.query ?? arg.text ?? arg.spotlight ?? '');
      void runLauncherSearch(q);
      return true;
    }
    if (action === 'search') {
      const q = String(arg.query ?? arg.text ?? '');
      void runLauncherSearch(q);
      return true;
    }
    if (action === 'choose-search-row') {
      const idx = Number(arg.row ?? -1);
      const hit = Number.isInteger(idx) ? lastSearchRows[idx] : null;
      if (hit?.app) {
        openApp(hit.app);
      }
      return true;
    }
    if (action === 'filter-search') {
      return true;
    }
    return false;
  }

  // Mount the real `apps/tl/shell` in `so.tilo.shell:web` style
  shellHandle = mountTilolangApp({
    container: railSlot,
    client,
    appDir: 'apps/tl/shell',
    appId: 'so.tilo.shell',
    appLabel: 'Tilo',
    dark,
    locale,
    onToast: showToast,
    onSessionAction: handleSessionAction,
    voiceController,
    onReady: ({engine, setReading}) => {
      for (const a of engine?.apps ?? []) {
        appDirById.set(a.appId, a.dir);
        appDirById.set(a.slug, a.dir);
      }
      const installed = (engine?.apps ?? [])
        .filter(a => a.slug !== 'shell' && a.slug !== 'lock' && a.slug !== 'osk' && a.slug !== 'migrate-engine')
        .map(a => ({
          key: a.appId,
          name: a.title,
          icon: iconForApp(a.slug),
          category: a.slug === 'settings' ? 'system' : 'work',
        }));
      installedApps = installed;
      // Stage `session:apps`, `desktop:overlays`, and `session:devices` BEFORE switching to
      // `so.tilo.shell:web` so the web rail renders with its full app list on frame 1.
      setReading('session:apps', {installed});
      setReading('desktop:overlays', {here: overlayHere, spotlight: ''});
      const wsKey = client.workspace || 'current';
      const wsName = client.workspaceName || 'Workspace';
      setReading('session:devices', {
        devices: [],
        access: [],
        playing: null,
        chosen: null,
        sounds: [],
        routes: [],
        asks: [],
        signed_in: true,
        workspace: wsKey,
        workspaces: [{key: wsKey, name: wsName}],
        refused: '',
      });
      setReading('tilo.styles', {current: 'so.tilo.shell:web', offered: []});
      syncPeopleReading();
      syncLiveReading();
    },
  });

  const unsubPresence = client.onPresence(members => syncPeopleReading(members));
  const onWindowResize = () => {
    if (resizeRaf) return;
    resizeRaf = (globalThis.requestAnimationFrame || (fn => setTimeout(fn, 16)))(() => {
      resizeRaf = 0;
      updateRailWidth();
    });
  };
  globalThis.addEventListener?.('resize', onWindowResize);

  // Dismiss launcher on backdrop click
  railSlot.addEventListener('click', ev => {
    if (overlayHere === 'launcher') {
      if (!ev.target?.closest?.('[data-surface="floating"], [data-w="FloatingPanel"], [data-w="Autocomplete"], input, button, dialog, [role="menu"], [role="listbox"]')) {
        overlayHere = 'none';
        updateRailWidth();
        shellHandle?.setReading('desktop:overlays', {here: 'none', spotlight: ''});
      }
    }
  }, true);

  // Global Ctrl+K / Cmd+K opens real `apps/tl/shell/launcher.tl`
  const onKeyDown = ev => {
    if ((ev.metaKey || ev.ctrlKey) && String(ev.key || '').toLowerCase() === 'k') {
      ev.preventDefault();
      setOverlay('launcher');
    } else if (ev.key === 'Escape' && overlayHere !== 'none') {
      ev.preventDefault();
      overlayHere = 'none';
      updateRailWidth();
      shellHandle?.setReading('desktop:overlays', {here: 'none', spotlight: ''});
    }
  };
  doc.addEventListener('keydown', onKeyDown, true);

  // Open initial active app immediately
  openApp(activeSlug);

  // Follow live OS / browser light-dark appearance changes when user hasn't forced an override
  const lightMq = globalThis.matchMedia?.('(prefers-color-scheme: light)');
  const onSchemeChange = (ev) => {
    try {
      if (globalThis.localStorage?.getItem(THEME_KEY)) return;
    } catch {}
    dark = !ev.matches;
    applyThemeChrome(dark);
    shellHandle?.setTheme(dark);
    for (const h of mountedApps.values()) h.setTheme(dark);
  };
  lightMq?.addEventListener?.('change', onSchemeChange);

  // Pre-warm engine
  void loadTilolangEngine();

  const api = {
    client,
    openApp,
    setTheme(nextDark) {
      dark = Boolean(nextDark);
      try { globalThis.localStorage?.setItem(THEME_KEY, dark ? 'dark' : 'light'); } catch {}
      applyThemeChrome(dark);
      shellHandle?.setTheme(dark);
      for (const h of mountedApps.values()) h.setTheme(dark);
    },
    async setLocale(nextLocale) {
      const clean = String(nextLocale || '').trim();
      if (!clean) return;
      locale = clean;
      const engine = await loadTilolangEngine();
      if (typeof engine?.mod?.set_locale === 'function') {
        engine.mod.set_locale(clean);
      }
      // Re-mount active app under new locale so all Fluent strings re-resolve
      const cur = activeSlug;
      for (const h of mountedApps.values()) h.dispose();
      mountedApps.clear();
      openApp(cur);
    },
    dispose() {
      if (resizeRaf) {
        (globalThis.cancelAnimationFrame || clearTimeout)(resizeRaf);
        resizeRaf = 0;
      }
      doc.removeEventListener('keydown', onKeyDown, true);
      globalThis.removeEventListener?.('resize', onWindowResize);
      lightMq?.removeEventListener?.('change', onSchemeChange);
      unsubPresence?.();
      shellHandle?.dispose();
      for (const h of mountedApps.values()) h.dispose();
      mountedApps.clear();
      client.dispose?.();
      railSlot.remove();
      appSlot.remove();
      toastHost.remove();
      if (globalThis.__tiloShell === api) delete globalThis.__tiloShell;
    },
  };
  globalThis.__tiloShell = api;
  return api;
}

function iconForApp(slug) {
  switch (slug) {
    case 'assistant': return 'sparkles';
    case 'files': return 'folder';
    case 'notes': return 'file-text';
    case 'word-processor': return 'book-open';
    case 'chat': return 'message-square';
    case 'tasks': return 'list-checks';
    case 'calendar': return 'calendar';
    case 'settings': return 'settings';
    case 'mail': return 'mail';
    case 'music': return 'music';
    case 'photos': return 'image';
    case 'maps': return 'map';
    case 'sheets': return 'table';
    case 'slides': return 'presentation';
    case 'code': case 'ide': return 'code';
    case 'terminal': return 'terminal';
    case 'weather': return 'cloud-sun';
    case 'calculator': return 'calculator';
    case 'clock': case 'timer': return 'clock';
    case 'books': case 'ebook': return 'book';
    case 'video-editor': case 'video': return 'film';
    case 'canvas': case 'draw': return 'palette';
    case 'contacts': return 'users';
    case 'passwords': case 'vault': return 'key-round';
    case 'bookmarks': return 'bookmark';
    case 'news': case 'feeds': return 'newspaper';
    case 'podcasts': return 'headphones';
    case 'whiteboard': return 'pen-tool';
    case 'database': return 'database';
    case 'api-tester': return 'webhook';
    case 'git': return 'git-branch';
    case 'containers': return 'box';
    case 'disk-usage': return 'hard-drive';
    case 'system-monitor': case 'monitor': return 'activity';
    case 'today': return 'sun';
    case 'habits': return 'flame';
    case 'finance': case 'budget': return 'wallet';
    case 'recipes': return 'utensils';
    case 'browser': return 'globe';
    case 'camera': return 'camera';
    case 'voice-memos': case 'audio-editor': return 'mic';
    case 'hex-editor': return 'binary';
    case 'diff': return 'git-compare';
    case 'Regex': case 'regex': return 'regex';
    case 'markdown': return 'file-code';
    case 'pdf': return 'file-text';
    case 'archive': return 'archive';
    case 'network': return 'wifi';
    case 'logs': return 'scroll-text';
    case 'migrate': return 'arrow-right-left';
    case 'chip-design': return 'cpu';
    default: return 'app-window';
  }
}
