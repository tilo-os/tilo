/**
 * Pure `tilo-ui -> web` runtime host.
 *
 * Mounts the real `apps/tl/shell` (`so.tilo.shell:web`) alongside the active `apps/tl/*`
 * app (and optional side-by-side Split Stage pane) via `tilolang-web` WebAssembly, wired
 * live to the workspace `peer` via `client.mjs`.
 */

import {arrivalLocale, localeMessages, localized} from '../arrival.mjs';
import {createWorkspaceClient, normalizeAppId} from './client.mjs';
import {openWorkspaceCommand, workspaceCommands} from './workspace-commands.mjs';
import {openNativeEditor} from './native-editor.mjs';
import {followVisibleViewport} from './visible-viewport.mjs';
import {workspaceStage, STAGE_CSS} from './stage.mjs';
import {focusLauncherTab, keepQuestion, mountWindowGroup, takeWindowGroup, WINDOW_TABS_CSS} from './window-tabs.mjs';
import {sharedPages, SHARED_PAGES_CSS} from './shared-pages.mjs';
import {
  applyAccentToken,
  buildPeopleReading,
  extractReadingRecord,
  loadTilolangEngine,
  mountTilolangApp,
} from './tilolang-view.mjs';

// A direct press has its own transient lifetime. The linked editor still
// owns the handle of its previous warning, including when the pane closes.
export function appFeedback(show, message, name, previous) {
  if (message?.pressFailure) {
    show({...message, title: name || 'Tilo', body: message.title});
    return previous;
  }
  previous?.close();
  return show(message);
}

const THEME_KEY = 'tilo-theme';
const ACCENT_KEY = 'tilo-accent';

function resolveThemeMode() {
  try {
    const saved = globalThis.localStorage?.getItem(THEME_KEY);
    if (saved === 'light' || saved === 'dark' || saved === 'automatic') return saved;
  } catch {}
  return 'automatic';
}

function resolveDarkForMode(mode) {
  if (mode === 'light') return false;
  if (mode === 'dark') return true;
  return globalThis.matchMedia?.('(prefers-color-scheme: light)')?.matches ? false : true;
}

/** Parse a `#/w/<workspaceId>` hash route, returning the decoded workspace id or `""`. */
export function parseWorkspaceHash(hash) {
  const raw = String(hash ?? '').trim();
  const match = raw.match(/^#\/w\/([^/?#]+)/);
  if (!match) return '';
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return match[1];
  }
}

function normalizeAppSlug(raw) {
  const norm = normalizeAppId(raw);
  if (!norm) return '';
  const slug = norm
    .replace(/^apps\/tl\//, '')
    .replace(/^so\.tilo\./, '')
    .replace(/_/g, '-')
    .toLowerCase();
  if (slug === 'file-explorer') return 'files';
  return slug;
}

function normalizeThreadId(raw) {
  const text = String(raw ?? '').trim();
  if (!text) return '';
  const tlMatch = text.match(/^tl:[^:]+:(.+)$/);
  if (tlMatch) return tlMatch[1].trim();
  return text;
}

function extractNotificationTarget(record) {
  const about = record?.about && typeof record.about === 'object' ? record.about : {};
  const app = String(about.app || record?.app || '').trim();
  const workspace = String(about.workspace || record?.workspace || '').trim();
  const resource = String(about.resource || record?.resource || '').trim();
  const recordId = String(about.record || record?.record || '').trim();
  const thread = String(
    record?.conversation
    || record?.thread
    || record?.channel
    || resource
    || recordId
    || '',
  ).trim();
  return {
    workspace,
    app,
    slug: normalizeAppSlug(app || resource),
    resource,
    record: recordId,
    thread: normalizeThreadId(thread),
  };
}

/**
 * Unified notification bridge for the Web Shell.
 *
 * Guarantees:
 * - Foreground suppression checks BOTH document visibility/focus (`visibilityState === 'visible'`
 *   AND `hasFocus()` / focus state) AND whether the active app + conversation/thread matches the
 *   replying notification. Suppresses both the notification and unread badge when focused & visible
 *   on that conversation; delivers when unfocused, backgrounded, or viewing a different app/thread.
 * - Strictly ONE notification per reply across native Web `Notification` API and in-app toast paths.
 * - Click focuses window, opens target app/resource, and sends the `'opened'` answer.
 * - Dismissal sends the `'dismissed'` answer.
 * - Record removal/withdrawal closes any open notification WITHOUT sending a click/dismiss answer.
 */
export function createNotificationBridge({
  client = null,
  doc = globalThis.document,
  win = globalThis.window ?? globalThis,
  NotificationCtor = globalThis.Notification,
  deviceName = 'Tilo Web',
  getActiveContext = () => ({app: '', record: '', resource: '', thread: '', conversation: ''}),
  onOpenTarget = () => {},
  onToast = () => null,
  onUnreadChange = () => {},
  sendAnswer = null,
} = {}) {
  let disposed = false;
  let windowFocused = typeof doc?.hasFocus === 'function' ? Boolean(doc.hasFocus()) : true;
  const seenIds = new Set();
  const unreadById = new Map(); // id -> {record, target}
  const openHandles = new Map(); // id -> {record, target, kind, close, answered, suppressCloseAnswer}

  function isFocusedAndVisible() {
    const visible = doc?.visibilityState != null
      ? doc.visibilityState === 'visible'
      : doc?.hidden !== true;
    if (!visible) return false;
    if (typeof doc?.hasFocus === 'function') {
      return Boolean(doc.hasFocus());
    }
    return windowFocused;
  }

  function matchesActiveView(target) {
    const ctx = getActiveContext?.() || {};
    const activeSlug = normalizeAppSlug(ctx.app || ctx.slug || '');
    const activeThread = normalizeThreadId(
      ctx.conversation || ctx.thread || ctx.resource || ctx.record || '',
    );
    if (target.slug && activeSlug !== target.slug) return false;
    if (target.thread) {
      return Boolean(activeThread) && activeThread === target.thread;
    }
    return Boolean(target.slug) && activeSlug === target.slug;
  }

  function emitUnread() {
    const countsByApp = {};
    for (const {target} of unreadById.values()) {
      const slug = target.slug || 'other';
      countsByApp[slug] = (countsByApp[slug] || 0) + 1;
    }
    try {
      onUnreadChange({total: unreadById.size, byApp: countsByApp});
    } catch {}
  }

  async function dispatchAnswer(record, by) {
    const id = String(record?.id ?? '');
    if (!id) return;
    if (typeof sendAnswer === 'function') {
      await sendAnswer({id, by, record, device: deviceName});
      return;
    }
    if (!client?.invoke) return;
    try {
      await client.invoke(
        'tilo.telling',
        'acknowledge',
        {told: id, device: deviceName, by},
        {resource: 'told'},
      );
    } catch {}
  }

  function closeSilently(id) {
    const entry = openHandles.get(id);
    if (entry) {
      entry.suppressCloseAnswer = true;
      openHandles.delete(id);
      try { entry.close?.(); } catch {}
    }
    if (unreadById.delete(id)) {
      emitUnread();
    }
  }

  function handleClick(id) {
    const entry = openHandles.get(id);
    if (!entry || entry.answered) return;
    entry.answered = true;
    entry.suppressCloseAnswer = true;
    openHandles.delete(id);
    if (unreadById.delete(id)) emitUnread();
    try { win?.focus?.(); } catch {}
    try { onOpenTarget(entry.target, entry.record); } catch {}
    try { entry.close?.(); } catch {}
    void dispatchAnswer(entry.record, 'opened');
  }

  function handleDismiss(id) {
    const entry = openHandles.get(id);
    if (!entry || entry.answered || entry.suppressCloseAnswer) return;
    entry.answered = true;
    openHandles.delete(id);
    if (unreadById.delete(id)) emitUnread();
    try { entry.close?.(); } catch {}
    void dispatchAnswer(entry.record, 'dismissed');
  }

  function ingest(record) {
    if (disposed || !record || typeof record !== 'object') return {delivered: false, reason: 'invalid'};
    const id = String(record.id ?? '').trim();
    if (!id) return {delivered: false, reason: 'missing-id'};

    // Acknowledged, withdrawn, or removed record closes any open notification without sending an answer.
    if (record.acknowledged || record.withdrawnAtMs != null || record.removed) {
      closeSilently(id);
      return {delivered: false, reason: 'closed'};
    }

    if (seenIds.has(id)) {
      return {delivered: false, reason: 'duplicate'};
    }

    const target = extractNotificationTarget(record);

    // Foreground suppression: requires BOTH visibility + focus AND matching active app/conversation.
    if (isFocusedAndVisible() && matchesActiveView(target)) {
      seenIds.add(id);
      if (unreadById.delete(id)) emitUnread();
      return {delivered: false, reason: 'suppressed'};
    }

    seenIds.add(id);
    unreadById.set(id, {record, target});
    emitUnread();

    const title = String(record.title || record.from?.name || 'Tilo').trim() || 'Tilo';
    const body = String(record.words ?? record.body ?? '').trim();

    // Strictly ONE notification path per reply: native Web Notification when granted, else in-app toast.
    if (typeof NotificationCtor === 'function' && NotificationCtor.permission === 'granted') {
      try {
        const notif = new NotificationCtor(title, {body, tag: id, data: target});
        const entry = {
          record,
          target,
          kind: 'native',
          close: () => notif.close?.(),
          answered: false,
          suppressCloseAnswer: false,
        };
        openHandles.set(id, entry);
        notif.onclick = () => handleClick(id);
        notif.onclose = () => handleDismiss(id);
        return {delivered: true, channel: 'native'};
      } catch {
        // Fall through to in-app toast ONCE if browser rejects native Notification constructor.
      }
    }

    const toastHandle = onToast({
      id,
      title,
      body,
      target,
      onClick: () => handleClick(id),
      onDismiss: () => handleDismiss(id),
    });
    openHandles.set(id, {
      record,
      target,
      kind: 'toast',
      close: () => toastHandle?.close?.(),
      answered: false,
      suppressCloseAnswer: false,
    });
    return {delivered: true, channel: 'toast'};
  }

  function remove(id) {
    const clean = String(id ?? '').trim();
    if (!clean) return;
    closeSilently(clean);
  }

  function sync(records) {
    if (disposed) return;
    const list = Array.isArray(records) ? records : [];
    const activeIds = new Set();
    for (const rec of list) {
      const id = String(rec?.id ?? '').trim();
      if (!id) continue;
      if (rec.acknowledged || rec.withdrawnAtMs != null || rec.removed) {
        closeSilently(id);
        continue;
      }
      activeIds.add(id);
      ingest(rec);
    }
    for (const openId of [...openHandles.keys()]) {
      if (!activeIds.has(openId)) {
        closeSilently(openId);
      }
    }
    let unreadChanged = false;
    for (const unreadId of [...unreadById.keys()]) {
      if (!activeIds.has(unreadId)) {
        unreadById.delete(unreadId);
        unreadChanged = true;
      }
    }
    if (unreadChanged) emitUnread();
  }

  function onActiveViewChanged() {
    if (disposed || !isFocusedAndVisible()) return;
    let changed = false;
    for (const [id, item] of [...unreadById.entries()]) {
      if (matchesActiveView(item.target)) {
        const entry = openHandles.get(id);
        if (entry) {
          entry.suppressCloseAnswer = true;
          openHandles.delete(id);
          try { entry.close?.(); } catch {}
        }
        unreadById.delete(id);
        changed = true;
      }
    }
    if (changed) emitUnread();
  }

  const onFocus = () => {
    windowFocused = true;
    onActiveViewChanged();
  };
  const onBlur = () => {
    windowFocused = false;
  };
  const onVisibilityChange = () => {
    if (doc?.visibilityState === 'visible') onActiveViewChanged();
  };

  win?.addEventListener?.('focus', onFocus);
  win?.addEventListener?.('blur', onBlur);
  doc?.addEventListener?.('visibilitychange', onVisibilityChange);

  return {
    ingest,
    remove,
    sync,
    click: handleClick,
    dismiss: handleDismiss,
    onActiveViewChanged,
    isFocusedAndVisible,
    unreadCount: () => unreadById.size,
    unreadForApp: app => {
      const slug = normalizeAppSlug(app);
      let count = 0;
      for (const {target} of unreadById.values()) {
        if (target.slug === slug) count++;
      }
      return count;
    },
    openCount: () => openHandles.size,
    dispose() {
      disposed = true;
      win?.removeEventListener?.('focus', onFocus);
      win?.removeEventListener?.('blur', onBlur);
      doc?.removeEventListener?.('visibilitychange', onVisibilityChange);
      for (const id of [...openHandles.keys()]) closeSilently(id);
      unreadById.clear();
      seenIds.clear();
    },
  };
}

const SPLIT_STAGE_CSS = `
/* A notification must never take a tap intended for an open rail menu. */
.tilo-web-rail:has(.w-menu-wrap.open > .w-menu-popup) { z-index: 301 !important; }
.tilo-web-rail .w-layer > :is(.w-row, .w-col):has(> .w-menu-wrap) {
  & > .w-btn.icon-only, & > .w-menu-wrap > .w-btn.icon-only { width: 44px; height: 44px; }
  &.w-row { gap: 0 !important; padding-inline: 2px !important; }
}
.tilo-web-rail[data-launcher] {
  & .w-layer > .w-col > .w-row > .w-btn { min-height: 44px; }
  & .w-panel { margin: 0; max-height: min(560px, var(--tilo-visible-height,100dvh) - 76px); }
  & .w-panel-body:empty { display: none; }
  & .w-panel-body > .w-list-row { flex: none; min-height: 44px; }
  & .w-panel-head { min-height: 0; overflow-y: auto; }
  & .w-autocomplete { display: flex; flex-direction: column; width: 100%; max-height: 100%; gap: 8px; }
  & .w-ac-list { overflow-y: auto; overscroll-behavior: contain; }
  & .w-ac-heading { padding: 8px; color: var(--tilo-text-dim); }
  & .w-ac-kinds { display: flex; gap: 6px; overflow-x: auto; flex: none; }
  & .w-ac-kinds + .w-ac-list:not(:has(.w-ac-heading ~ .w-ac-heading)) > .w-ac-heading { display: none; }
  & .w-ac-item {
    display: flex; align-items: center; gap: 10px; text-align: start; width: 100%; min-height: 44px;
    padding: 8px 10px; border: 0; border-radius: var(--tilo-item-radius); font: inherit; color: inherit; background: transparent;
  }
  & .w-ac-item:hover, & .w-ac-item:focus-visible, & .w-ac-item.selected { background: var(--tilo-selected); }
  & .w-ac-item:focus-visible { outline: 2px solid var(--tilo-focus); outline-offset: -2px; }
  & .w-ac-label { min-width: 0; overflow-wrap: anywhere; }
  & .w-ac-sub, & .w-ac-det { color: var(--tilo-text-dim); overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  @media (max-height: 480px) {
    /* Keep the actions in place. Wrapping the keyboard guide can consume
       the entire list, leaving no result a person can press. */
    & .w-panel-foot .w-spacer { flex: none; }
    & .w-panel-foot .w-key-hints { flex: 1 1 0; flex-wrap: nowrap; overflow-x: auto; }
    & .w-panel-foot .w-key-hints > [role="listitem"] { flex: none; }
  }
  @media (max-height: 360px) {
    & .w-panel-head, & .w-panel-foot { padding: 4px 8px; }
    & .w-autocomplete { gap: 4px; }
  }
}
.w-split-stage {
  flex: 1 1 0%;
  min-width: 0;
  min-height: 0;
  width: 100%;
  height: 100%;
  display: flex;
  flex-direction: row;
  position: relative;
  overflow: hidden;
}
.w-split-primary {
  flex: 1 1 0%;
  min-width: 0;
  min-height: 0;
  height: 100%;
  display: flex;
  flex-direction: column;
  position: relative;
  overflow: hidden;
}
.w-split-primary:focus-visible { outline: 2px solid var(--tilo-focus); outline-offset: -2px; }
.w-split-resizer {
  flex: none;
  cursor: col-resize;
  user-select: none;
  position: relative;
  touch-action: none;
  z-index: 15;
}
.w-split-resizer::before, .w-split-resizer::after {
  content: "";
  position: absolute;
  inset: 0;
  background: linear-gradient(var(--tilo-border),var(--tilo-border)) center / 1px 100% no-repeat;
}
/* Widen only the grip. Along the rest of the seam both apps must
   retain the full width of their scrollbar and text selection area. */
.w-split-resizer::after {
  --grip-pad: 5px;
  inset: 0 -24px;
  margin: auto;
  width: 4px;
  height: 32px;
  box-sizing: content-box;
  border: var(--grip-pad) solid transparent;
  border-radius: calc(4px + var(--grip-pad));
  background: var(--tilo-text-dim) padding-box;
  opacity: .45;
}
@media (pointer: coarse) {
  .w-split-resizer::after { --grip-pad: 20px; }
}
.w-split-resizer:is(:hover,:focus-visible,[data-dragging])::after {
  background-color: var(--tilo-accent);
  opacity: 1;
  scale: 1.25 1.5;
}
@media (prefers-reduced-motion: no-preference) {
  .w-split-resizer::after {
    transition: scale var(--tilo-move, 160ms) var(--tilo-settle, ease-out),
      opacity var(--tilo-fade, 120ms), background-color var(--tilo-fade, 120ms);
  }
}
.w-split-resizer[data-dragging]::before {
  background-image: linear-gradient(var(--tilo-accent),var(--tilo-accent));
  opacity: .55;
}
@media (forced-colors: active) {
  .w-split-resizer::after { forced-color-adjust: none; background-color: ButtonText; opacity: 1; }
  .w-split-resizer:is(:hover,:focus-visible,[data-dragging])::after { background-color: Highlight; }
}
.w-split-pane {
  flex: 1 1 0%;
  min-width: 0;
  min-height: 0;
  height: 100%;
  display: flex;
  flex-direction: column;
  background: var(--tilo-ground);
  overflow: hidden;
}
.w-split-pane[hidden],
.w-split-resizer[hidden] {
  display: none !important;
}
.w-split-body {
  flex: 1 1 0%;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  position: relative;
  overflow: hidden;
}
`;

/**
 * Execute a user-initiated personal recovery words request strictly in browser chrome
 * (never forwarded to workspace records or agent-visible readings).
 */
export async function runRecoveryWordsRequest(onShowRecoveryWords, showToast = () => {}) {
  if (typeof onShowRecoveryWords !== 'function') {
    showToast('This browser does not hold a local recovery key.');
    return {shown: false, reason: 'unavailable'};
  }
  try {
    const result = await onShowRecoveryWords();
    if (result?.shown === false && !['cancelled', 'busy'].includes(result.reason)) {
      showToast('This browser does not hold a local recovery key.');
    }
    return result ?? {shown: true};
  } catch {
    showToast('Recovery words are unavailable in this browser.');
    return {shown: false, reason: 'error'};
  }
}

// Keep aliases out of the typed device reading and never apply them to
// workspace records. Each package still contributes a single launch target.
export function launcherApps(packages, locale) {
  const apps = packages.filter(a => !['shell', 'lock', 'osk', 'migrate-engine'].includes(a.slug));
  const fold = text => text.normalize('NFC').toLowerCase().trim().replace(/\s+/g, ' ');
  const preferred = arrivalLocale(locale);
  const titles = apps.map(a => {
    const exact = a.titles && Object.hasOwn(a.titles, locale) && a.titles[locale];
    return exact || a.titles?.[preferred] || a.title;
  });
  const counts = new Map();
  for (const title of titles) {
    const key = fold(title);
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const installed = apps.map((a, i) => ({
    key: a.appId,
    name: counts.get(fold(titles[i])) > 1 ? `${titles[i]} · ${a.slug}` : titles[i],
    icon: iconForApp(a.slug),
    category: a.slug === 'settings' ? 'system' : 'work',
  }));
  const names = apps.map((a, i) =>
    [installed[i].name, a.appId, a.title, ...Object.values(a.titles ?? {})].map(fold));
  function matching(query) {
    const needle = fold(query);
    return installed.filter((_, i) => names[i].some(name => name.includes(needle)));
  }
  return {installed, matching};
}

// A route expresses intent. The client can echo its workspace even before
// a peer has one, so it cannot by itself confirm the displayed destination.
export function workspacePresentation(root) {
  let current;
  return {
    choose(workspace) {
      delete root.workspace;
      delete root.entry;
      root.arrival = 'open';
      const choice = {
        workspace,
        current: () => current === choice,
        matches(peer) {
          return this.current() && typeof workspace === 'string' && !!workspace.trim() &&
            peer?.workspace === workspace;
        },
        present(client, ready) {
          if (!ready || !this.matches(client?.peer) || client.workspace !== workspace) return false;
          root.workspace = String(client.workspaceName ?? '').trim() || 'Workspace';
          root.entry = 'open';
          root.arrival = 'done';
          return true;
        },
        unavailable() {
          if (!this.current()) return;
          delete root.workspace;
          current = null;
          root.entry = 'failed';
          root.arrival = 'stopped';
        },
      };
      current = choice;
      return choice;
    },
    dispose() { current = null; },
  };
}

/**
 * Mount the real `apps/tl/shell` (`so.tilo.shell:web`) and the active workspace app
 * into `document.body`, using only `tilo-ui`'s own `PAGE_CSS` and `theme_css`.
 */
export function mountWebShell({
  peer: initialPeer,
  route = null,
  entry = null,
  switchWorkspace = null,
  onShowRecoveryWords = null,
  onUseServerPeer = null,
}) {
  const doc = globalThis.document;
  if (!doc?.body) return null;

  const presentation = workspacePresentation(doc.documentElement.dataset);
  let destination = presentation.choose(route?.target?.scope?.workspace ?? initialPeer?.workspace);
  if (!destination.matches(initialPeer)) {
    destination.unavailable();
    doc.getElementById('arrival-retry')?.focus();
    const status = doc.getElementById('status');
    if (status) {
      const message = 'Couldn’t open this workspace';
      status.textContent = message;
      void localeMessages(doc.defaultView, globalThis.navigator?.language).then(messages => {
        if (doc.documentElement.dataset.arrival === 'stopped') {
          status.textContent = localized(messages, 'entry-failure-refused-unnamed', message);
        }
      });
    }
    return null;
  }
  const initialChoice = destination;
  let switching = false;
  let recovery = null;
  let disposed = false;

  // The entry screen is removed on mount. Keep a keyboard-accessible way
  // out even when a connector never settles or a view is still loading.
  function showRecovery(choice, failed) {
    recovery?.remove();
    const dialog = doc.createElement('dialog');
    recovery = dialog;
    const message = doc.createElement('p');
    message.setAttribute('role', 'status');
    const retry = doc.createElement('button');
    retry.type = 'button';
    const render = messages => {
      message.textContent = failed
        ? localized(messages, 'entry-failure-refused-unnamed', 'Couldn’t open this workspace')
        : localized(messages, 'arrival-slow-opening', 'Still opening the workspace.');
      dialog.setAttribute('aria-label', message.textContent);
      retry.textContent = localized(messages, 'arrival-retry', 'Try again');
    };
    render(new Map());
    void localeMessages(doc.defaultView, locale).then(messages => {
      if (recovery === dialog) render(messages);
    });
    retry.onclick = () => {
      if (recovery !== dialog) return;
      void performWorkspaceSwitch(choice.workspace, {retry: true, fromHash: choice === initialChoice});
    };
    // A held Enter that started navigation must not press the new Retry.
    dialog.onkeydown = event => {
      if (event.repeat && event.key === 'Enter') event.preventDefault();
    };
    dialog.oncancel = event => event.preventDefault();
    message.tabIndex = -1;
    message.autofocus = true;
    dialog.append(message, retry);
    doc.body.append(dialog);
    dialog.showModal();
  }
  let activePeer = initialPeer;
  let client = createWorkspaceClient(activePeer, {route, entry});
  let themeMode = resolveThemeMode();
  let dark = resolveDarkForMode(themeMode);
  let locale = (globalThis.navigator?.language || 'en-US').trim() || 'en-US';
  let overlayHere = 'none';
  let returnFocus = null;
  let cachedMayInvite = false;
  let unsubPresence = null;
  let unsubNotifChanges = null;
  let unsubNotifDurable = null;
  let notifPollSeq = 0;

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
  const routeApp = route?.target?.app ?? route?.app ?? null;
  let activeSlug = queryApp
    || (routeApp ? String(routeApp).replace(/^so\.tilo\./, '').replace(/_/g, '-') : null)
    || storedApp
    || 'assistant';
  const MAX_MOUNTED_APPS = 8;
  const mountedApps = new Map(); // slug -> handle (insertion order = LRU)
  let savedGroup = takeWindowGroup(doc.defaultView);
  const assistantView = () => mountedApps.get('assistant');
  let question = keepQuestion(doc.defaultView, activePeer, assistantView);
  let shellHandle = null;
  let railReady = false;
  const readyApps = new WeakSet();

  // Loading the engine is asynchronous. Announce arrival only after the
  // shell and the visible app have both rendered for the first time.
  function presentWorkspace() {
    if (!destination.present(client, !switching && railReady && readyApps.has(mountedApps.get(activeSlug)))) return;
    clearTimeout(openingTimer);
    if (recovery) {
      recovery.remove();
      recovery = null;
      splitPrimary.focus({preventScroll:true});
    }
  }

  let pageViewer = null;
  let splitHandle = null;
  let activeVoiceChannel = null;
  let resizeRaf = 0;

  const isCompact = () => (globalThis.innerWidth || 1280) <= 768;

  function applyThemeChrome(isDark) {
    doc.documentElement.dataset.theme = isDark ? 'dark' : 'light';
    doc.documentElement.dataset.themeMode = themeMode;
    doc.documentElement.style.colorScheme = isDark ? 'dark' : 'light';
    const bg = isDark ? '#121214' : '#f7f7f9';
    doc.body.style.background = bg;
    doc.body.style.color = isDark ? '#ececf0' : '#18181b';
    for (const meta of doc.querySelectorAll('meta[name="theme-color"]')) {
      meta.setAttribute('content', bg);
    }
  }

  // Restore saved accent color token if set
  try {
    const savedAccent = globalThis.localStorage?.getItem(ACCENT_KEY);
    if (savedAccent) applyAccentToken(doc, savedAccent);
  } catch {}

  // Minimal full-viewport 2-column (or compact bottom-bar) layout container; all visuals come from tilo-ui
  doc.documentElement.style.cssText = 'margin:0;padding:0;height:100%;overflow:hidden;';
  doc.body.style.cssText = 'margin:0;padding:0;height:var(--tilo-visible-height,100%);margin-top:var(--tilo-visible-top,0px);overflow:hidden;display:flex;flex-direction:row;';
  const stopViewport = followVisibleViewport(doc.defaultView);
  applyThemeChrome(dark);
  doc.body.innerHTML = '';

  const splitStyle = doc.createElement('style');
  splitStyle.textContent = SPLIT_STAGE_CSS + STAGE_CSS + SHARED_PAGES_CSS + WINDOW_TABS_CSS;
  doc.head?.appendChild?.(splitStyle);

  const railSlot = doc.createElement('div');
  railSlot.className = 'tilo-web-rail';
  railSlot.style.cssText = 'flex:none;width:52px;height:100%;display:flex;flex-direction:column;overflow:visible;z-index:30;border-right:1px solid var(--tilo-border,rgba(255,255,255,0.08));background:var(--tilo-sidebar,var(--tilo-ground));';

  const appSlot = doc.createElement('div');
  appSlot.style.cssText = 'flex:1;min-width:0;min-height:0;height:100%;display:flex;flex-direction:column;position:relative;overflow:hidden;';

  // Split Stage: primary pane + pointer-draggable resizer + live side-by-side Tilolang pane
  const splitStage = doc.createElement('div');
  splitStage.className = 'w-split-stage';

  const splitPrimary = doc.createElement('section');
  splitPrimary.className = 'w-split-primary';
  splitPrimary.tabIndex = -1;

  const splitResizer = doc.createElement('div');
  splitResizer.className = 'w-split-resizer';
  splitResizer.setAttribute('role', 'separator');
  splitResizer.setAttribute('aria-orientation', 'vertical');
  splitResizer.setAttribute('aria-label', 'Resize split pane');
  splitResizer.hidden = true;

  const splitPane = doc.createElement('section');
  splitPane.className = 'w-split-pane';
  splitPane.setAttribute('aria-label', 'Side pane');
  splitPane.hidden = true;

  let splitBody = doc.createElement('div');
  splitBody.className = 'w-split-body';

  splitPane.append(splitBody);
  const workbench = workspaceStage({
    stage: splitStage, rail: railSlot, primary: splitPrimary, pane: splitPane, divider: splitResizer,
    open: openSplitPane, close: closeSplitPane, locale,
  });
  workbench.apps([]);
  appSlot.appendChild(splitStage);

  const toastHost = doc.createElement('div');
  toastHost.className = 'w-toast-host';
  toastHost.setAttribute('aria-live', 'polite');
  toastHost.style.cssText = 'position:fixed;right:16px;bottom:16px;z-index:300;display:flex;flex-direction:column;gap:8px;max-width:min(380px,calc(100vw - 32px));pointer-events:none;transition:bottom 140ms ease;';

  doc.body.append(railSlot, appSlot, toastHost);

  /** Coordinate `toastHost` placement so host toasts NEVER overlap `.w-notices` / `.w-notice`. */
  function positionToastHost() {
    // Streaming replies can update every frame. Only measure when the
    // shell has something to place, and ignore hidden cached apps.
    if (!toastHost.childElementCount) return;
    const drafts = [...appSlot.querySelectorAll('.w-docked-foot textarea.w-rich-input')]
      .filter(field => field.getClientRects().length);
    const composing = drafts.length > 0;
    const base = isCompact() ? 72 : 16;
    let offset = composing ? 60 : base;
    for (const group of doc.querySelectorAll('.w-notices')) {
      if (!group.childElementCount) continue;
      const rect = group.getBoundingClientRect();
      if (!rect.height) continue;
      if (drafts.some(field => group.parentElement.contains(field))) {
        offset = Math.max(offset, Math.ceil(rect.bottom) + 10);
      } else if (!composing) {
        offset = Math.max(offset, base + Math.ceil(rect.height) + 10);
      }
    }
    const stacked = composing && toastHost.childElementCount > 1;
    toastHost.style.maxHeight = stacked ? 'max(72px, 25dvh)' : '';
    toastHost.style.overflowY = stacked ? 'auto' : '';
    toastHost.style.pointerEvents = stacked ? 'auto' : 'none';
    // Sliding up from the viewport edge would intercept clicks on the app's Undo.
    toastHost.style.transitionProperty = !composing && offset > base ? 'none' : 'bottom';
    toastHost.style.top = composing ? offset + 'px' : 'auto';
    toastHost.style.bottom = composing ? 'auto' : offset + 'px';
  }

  const noticesObserver = typeof MutationObserver === 'function'
    ? new MutationObserver(() => positionToastHost())
    : null;
  noticesObserver?.observe(appSlot, {childList: true, subtree: true});

  function activeNoticeTexts() {
    const out = new Set();
    for (const el of doc.querySelectorAll('.w-notice')) {
      const span = el.querySelector('span');
      const txt = (span?.textContent || el.textContent || '').trim();
      if (txt) out.add(txt);
    }
    return out;
  }

  // Attribute a past attempt to its app, never to a document or editor title.
  function appToast(message, appDir, previous) {
    const app = installedApps.find(item => resolveAppDir(item.key) === appDir);
    return appFeedback(showToast, message, app?.name, previous);
  }

  function showToast(messageOrSpec) {
    const isSpec = messageOrSpec && typeof messageOrSpec === 'object';
    const text = isSpec
      ? [messageOrSpec.title, messageOrSpec.body].filter(Boolean).join(' — ').trim()
      : String(messageOrSpec ?? '').trim();
    if (!text) return null;
    // Coordinate with `.w-notice` so identical messages never double-stack or overlap.
    if (!isSpec && activeNoticeTexts().has(text)) {
      positionToastHost();
      return null;
    }
    if (!isSpec && [...toastHost.children].some(el => el.dataset.toastText === text)) {
      positionToastHost();
      return null;
    }
    const item = doc.createElement('div');
    item.dataset.toastText = text;
    if (isSpec && messageOrSpec.id) item.dataset.notificationId = String(messageOrSpec.id);
    item.setAttribute('role', 'status');
    item.style.cssText = 'pointer-events:auto;flex:none;overflow-wrap:anywhere;display:flex;align-items:center;gap:10px;padding:10px 14px;border-radius:10px;background:var(--tilo-floating-ground,var(--tilo-overlay,#1e1f24));color:var(--tilo-text,#ececf0);box-shadow:0 8px 28px rgba(0,0,0,0.36),inset 0 0 0 1px var(--tilo-border,rgba(255,255,255,0.12));font-size:13px;line-height:1.4;backdrop-filter:blur(16px);';

    const bodyWrap = doc.createElement('div');
    bodyWrap.style.cssText = 'flex:1;min-width:0;display:flex;flex-direction:column;gap:2px;';
    if (isSpec && messageOrSpec.title) {
      const strong = doc.createElement('strong');
      strong.style.cssText = 'font-weight:600;font-size:13px;';
      strong.textContent = String(messageOrSpec.title);
      bodyWrap.appendChild(strong);
      if (messageOrSpec.body) {
        const sub = doc.createElement('span');
        sub.style.cssText = 'font-size:12.5px;opacity:0.86;';
        sub.textContent = String(messageOrSpec.body);
        bodyWrap.appendChild(sub);
      }
      if (typeof messageOrSpec.onClick === 'function') {
        bodyWrap.style.cursor = 'pointer';
        bodyWrap.addEventListener('click', () => messageOrSpec.onClick());
      }
    } else {
      const span = doc.createElement('span');
      span.textContent = text;
      bodyWrap.appendChild(span);
    }

    let timer = 0;
    const closeDom = () => {
      clearTimeout(timer);
      timer = 0;
      item.remove();
      positionToastHost();
    };

    const close = doc.createElement('button');
    close.type = 'button';
    close.textContent = '×';
    close.setAttribute('aria-label', 'Dismiss');
    close.style.cssText = 'all:unset;cursor:pointer;padding:2px 6px;border-radius:6px;opacity:0.7;font-size:15px;line-height:1;';
    close.addEventListener('click', ev => {
      ev.stopPropagation();
      closeDom();
      if (isSpec) messageOrSpec.onDismiss?.();
    });
    item.append(bodyWrap, close);
    toastHost.appendChild(item);
    // A press failure must never displace an actionable notice. When all
    // four slots are occupied by these, allow one temporary overflow.
    if (isSpec && messageOrSpec.pressFailure) item.dataset.pressFailure = 'true';
    while (toastHost.children.length > 4) {
      const prior = [...toastHost.children].find(el => el !== item && el.dataset.pressFailure);
      if (!prior && item.dataset.pressFailure) break;
      (prior ?? toastHost.firstElementChild).remove();
    }
    positionToastHost();

    if (!isSpec || messageOrSpec.pressFailure === true) {
      timer = setTimeout(closeDom, 5000);
      const pause = () => { clearTimeout(timer); timer = 0; };
      const resume = () => { if (!timer) timer = setTimeout(closeDom, 3000); };
      item.addEventListener('mouseenter', pause);
      item.addEventListener('focusin', pause);
      item.addEventListener('mouseleave', resume);
      item.addEventListener('focusout', resume);
    }

    return {close: closeDom};
  }

  let discardDialog;
  let openingPane;
  let openingNotice;
  function guardEdits(handles, proceed) {
    if (discardDialog) return true;
    if (!handles.some(h => h?.hasUnconfirmedEdits?.())) return false;
    const source = destination;
    const pane = splitHandle;
    const peer = activePeer;
    const {actions, workspace, userPublicKey} = peer;
    const dialog = doc.createElement('dialog');
    discardDialog = dialog;
    const prompt = doc.createElement('p');
    const keep = doc.createElement('button');
    const discard = doc.createElement('button');
    function render(messages) {
      prompt.textContent = localized(messages, 'editor-leave', 'Discard unconfirmed edits?');
      dialog.setAttribute('aria-label', prompt.textContent);
      keep.textContent = localized(messages, 'editor-keep', 'Keep editing');
      discard.textContent = localized(messages, 'editor-discard', 'Discard edits');
    }
    render(new Map());
    void localeMessages(doc.defaultView, locale).then(render);
    function finish(confirmed) {
      if (discardDialog !== dialog || !dialog.open) return;
      discardDialog = null;
      dialog.close();
      dialog.remove();
      if (confirmed && !disposed && destination === source && pane === splitHandle
          && peer === activePeer && peer === client.peer && actions === peer.actions
          && !actions?.retired?.aborted && workspace === peer.workspace && userPublicKey === peer.userPublicKey) proceed();
    }
    keep.onclick = () => finish(false);
    discard.onclick = () => finish(true);
    dialog.oncancel = e => { e.preventDefault(); finish(false); };
    dialog.append(prompt, keep, discard);
    doc.body.append(dialog);
    dialog.showModal();
    return true;
  }

  function cancelOpening() {
    openingNotice?.close();
    openingNotice = null;
    openingPane?.dispose();
    openingPane = null;
  }

  function clearSplitBody() {
    cancelOpening();
    splitHandle?.dispose?.();
    splitHandle = null;
    splitBody.removeAttribute('aria-busy');
    splitBody.replaceChildren();
  }

  function closeSplitPane() {
    cancelOpening();
    if (!disposed && !switching && guardEdits([splitHandle], removePane)) return false;
    removePane();
  }

  function removePane() {
    clearSplitBody();
    workbench.side('');
  }

  const searchActions = new Set(['set-spotlight', 'launcher-query', 'search', 'choose-search-row', 'filter-search']);
  function appSessionAction(pressed) {
    // An app's scoped search cannot spend the global launcher's result keys.
    if (searchActions.has(String(pressed?.action || '').replace(/_/g, '-'))) return false;
    return handleSessionAction(pressed);
  }

  function openSplitPane(target) {
    return requestPane(target, false);
  }

  function requestPane(target, discard) {
    if (switching || !destination.current()) return false;
    const rawApp = typeof target === 'string'
      ? target
      : (target?.app || target?.slug || target?.id || '');
    if (!rawApp) return false;
    const appDir = resolveAppDir(rawApp);
    const slug = appDir.replace(/^apps\/tl\//, '');
    if (!/^[a-z0-9-]+$/i.test(slug)) return false;
    cancelOpening();
    if (!discard && guardEdits([splitHandle], () => requestPane(target, true))) return true;
    pageViewer?.leave();
    if (discard) clearSplitBody();
    const splitTarget = typeof target === 'object' && target ? {...target, slug} : {slug};
    const matched = installedApps.find(a => resolveAppDir(a.key) === appDir);
    const title = splitTarget.title
      || matched?.name
      || slug.replace(/-/g, ' ').replace(/\b\w/g, c => c.toUpperCase());

    // A link to a particular resource must never silently open a different
    // document. Reuse the scoped editor and its renderer-confirmed identity.
    const resource = splitTarget.resource;
    const record = splitTarget.record || (resource && resource !== 'tl:' + (matched?.key || rawApp) ? resource : '');
    if (record) {
      // Keep the live editor connected until the replacement verifies its
      // record. A draft can also begin during the asynchronous read.
      if (!splitHandle) {
        splitBody.replaceChildren();
        workbench.side(title);
      }
      const body = splitBody.cloneNode(false);
      body.inert = true;
      body.setAttribute('aria-busy', 'true');
      body.style.cssText = 'position:absolute;inset:0';
      if (splitHandle) body.style.visibility = 'hidden';
      splitPane.append(body);
      const controller = new AbortController();
      const {signal} = controller;
      let editor;
      let feedback;
      const candidate = {
        hasUnconfirmedEdits: () => editor?.hasUnconfirmedEdits(),
        dispose() { controller.abort(); feedback?.close(); if (body !== splitBody) body.remove(); },
        setTheme(value) { editor?.setTheme(value); },
        setLocale(value) { editor?.setLocale(value); },
      };
      openingPane = candidate;
      const unavailable = () => {
        if (signal.aborted) return;
        if (openingPane === candidate) {
          cancelOpening();
          if (splitHandle) {
            const error = doc.createElement('div');
            workbench.unavailable(error);
            openingNotice = showToast(error.textContent);
            return;
          }
        }
        workbench.sideTitle(title);
        workbench.unavailable(splitBody);
      };
      function updateTitle(status) {
        workbench.sideTitle(status.record === requestedRecord && status.windowTitle || title);
      }
      const peer = activePeer;
      peer.actions?.retired?.addEventListener('abort', () => {
        unavailable();
        controller.abort();
        feedback?.close();
      }, {once:true, signal});
      const app = matched?.key || rawApp;
      const prefix = 'tl:' + app + ':';
      const key = String(record);
      const requestedRecord = key.startsWith(prefix) ? key.slice(prefix.length) : key;
      const openingLocale = locale;
      return openNativeEditor({
        element: body, peer, person: peer.userPublicKey, workspace: peer.workspace,
        actions: peer.actions, signal, locale: openingLocale,
        isActive: () => activePeer === peer && client.peer === peer,
        onToast(message) {
          if (signal.aborted || candidate !== splitHandle || peer !== activePeer) return;
          feedback = appToast(message, appDir, feedback);
        },
        what: {app, record: requestedRecord,
          onStatus(status) {
            if (signal.aborted) return;
            if (status.phase === 'failed') unavailable();
            else if (editor) updateTitle(status);
          }},
      }).then(handle => {
        if (signal.aborted) return false;
        if (handle.state().record !== requestedRecord) {
          unavailable();
          return false;
        }
        if (discardDialog || splitHandle?.hasUnconfirmedEdits?.()) {
          cancelOpening();
          return false;
        }
        openingPane = null;
        splitHandle?.dispose?.();
        splitBody.remove();
        splitBody = body;
        body.style.cssText = '';
        body.inert = false;
        if (splitHandle) workbench.side(title);
        splitHandle = candidate;
        editor = handle;
        updateTitle(editor.state());
        editor.setTheme(dark);
        if (locale !== openingLocale) editor.setLocale(locale);
        splitBody.removeAttribute('aria-busy');
        return true;
      }).catch(() => {
        unavailable();
        return false;
      });
    }
    clearSplitBody();
    workbench.side(title);
    const source = destination;
    // A true session result consumes the event locally. A retired view must
    // never fall through to the general workspace command path.
    const livePane = () => source.current() && splitHandle === pane;
    const pane = mountTilolangApp({
      container: splitBody,
      client,
      appDir,
      appId: '',
      appLabel: slug,
      dark,
      locale,
      initialSection: splitTarget.section || splitTarget.page || '',
      onToast: message => { if (livePane()) appToast(message, appDir); },
      onSessionAction: pressed => !livePane() || appSessionAction(pressed),
      onSplitOpen: target => livePane() && openSplitPane(target),
      onNoticesChanged: positionToastHost,
      voiceController,
    });
    splitHandle = pane;
    return true;
  }

  function updateRailWidth() {
    const compact = isCompact();
    railSlot.style.flexDirection = compact && overlayHere === 'none' ? 'row' : 'column';
    railSlot.querySelector('.w-view-toggle').hidden = overlayHere !== 'none' || Boolean(pageViewer?.watching);
    if (overlayHere !== 'none') {
      railSlot.style.position = 'fixed';
      railSlot.style.inset = 'var(--tilo-visible-top,0px) 0 auto';
      railSlot.style.width = '100%';
      railSlot.style.height = 'var(--tilo-visible-height,100%)';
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
    }
    positionToastHost();
  }
  updateRailWidth();

  // Notification bridge wired to active app + conversation context and unified toast host
  const notificationBridge = createNotificationBridge({
    client,
    doc,
    win: globalThis.window ?? globalThis,
    NotificationCtor: globalThis.Notification,
    getActiveContext: () => {
      const handle = mountedApps.get(activeSlug);
      const thread = handle?.getActiveThreadId?.() || '';
      return {app: activeSlug, slug: activeSlug, thread, conversation: thread};
    },
    onOpenTarget: target => {
      if (target?.slug) {
        openApp(target.slug);
      }
    },
    onToast: spec => showToast(spec),
    onUnreadChange: ({total, byApp}) => {
      shellHandle?.setReading('session:notifications', {
        unread: total,
        by_app: byApp,
      });
    },
  });

  async function pollTellingNotifications() {
    const seq = ++notifPollSeq;
    try {
      if (typeof client.hasAction !== 'function' || !(await client.hasAction('tilo.telling', 'list'))) {
        return;
      }
      const out = await client.invoke(
        'tilo.telling',
        'list',
        {after: null, waitMs: 0, device: 'Tilo Web'},
        {resource: 'told'},
      );
      if (seq !== notifPollSeq) return;
      const val = out?.value ?? out;
      const rows = Array.isArray(val?.told) ? val.told : [];
      notificationBridge.sync(rows);
    } catch {}
  }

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

  let commandDialog;
  async function refreshMayInvite() {
    const peer = activePeer;
    let allowed = false;
    try {
      allowed = await peer?.membership?.mayInvite?.() === true;
    } catch {
      // Hide privileged commands when the host cannot confirm access.
    }
    if (peer !== activePeer) return false;
    cachedMayInvite = allowed;
    syncPeopleReading();
    return cachedMayInvite;
  }

  function syncPeopleReading() {
    shellHandle?.setReading('session:people', buildPeopleReading(client, {mayInvite: cachedMayInvite}));
  }

  async function syncShellDevicesReading() {
    const requested = destination;
    const wsKey = client.workspace || 'current';
    const wsName = client.workspaceName || 'Workspace';
    let workspaces = [{key: wsKey, name: wsName}];
    try {
      const listed = typeof activePeer?.personalWorkspaces === 'function'
        ? await activePeer.personalWorkspaces()
        : (typeof activePeer?.workspaces?.list === 'function' ? await activePeer.workspaces.list() : null);
      if (Array.isArray(listed) && listed.length > 0) {
        workspaces = listed.map(w => ({
          key: String(w.workspace ?? w.id ?? w.key ?? ''),
          name: String(w.name || 'Workspace'),
        })).filter(w => w.key);
        if (wsKey && !workspaces.some(w => w.key === wsKey)) {
          workspaces.unshift({key: wsKey, name: wsName});
        }
      }
    } catch {}
    if (!requested.matches(client.peer)) return;
    shellHandle?.setReading('session:devices', {
      devices: [],
      access: [],
      playing: null,
      chosen: null,
      sounds: [],
      routes: [],
      asks: [],
      signed_in: true,
      workspace: wsKey,
      workspaces,
      refused: '',
    });
  }

  function setOverlay(surface, restoreFocus = false) {
    if (overlayHere === 'none' && surface !== 'none') {
      // A shortcut from the page background has no field to return to.
      const active = doc.activeElement === doc.body && surface === 'launcher'
        ? railSlot.querySelector('button[data-icon="search"]') ?? doc.body
        : doc.activeElement;
      const trigger = railSlot.contains(active)
        ? active.closest('.w-menu-wrap')?.querySelector('button[aria-haspopup=menu]') ?? active
        : active;
      returnFocus = {trigger, client, rail: railSlot.contains(trigger)};
    }
    // A user who already moved outside the rail owns the new focus.
    const returning = restoreFocus && (railSlot.contains(doc.activeElement) || doc.activeElement === doc.body);
    if (overlayHere === 'launcher' && surface !== 'launcher') {
      // Retire both the visible results and any outstanding workspace read.
      ++searchSeq;
      clearSearch();
    }
    const refreshWindows = overlayHere === 'launcher' || surface === 'launcher';
    overlayHere = surface;
    if (refreshWindows) publishWindows();
    railSlot.toggleAttribute('data-launcher', surface === 'apps' || surface === 'launcher');
    // The rail covers both panes. Neither may take the keyboard while the
    // launcher is visible, even if a pending edit finishes underneath it.
    appSlot.inert = surface !== 'none';
    updateRailWidth();
    shellHandle?.setReading('desktop:overlays', {here: overlayHere, spotlight: ''});
    // The browser only honours autofocus on the first insertion in a document.
    if (overlayHere === 'launcher') {
      railSlot.querySelector('.w-autocomplete input[autofocus]')?.focus({preventScroll: true});
    } else if (overlayHere === 'apps') {
      railSlot.querySelector('.w-panel-body .w-list-row.interactive')?.focus({preventScroll: true});
    } else if (overlayHere === 'none') {
      const previous = returnFocus;
      returnFocus = null;
      if (returning && previous?.client === client && doc.hasFocus()) {
        let {trigger} = previous;
        if (previous.rail && !trigger.isConnected && trigger.matches('button[data-k][aria-label]')) {
          // Resolve the live rail before focusing it. The compact layout uses
          // different keys and otherwise arrives one resize after dismissal.
          shellHandle.setVisible(true);
          const matches = [...railSlot.querySelectorAll('button[data-k][aria-label]')].filter(button =>
            button.dataset.a === trigger.dataset.a && button.ariaLabel === trigger.ariaLabel);
          trigger = matches.find(button => button.dataset.k === trigger.dataset.k)
            ?? (matches.length === 1 ? matches[0] : null);
        }
        // A remounted rail starts at the top. Let focus reveal its button
        // without moving an app when restoring a shortcut's original field.
        trigger?.focus({preventScroll: !previous.rail});
      }
    }
  }

  const appDirById = new Map();
  let catalogue = launcherApps([], locale);
  let installedApps = catalogue.installed;
  function publishApps(engine, setReading) {
    catalogue = launcherApps(engine.apps ?? [], locale);
    installedApps = catalogue.installed;
    workbench.apps(installedApps);
    const active = installedApps.find(a => resolveAppDir(a.key) === resolveAppDir(activeSlug));
    if (active) {
      workbench.current(client.workspaceName || entry?.workspaceName || 'Tilo', active.name, false);
      doc.title = `${active.name} — Tilo`;
    }
    setReading('session:apps', {installed: installedApps});
  }
  let lastSearchRows = [];
  let filterSearch;
  let searchSeq = 0;

  let searchNotice;
  function clearSearchNotice() {
    searchNotice?.close();
    searchNotice = null;
  }

  let stopWatchingSearch;
  function clearSearch() {
    clearSearchNotice();
    stopWatchingSearch?.();
    stopWatchingSearch = null;
    filterSearch = null;
    lastSearchRows = [];
    shellHandle?.setReading('session:search', {
      open: false, query: '', searching: false, kinds: [], chosen: [], selected: '', groups: [],
    });
  }

  async function runLauncherSearch(rawQuery) {
    if (overlayHere !== 'launcher') return;
    const q = String(rawQuery ?? '');
    const seq = ++searchSeq;
    clearSearchNotice();
    shellHandle?.setReading('desktop:overlays', {here: overlayHere, spotlight: q});
    const needle = q.trim().toLowerCase();
    if (!needle) return clearSearch();

    const appHits = catalogue.matching(q);
    const rows = [];
    const groups = [];
    // The device.SearchResult reading requires both strings, even for rows
    // that inherit the group icon and have no resource preview.
    function result(hit, key, title, subtitle, icon = '') {
      const index = rows.push({...hit, key}) - 1;
      return {key, index, title, subtitle, icon, resource: '', facts: []};
    }
    const commands = workspaceCommands(needle, cachedMayInvite);
    if (commands.length) {
      const actions = commands.map(command => result({command}, command.id, command.title, command.subtitle));
      groups.push({kind: 'Actions', icon: 'settings-2', rows: actions});
    }
    if (appHits.length > 0) {
      const appRows = appHits.slice(0, 8).map(a =>
        result({kind: 'app', app: a.key}, `applications:${a.key}`, a.name, '', a.icon));
      groups.push({kind: 'Apps', icon: 'layout-grid', rows: appRows});
    }
    // Keep filters on this query while its workspace results arrive. Only
    // displayed rows can be chosen, using their original keys and indexes.
    let chosen = [];
    let searching = true;
    let unavailable = false;
    function publish(kinds = chosen) {
      if (seq !== searchSeq) return;
      const available = groups.map(group => group.kind);
      chosen = available.filter(kind => kinds.includes(kind));
      const visible = chosen.length ? groups.filter(group => chosen.includes(group.kind)) : groups;
      lastSearchRows = [];
      for (const group of visible) {
        for (const row of group.rows) {
          const hit = rows[row.index];
          if (hit.kind === 'app') row.title = installedApps.find(a => a.key === hit.app)?.name ?? row.title;
          lastSearchRows[row.index] = hit;
        }
      }
      shellHandle?.setReading('session:search', {
        // Only a successful empty answer may say that nothing matches.
        // Local results remain selectable if the workspace source failed.
        open: !unavailable || visible.length > 0, query: q, searching,
        kinds: available, chosen, selected: '', groups: visible,
      });
    }
    filterSearch = publish;
    publish();

    const {workspace, peer} = client;
    const {actions, userPublicKey} = peer;
    stopWatchingSearch?.();
    const retire = () => {
      if (seq !== searchSeq) return;
      ++searchSeq;
      clearSearch();
    };
    actions?.retired?.addEventListener('abort', retire, {once:true});
    stopWatchingSearch = () => actions?.retired?.removeEventListener('abort', retire);
    const current = () => seq === searchSeq && client.peer === peer && workspace &&
      peer.workspace === workspace && peer.userPublicKey === userPublicKey &&
      actions && peer.actions === actions && !actions.retired?.aborted &&
      peer.getSnapshot?.()?.phase === 'ready';
    try {
      if (!current()) throw new Error('Offline');
      // The device answers workspace_records::search::request(Find) for
      // this caller. It is a platform read, independent of installed apps.
      const answer = await client.invoke({
        provider: 'tilo.search', address: {resource: 'search', action: 'find'},
      }, {needle: q.trim()});
      if (!current()) return retire();
      if (!Array.isArray(answer?.value)) throw new Error('Invalid search response');
      const resHits = [];
      const destinations = new Map();
      for (const hit of answer.value) {
        // A record is the backing document. Its open action can name an
        // individual item by anchor. Never substitute the document for it.
        const app = installedApps.find(a => a.key === hit.app);
        if (hit.workspace !== workspace || hit.locked || hit.opener || hit.open !== 'open' ||
            hit.kind !== 'record' || !app || typeof hit.label !== 'string' || !hit.label.trim()) continue;
        const prefix = 'tl:' + hit.app + ':';
        const args = hit.arguments ?? {};
        if (typeof args !== 'object' || Array.isArray(args) ||
            Object.keys(args).some(name => name !== 'anchor')) continue;
        // An item shown below the opener must be the same item it targets.
        // Never reinterpret another action's arguments or fall back to a title.
        const anchor = Object.hasOwn(args, 'anchor') ? args.anchor : hit.resource;
        let resource = anchor;
        const paragraph = hit.shows != null && hit.shows !== anchor;
        if (paragraph) {
          // A block hit explicitly names its displayed item in shows. Offer
          // that item by title, with the paragraph as context. The split pane
          // confirms the item, but cannot promise a caret at the block.
          if (hit.item !== true || typeof hit.shows !== 'string' ||
              typeof hit.subtitle !== 'string' || !hit.subtitle.trim() ||
              typeof anchor !== 'string' || !anchor.startsWith(hit.shows + '#')) continue;
          // tilolang app.ids assigns eight base32 characters to each field.
          const block = /^[a-z2-7]{8}\.(0|[1-9][0-9]*)$/.exec(anchor.slice(hit.shows.length + 1));
          if (!block || !Number.isSafeInteger(Number(block[1]))) continue;
          resource = hit.shows;
        }
        if (typeof hit.resource !== 'string' || !hit.resource.startsWith(prefix) ||
            typeof resource !== 'string' || !resource.startsWith(prefix) ||
            !(resource === hit.resource || resource.startsWith(hit.resource + '/'))) continue;
        const record = resource.slice(prefix.length);
        if (!/^root-[a-z0-9-]+(?:\/[a-zA-Z0-9_-]+)+$/.test(record)) continue;
        // Keep the first rank and selection key. A direct hit can supply
        // the item's own caption even after the ten destinations are full.
        const prior = destinations.get(resource);
        if (prior ? paragraph || !prior.paragraph : destinations.size >= 10) continue;
        const context = [hit.place, paragraph ? hit.label : hit.subtitle || app.name].filter(Boolean).join(' · ');
        destinations.set(resource, {
          row: {kind: 'resource', app: hit.app, record, current},
          key: prior?.key ?? 'res:' + anchor,
          title: paragraph ? hit.subtitle : hit.label, context, paragraph,
        });
      }
      for (const {row, key, title, context} of destinations.values()) {
        resHits.push(result(row, key, title, context));
      }
      // Only the index supplies display context. Number remaining ties by
      // destination key within this result set, without moving ranked rows.
      const captions = new Map();
      for (const row of resHits) {
        const caption = JSON.stringify([row.title, row.subtitle]);
        if (!captions.has(caption)) captions.set(caption, []);
        captions.get(caption).push(row);
      }
      for (const ties of captions.values()) {
        if (ties.length < 2) continue;
        const keys = ties.map(row => row.key).sort();
        for (const row of ties) row.title += ' · ' + (keys.indexOf(row.key) + 1);
      }
      if (resHits.length) groups.push({kind: 'Workspace', icon: 'file-text', rows: resHits});
    } catch {
      if (seq !== searchSeq) return;
      unavailable = true;
      void localeMessages(globalThis, locale).then(messages => {
        if (seq !== searchSeq) return;
        searchNotice = showToast({
          title: localized(messages, 'workspace-search-unavailable', 'Workspace search is unavailable.'),
        });
      });
    } finally {
      searching = false;
      publish();
    }
  }

  function resolveAppDir(appKeyOrSlug) {
    const raw = String(appKeyOrSlug || 'assistant').trim();
    if (appDirById.has(raw)) return appDirById.get(raw);
    const normalized = raw.startsWith('apps/tl/') ? raw : (normalizeAppId(raw) || raw);
    if (appDirById.has(normalized)) return appDirById.get(normalized);
    const slug = normalized
      .replace(/^apps\/tl\//, '')
      .replace(/^so\.tilo\./, '')
      .replace(/_/g, '-');
    if (slug === 'file-explorer') return 'apps/tl/files';
    return `apps/tl/${slug}`;
  }

  function windowRows(slug, tabs) {
    const active = installedApps.find(app => resolveAppDir(app.key) === resolveAppDir(slug));
    const activeAppId = active?.key ?? (slug === 'files' ? 'so.tilo.file-explorer' : `so.tilo.${slug}`);
    return tabs.map((tab, index) => ({
      key: 'web-active',
      title: active?.name ?? slug,
      origin_app: slug,
      app_key: activeAppId,
      icon: iconForApp(slug),
      strip: '',
      strip_key: '',
      workspace: client.workspaceName || entry?.workspaceName || 'Workspace',
      workspace_key: client.workspace || activePeer?.workspace || '',
      group_key: 'web-active',
      tab_index: 0,
      share: 1.0,
      elsewhere: false,
      device: '',
      device_name: '',
      place: index + 1,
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
      ...tab,
    }));
  }

  function publishWindows() {
    const slug = activeSlug;
    const windows = mountedApps.get(slug)?.readings?.();
    const all = windowRows(slug, windows?.length ? windows : [{}]);
    if (overlayHere === 'launcher') {
      for (const [other, group] of mountedApps) {
        if (other !== slug && group.readings) all.push(...windowRows(other, group.readings(true)));
      }
    }
    shellHandle?.setReading('session:windows', {all});
    const front = windows?.find(tab => tab.focused);
    if (windows) {
      const app = installedApps.find(a => resolveAppDir(a.key) === resolveAppDir(slug));
      const name = app?.name || slug;
      workbench.current(client.workspaceName || 'Tilo', front ? name + ' · ' + front.title : name, false);
    }
    updateRailWidth();
  }

  function openApp(appKeyOrSlug, {section = '', page = '', keyboard = false} = {}) {
    if (switching || !destination.current()) return;
    pageViewer?.leave();
    const appDir = resolveAppDir(appKeyOrSlug);
    const slug = appDir.replace(/^apps\/tl\//, '');
    if (!slug) return;
    const requestedSection = String(section || page || '').trim();
    if (overlayHere !== 'none') {
      setOverlay('none', keyboard && slug === activeSlug && splitPrimary.contains(returnFocus?.trigger));
    }
    activeSlug = slug;
    const matchedApp = installedApps.find(a => resolveAppDir(a.key) === appDir);
    const niceTitle = matchedApp?.name || slug.replace(/-/g, ' ').replace(/\b\w/g, c => c.toUpperCase());
    workbench.current(client.workspaceName || entry?.workspaceName || 'Tilo', niceTitle);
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
      const existing = mountedApps.get(slug);
      mountedApps.delete(slug);
      mountedApps.set(slug, existing);
      if (requestedSection) existing?.selectSection?.(requestedSection);
      presentWorkspace();
    } else {
      const source = destination;
      const activeView = () => source.current() && activeSlug === slug && mountedApps.get(slug) === h;
      const mount = (container, windowBar) => mountTilolangApp({
        container,
        windowBar,
        client,
        appDir,
        appId: '',
        appLabel: slug,
        dark,
        locale,
        initialSection: requestedSection,
        onToast: message => {
          if (message?.pressFailure ? activeView() : source.current()) return appToast(message, appDir);
          return null;
        },
        onSessionAction: pressed => !activeView() || appSessionAction(pressed),
        onSplitOpen: target => activeView() && openSplitPane(target),
        onNoticesChanged: positionToastHost,
        voiceController,
        onFirstView: slug === 'assistant' ? () => activeView() && question.restore(h) : null,
        onReady: async ({setReading}) => {
          if (!source.current() || mountedApps.get(slug) !== h) return;
          if (slug === 'assistant') await question.restore(h, true);
          if (!source.current() || mountedApps.get(slug) !== h) return;
          if (h.surface && !h.surface.childElementCount && !h.surface.textContent.trim()) {
            if (activeView()) {
              source.unavailable();
              showRecovery(source, true);
            }
            return;
          }
          readyApps.add(h);
          if (slug === activeSlug) publishWindows();
          presentWorkspace();
          if (slug !== 'settings') return;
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
          // Properly unwrap `so.tilo.devices` `.records` (falling back to online presence when absent)
          const wsKey = client.workspace || 'current';
          const wsName = client.workspaceName || 'Workspace';
          let deviceList = [];
          try {
            const devRead = await client.read('so.tilo.devices', 'devices');
            const unwrapped = extractReadingRecord(devRead);
            if (Array.isArray(unwrapped?.devices)) {
              deviceList = unwrapped.devices;
            }
          } catch {}
          if (!source.current() || mountedApps.get(slug) !== h) return;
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
        },
      });
      // Only the local page view binds a system address bar. A shared
      // presentation or a side pane never becomes a local tab.
      const tabbed = appDir === 'apps/tl/browser';
      const h = tabbed ? mountWindowGroup({
        container:splitPrimary, client, app:'so.tilo.browser', locale, saved:savedGroup,
        mount, dispatch: (pressed, event) => !activeView() || desktopAction(pressed, event),
        async mayOpen() {
          const record = await client.read('tilo.workspace', 'workspace/members', {throwOnError:true});
          const matches = extractReadingRecord(record)?.people?.filter(row =>
            row?.actor?.member?.person === client.peer.userPublicKey);
          return matches?.length === 1 && matches[0].removed === false &&
            ['owner', 'moderator', 'editor'].includes(matches[0].role);
        },
        changed() { if (source.current() && (activeSlug === slug || overlayHere === 'launcher') && mountedApps.has(slug)) publishWindows(); },
      }) : mount(splitPrimary);
      if (tabbed) savedGroup = null;
      mountedApps.set(slug, h);
      while (mountedApps.size > MAX_MOUNTED_APPS) {
        const oldestKey = [...mountedApps.keys()].find(key =>
          !mountedApps.get(key).readings && !mountedApps.get(key).hasUnconfirmedEdits?.()
          && !(key === 'assistant' && assistantView().questionDraft()));
        if (!oldestKey || oldestKey === slug) break;
        const oldest = mountedApps.get(oldestKey);
        mountedApps.delete(oldestKey);
        oldest?.dispose?.();
      }
    }
    publishWindows();
    // Removing a launcher row leaves the keyboard on the document. Enter the
    // named pane unless the app or a restored editor already took focus.
    if (keyboard && doc.activeElement === doc.body && doc.hasFocus()) {
      splitPrimary.focus({preventScroll:true});
      mountedApps.get(slug)?.focusEntry?.();
    }
    notificationBridge.onActiveViewChanged();
  }

  function bindClientSubscriptions() {
    pageViewer?.dispose();
    pageViewer = sharedPages({container: appSlot, local: splitStage, client, locale, notify: showToast});
    unsubPresence?.();
    unsubNotifChanges?.();
    unsubNotifDurable?.();
    unsubPresence = client.onPresence(() => syncPeopleReading());
    function retireResults(app) {
      if (overlayHere === 'launcher' && (app === 'tilo.workspace' || app === 'workspace/access')) {
        ++searchSeq;
        clearSearch();
      }
    }
    unsubNotifChanges = client.onChanges(changed => {
      for (const change of changed) retireResults(change.app);
      if (changed.some(c => c.app === 'tilo.telling' || c.app === 'so.tilo.assistant' || c.app === 'so.tilo.chat')) {
        void pollTellingNotifications();
      }
    });
    unsubNotifDurable = client.onDurable(ev => {
      const app = ev?.record?.app;
      retireResults(app);
      if (!app || app === 'tilo.telling' || app === 'so.tilo.assistant' || app === 'so.tilo.chat') {
        void pollTellingNotifications();
      }
    });
  }

  /** Cleanly switch workspace via `#/w/<id>` without leaking stale peer/client/view state. */
  async function performWorkspaceSwitch(targetWorkspaceId, {fromHash = false, retry = false} = {}) {
    const clean = String(targetWorkspaceId ?? '').trim();
    if (disposed || !clean || (!retry && destination.current() && clean === destination.workspace)) return false;
    cancelOpening();
    if (guardEdits([splitHandle, ...mountedApps.values()], () => switchConfirmed(clean, fromHash))) return false;
    return switchConfirmed(clean, fromHash);
  }

  async function switchConfirmed(clean, fromHash) {
    const requested = presentation.choose(clean);
    destination = requested;
    switching = true;
    toastHost.replaceChildren();
    showRecovery(requested, false);
    const switcher = typeof switchWorkspace === 'function'
      ? switchWorkspace
      : (typeof entry?.switchWorkspace === 'function' ? entry.switchWorkspace : null);

    // Tear down all workspace-scoped views & caches before re-binding.
    question.dispose();
    savedGroup = null;
    pageViewer?.dispose();
    pageViewer = null;
    closeSplitPane();
    for (const h of mountedApps.values()) h.dispose();
    mountedApps.clear();
    shellHandle?.dispose();
    shellHandle = null;
    railReady = false;
    setOverlay('none');
    commandDialog?.close();
    ++searchSeq;
    cachedMayInvite = false;
    clearSearch();

    if (!fromHash && globalThis.location) {
      const nextHash = `#/w/${encodeURIComponent(clean)}`;
      if (globalThis.location.hash !== nextHash) {
        globalThis.location.hash = nextHash;
      }
    }

    if (switcher) {
      try {
        const nextPeer = await switcher(clean);
        if (!requested.current()) return false;
        if (!requested.matches(nextPeer)) throw new Error('Workspace unavailable');
        const prevClient = client;
        activePeer = nextPeer;
        question = keepQuestion(doc.defaultView, activePeer, assistantView);
        // Keep the caller’s route fields. Only the workspace scope changes.
        const scope = {kind: 'workspace', workspace: clean, host: nextPeer.origin ?? route?.target?.scope?.host};
        const nextRoute = {...route, mode: route?.mode ?? 'desktop', target: {...route?.target, scope}};
        client = createWorkspaceClient(activePeer, {route: nextRoute, entry});
        prevClient.dispose?.();
        bindClientSubscriptions();
        switching = false;
        mountRail(requested);
        openApp(activeSlug);
        void pollTellingNotifications();
        return true;
      } catch {
        if (!requested.current()) return false;
        switching = false;
        requested.unavailable();
        showRecovery(requested, true);
        return false;
      }
    }

    // Without an in-place peer connector, reload on the `#/w/<id>` hash so admission mounts the target peer cleanly.
    globalThis.location?.reload?.();
    return true;
  }

  function setThemeMode(nextMode) {
    const clean = String(nextMode || 'automatic').trim().toLowerCase();
    themeMode = clean === 'light' || clean === 'dark' ? clean : 'automatic';
    try {
      if (themeMode === 'automatic') {
        globalThis.localStorage?.removeItem(THEME_KEY);
      } else {
        globalThis.localStorage?.setItem(THEME_KEY, themeMode);
      }
    } catch {}
    dark = resolveDarkForMode(themeMode);
    applyThemeChrome(dark);
    shellHandle?.setTheme(dark);
    for (const h of mountedApps.values()) h.setTheme(dark);
    splitHandle?.setTheme(dark);
  }

  function openRecoveryWords() {
    return runRecoveryWordsRequest(onShowRecoveryWords, showToast);
  }

  // Window actions are local to the desktop that displayed the receiver.
  // An app's request to put something beside it still opens the side pane.
  function desktopAction(pressed, event) {
    const source = destination;
    const action = String(pressed?.action || '').replace(/_/g, '-');
    if (action === 'focus' && overlayHere === 'launcher') {
      const focused = focusLauncherTab(mountedApps, pressed, slug => {
        if (slug === activeSlug) setOverlay('none');
        else openApp(slug);
      });
      if (!focused) void localeMessages(globalThis, locale).then(messages => {
        if (source.current()) showToast(localized(messages, 'window-unavailable', 'This window is unavailable.'));
      });
      return true;
    }
    if (mountedApps.get(activeSlug)?.session?.({...pressed, action}, event)) return true;
    if (['focus', 'close-tab', 'bar-back', 'bar-forward'].includes(action) ||
        (action === 'open-app' && typeof pressed.argument?.beside === 'string' && pressed.argument.beside)) return true;
    const keyboard = (overlayHere === 'apps' || overlayHere === 'launcher') &&
      railSlot.contains(doc.activeElement) && doc.activeElement.matches(':focus-visible');
    return handleSessionAction(pressed, keyboard);
  }

  function handleSessionAction(pressed, keyboard = false) {
    const action = String(pressed?.action || '').replace(/_/g, '-');
    if ((switching || !destination.current()) && action !== 'switch-workspace') return true;
    const arg = pressed?.argument ?? {};
    if (action === 'show-recovery-words') {
      void openRecoveryWords();
      return true;
    }
    if (action === 'use-server-peer') {
      if (typeof onUseServerPeer === 'function') {
        const app = typeof arg.app === 'string' && arg.app ? arg.app : (activeSlug ? `so.tilo.${activeSlug}` : null);
        onUseServerPeer({app});
      }
      return true;
    }
    if (action === 'open-split' || action === 'open-beside' || action === 'split-open') {
      return openSplitPane(arg);
    }
    if (action === 'close-split') {
      closeSplitPane();
      return true;
    }
    if (action === 'open-app' || action === 'open') {
      const target = arg.app || arg.slug || arg.id || '';
      if (arg.beside || arg.split) {
        return openSplitPane({...arg, app: target});
      }
      if (target) {
        openApp(target, {section: arg.section || arg.page || '', keyboard});
        return true;
      }
    }
    if (action === 'open-settings') {
      openApp('settings', {section: arg.section || arg.page || arg.link || ''});
      return true;
    }
    if (action === 'workspace-settings' || action === 'show-invite') {
      openApp('settings', {section: 'workspace'});
      return true;
    }
    if (action === 'switch-workspace' && arg.workspace) {
      void performWorkspaceSwitch(arg.workspace);
      return true;
    }
    if (action === 'rename-workspace') {
      void syncShellDevicesReading();
      return true;
    }
    if (action === 'leave-workspace' || action === 'delete-workspace') {
      closeSplitPane();
      if (globalThis.location) {
        globalThis.location.hash = '#/';
        globalThis.location.reload?.();
      }
      return true;
    }
    if (action === 'set-theme-mode') {
      setThemeMode(arg.mode);
      return true;
    }
    if (action === 'show-surface') {
      const surface = String(arg.surface || 'launcher');
      if (surface === 'toggle-theme') {
        api.setTheme(!dark);
        return true;
      }
      if (surface === 'recovery-words') {
        void openRecoveryWords();
        return true;
      }
      if (surface === 'server-peer') {
        if (typeof onUseServerPeer === 'function') {
          const app = activeSlug ? `so.tilo.${activeSlug}` : null;
          onUseServerPeer({app});
        } else {
          showToast('This workspace runs directly in your browser.');
        }
        return true;
      }
      setOverlay(overlayHere === surface ? 'none' : surface, true);
      return true;
    }
    if (action === 'hide-surface' || action === 'close-surface') {
      setOverlay('none', true);
      return true;
    }
    if (action === 'learn-control-hint') {
      return true;
    }
    if (searchActions.has(action)) {
      // Only the shell's unscoped launcher owns these global rows.
      if ((pressed.workspace && pressed.workspace !== client.workspace) ||
          arg.within != null || arg.scope != null || arg.app) return false;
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
      const source = destination;
      const idx = Number(arg.row ?? -1);
      const hit = arg.key == null
        ? lastSearchRows[idx]
        : lastSearchRows.find(row => row?.key === arg.key);
      if (hit?.command) {
        setOverlay('none');
        const dialog = openWorkspaceCommand(doc, client, hit.command);
        commandDialog = dialog;
        dialog.addEventListener('close', () => {
          if (commandDialog === dialog) commandDialog = null;
        }, {once: true});
      } else if (hit?.kind === 'resource') {
        const valid = arg.key === hit.key && hit.current();
        setOverlay('none');
        if (valid) void openSplitPane({app: hit.app, record: hit.record});
        else void localeMessages(globalThis, locale).then(messages => {
          if (source.current()) showToast(localized(messages, 'search-result-unavailable', 'This result is unavailable.'));
        });
      } else if (hit?.app) {
        openApp(hit.app, {keyboard});
      }
      return true;
    }
    if (action === 'filter-search') {
      if (Array.isArray(arg.kinds)) filterSearch?.(arg.kinds);
      return true;
    }
    return false;
  }

  // Mount the real `apps/tl/shell` in `so.tilo.shell:web` style
  function mountRail(source) {
    shellHandle = mountTilolangApp({
      container: railSlot,
      client,
      appDir: 'apps/tl/shell',
      appId: 'so.tilo.shell',
      windowSource(key) {
        const page = mountedApps.get(activeSlug);
        // Browser groups own embedded documents, never a local picture source.
        return key === 'web-active' && readyApps.has(page) && !page.readings ? page.surface : null;
      },
      appLabel: 'Tilo',
      dark,
      locale,
      onToast: message => { if (source.current()) appToast(message, 'apps/tl/shell'); },
      onSessionAction: (pressed, event) => !source.current() || desktopAction(pressed, event),
      onSplitOpen: target => source.current() && openSplitPane(target),
      onNoticesChanged: positionToastHost,
      voiceController,
      onReady: ({engine, setReading}) => {
        if (!source.current()) return;
        for (const a of engine?.apps ?? []) {
          appDirById.set(a.appId, a.dir);
          appDirById.set(a.slug, a.dir);
        }
        publishApps(engine, setReading);
        publishWindows();
        setOverlay(overlayHere);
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
        syncPeopleReading();
        syncLiveReading();
        void refreshMayInvite();
        void syncShellDevicesReading();
        void pollTellingNotifications();
        railReady = true;
        presentWorkspace();
      },
    });
  }
  mountRail(destination);

  bindClientSubscriptions();

  const onHashChange = () => {
    const nextWs = parseWorkspaceHash(globalThis.location?.hash || '');
    if (nextWs && nextWs !== destination.workspace) {
      void performWorkspaceSwitch(nextWs, {fromHash: true});
    }
  };
  globalThis.addEventListener?.('hashchange', onHashChange);

  // The catalogue and Search each scroll their own rows. Leave the query,
  // filters and the rest of the desktop to their own keyboard handling.
  function launcherRow() {
    const row = doc.activeElement;
    if (!railSlot.contains(row)) return;
    if (overlayHere === 'apps' && row.matches('.w-panel-body > .w-list-row.interactive')) return row;
    if (overlayHere === 'launcher' && row.matches('.w-ac-list > .w-ac-item:enabled')) return row;
  }

  const onWindowResize = () => {
    if (resizeRaf) return;
    resizeRaf = (globalThis.requestAnimationFrame || (fn => setTimeout(fn, 16)))(() => {
      resizeRaf = 0;
      updateRailWidth();
      launcherRow()?.scrollIntoView({block:'nearest', inline:'nearest', behavior:'instant'});
    });
  };
  globalThis.addEventListener?.('resize', onWindowResize);

  // Dismiss launcher on backdrop click
  railSlot.append(railSlot.querySelector('.w-view-toggle'));
  railSlot.addEventListener('click', ev => {
    if (overlayHere === 'launcher' || overlayHere === 'apps') {
      if (!ev.target?.closest?.('.w-panel, input, button, dialog, [role="menu"], [role="listbox"]')) {
        setOverlay('none', true);
      }
    }
  }, true);

  // Global Ctrl+K / Cmd+K opens real `apps/tl/shell/launcher.tl`
  const onKeyDown = ev => {
    if (recovery || switching || commandDialog?.open || ev.isComposing || ev.keyCode === 229) return;
    const page = ev.key === 'PageDown' ? 1 : ev.key === 'PageUp' ? -1 : 0;
    const appMove = overlayHere === 'apps' && ['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(ev.key);
    if ((page || appMove) && !ev.defaultPrevented && !ev.altKey && !ev.metaKey &&
        !ev.ctrlKey && !ev.shiftKey && ev.target === launcherRow()) {
      const list = ev.target.parentElement;
      const rows = [...list.querySelectorAll(overlayHere === 'apps'
        ? ':scope > .w-list-row.interactive' : ':scope > .w-ac-item:enabled')]
        .filter(row => !row.matches('[inert], [hidden], [aria-disabled=true], [aria-hidden=true]') &&
          row.getClientRects().length);
      const index = rows.indexOf(ev.target);
      if (index < 0) return;
      if (page) {
        // Measure the live page, including wrapped titles and group headings.
        // At either end keep the last row focused instead of scrolling past it.
        ev.preventDefault();
        const top = ev.target.getBoundingClientRect().top;
        let target = index;
        while (rows[target + page]) {
          const distance = rows[target + page].getBoundingClientRect().top - top;
          if (target !== index && Math.abs(distance) > list.clientHeight) break;
          target += page;
        }
        if (target === index) ev.target.scrollIntoView({block:'nearest', inline:'nearest', behavior:'instant'});
        else list.scrollBy({top: rows[target].getBoundingClientRect().top - top, behavior:'instant'});
        rows[target].focus();
        return;
      }
      const next = {Home: 0, End: rows.length - 1, ArrowDown: index + 1, ArrowUp: index - 1};
      ev.preventDefault();
      rows[(next[ev.key] + rows.length) % rows.length].focus();
      return;
    }
    if ((ev.metaKey || ev.ctrlKey) && String(ev.key || '').toLowerCase() === 'k') {
      ev.preventDefault();
      ev.stopPropagation();
      if (!ev.repeat) setOverlay(overlayHere === 'launcher' ? 'none' : 'launcher', true);
    } else if (ev.key === 'Escape' && overlayHere !== 'none') {
      ev.preventDefault();
      ev.stopPropagation();
      setOverlay('none', true);
    } else if (ev.key === 'Escape' && pageViewer?.watching) {
      ev.preventDefault();
      pageViewer.leave();
    }
  };
  doc.addEventListener('keydown', onKeyDown, true);

  // Mounting removes the entry screen, including its retry control.
  const openingTimer = setTimeout(() => {
    if (initialChoice.current() && !recovery) showRecovery(initialChoice, false);
  }, 5000);

  // Open initial active app immediately
  openApp(activeSlug);

  // Follow live OS / browser light-dark appearance changes when mode is automatic
  const lightMq = globalThis.matchMedia?.('(prefers-color-scheme: light)');
  const onSchemeChange = ev => {
    if (themeMode !== 'automatic') return;
    dark = !ev.matches;
    applyThemeChrome(dark);
    shellHandle?.setTheme(dark);
    for (const h of mountedApps.values()) h.setTheme(dark);
    splitHandle?.setTheme(dark);
  };
  lightMq?.addEventListener?.('change', onSchemeChange);

  // Pre-warm engine
  void loadTilolangEngine();

  const api = {
    get client() { return client; },
    notificationBridge,
    openApp,
    openSplitPane,
    closeSplitPane,
    switchWorkspace: performWorkspaceSwitch,
    showRecoveryWords: openRecoveryWords,
    setThemeMode,
    setTheme(nextDark) {
      setThemeMode(nextDark ? 'dark' : 'light');
    },
    async setLocale(nextLocale) {
      const clean = String(nextLocale || '').trim();
      if (!clean) return;
      locale = clean;
      workbench.setLocale(clean);
      if (recovery) showRecovery(destination, !destination.current());
      pageViewer?.dispose();
      if (destination.current() && !switching) {
        pageViewer = sharedPages({container: appSlot, local: splitStage, client, locale, notify: showToast});
      }
      const engine = await loadTilolangEngine();
      if (typeof engine?.mod?.set_locale === 'function') {
        engine.mod.set_locale(clean);
      }
      shellHandle?.setLocale(clean);
      if (railReady) {
        publishApps(engine, shellHandle.setReading);
        filterSearch?.();
      }
      splitHandle?.setLocale?.(clean);
      for (const h of mountedApps.values()) h.setLocale(clean);
      publishWindows();
    },
    dispose() {
      disposed = true;
      clearTimeout(openingTimer);
      recovery?.remove();
      recovery = null;
      discardDialog?.remove();
      discardDialog = null;
      presentation.dispose();
      commandDialog?.close();
      stopViewport();
      if (resizeRaf) {
        (globalThis.cancelAnimationFrame || clearTimeout)(resizeRaf);
        resizeRaf = 0;
      }
      ++searchSeq;
      stopWatchingSearch?.();
      clearSearchNotice();
      noticesObserver?.disconnect();
      doc.removeEventListener('keydown', onKeyDown, true);
      globalThis.removeEventListener?.('resize', onWindowResize);
      globalThis.removeEventListener?.('hashchange', onHashChange);
      lightMq?.removeEventListener?.('change', onSchemeChange);
      unsubPresence?.();
      unsubNotifChanges?.();
      unsubNotifDurable?.();
      question.dispose();
      notificationBridge.dispose();
      pageViewer?.dispose();
      closeSplitPane();
      shellHandle?.dispose();
      for (const h of mountedApps.values()) h.dispose();
      mountedApps.clear();
      client.dispose?.();
      workbench.dispose();
      splitStyle.remove();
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
    case 'code': case 'ide': return 'code';
    case 'terminal': return 'terminal';
    case 'weather': return 'cloud-sun';
    case 'clock': case 'timer': return 'clock';
    case 'video-editor': case 'video': return 'film';
    case 'canvas': case 'draw': return 'palette';
    case 'contacts': return 'users';
    case 'bookmarks': return 'bookmark';
    case 'news': case 'feeds': return 'newspaper';
    case 'podcasts': return 'headphones';
    case 'whiteboard': return 'pen-tool';
    case 'database': return 'database';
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
    case 'markdown': return 'file-code';
    case 'pdf': return 'file-text';
    case 'archive': return 'archive';
    case 'network': return 'wifi';
    case 'chip-design': return 'cpu';
    default: return 'app-window';
  }
}
